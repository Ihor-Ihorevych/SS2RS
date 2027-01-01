//! The app's side of a co-op run (T08-040): what `--host` and `--connect` start, and the per-frame step that replaces
//! the session's normal `update` while it runs.
//!
//! The host announces its level (and a counter that rises with every start of a level) to the clients, who load it
//! themselves and keep their connection and seat when the host changes level (T08-049). A single-player run (no co-op
//! flag) never builds a [`CoopApp`].

use ss2_game::coop::{NetInput, held};
use ss2_game::play::{PlayInput, PlaySession};

use crate::coop_impair::AppTransport;
use crate::coop_net::{self, AppClock, NetClientLink, NetHostLink};
use crate::coop_runtime::{
    self, ClientLink, ClientRuntime, ConnState, CoopArgs, CoopRole, HostLink, HostRuntime,
    net_from_play,
};
use crate::coop_showing::{Notice, Part, Showing, What};

/// Seconds a refused or lost connection stays on the screen before the app leaves to the menu.
const ENDED_AFTER: f32 = 3.0;
/// What a client reads while the host's world stands (its statistics, a level that loads).
pub(crate) const WAITING_FOR_HOST: &str = "Waiting for the host...";
/// Seconds the host's "join here" banner stays on the screen.
const HOST_NOTE_SECONDS: f32 = 12.0;
/// T08-087: seconds the banner stays when the router's answer arrives (the host needs time to read an address).
const ROUTER_NOTE_SECONDS: f32 = 20.0;
/// T08-078: how often the link figures go to the log.
const STATS_LOG_SECONDS: f32 = 5.0;

/// How the player aims, as [`held`] bits: from behind himself, or through the scope.
fn aim_buttons(session: &PlaySession) -> u16 {
    let mut bits = 0;
    if session.third_person() {
        bits |= held::THIRD_PERSON;
    }
    if session.is_zoomed() {
        bits |= held::ZOOMED;
    }
    if session.auto_aiming() {
        bits |= held::AUTO_AIM;
    }
    bits
}

#[allow(clippy::large_enum_variant)] // one value per run
enum Live {
    Host {
        port: u16,
        rt: HostRuntime<NetHostLink<AppTransport>>,
    },
    Client {
        addr: String,
        rt: ClientRuntime<NetClientLink<AppTransport>>,
    },
}

/// The running co-op connection of this process.
pub(crate) struct CoopApp {
    clock: AppClock,
    /// T08-025e: how a recording is watched; nothing in a live game.
    watch: crate::coop_watch::Watch,
    live: Live,
    /// The level of the game that runs (empty before a client has one).
    level: String,
    /// The announcement a client is loading the level of.
    following: Option<(u32, u32)>,
    /// The clock of the last [`CoopApp::idle`].
    idle_at: u64,
    /// T08-043: the weapon and grenade presses of the last moments.
    keys: crate::coop_keys::CoopKeys,
    stats_log: f32,
    /// How many guests the last of those lines told of.
    stats_clients: usize,
    /// Seconds the connection has been refused or lost.
    ended_for: f32,
    /// A client: the host told that the level is over, so its silence is the statistics screen (T08-048).
    host_on_stats: bool,
    /// T08-062: a host's addresses to join, shown in a banner for the first seconds.
    host_note: Option<(String, f32)>,
    /// T08-087: the router is asked to forward the host's port while this lives.
    mapper: Option<ss2_transport::upnp::PortMapper>,
    /// T08-087: what the router said, as the banner's second line, and the version of the status it was made from.
    router_line: Option<(String, u64)>,
    /// T08-069: the name of the local player (`--name`, the menu field or the saved preference).
    name: String,
    /// T08-019b: a host answers the LAN search while this lives.
    beacon: Option<crate::coop_discovery::HostBeacon>,
    /// T08-004: a server: no player of this machine is in the game.
    dedicated: bool,
    /// T08-072: the goodbye has been sent (it goes out once, whichever exit path asks first).
    left: bool,
    /// T09-009: who the local player looks like.
    look: String,
    /// Seconds until a client asks again for its look.
    look_in: f32,
    /// T08-171: a host's movie for the whole team, how his own player stands with it, and how many want to skip a scene.
    showing: Showing,
    host_part: Option<Part>,
    scene_votes: Option<(u8, u8)>,
    /// The number of the showing that was the newest as the level began.
    level_showing: u8,
    /// What this machine's file of the level holds (`GameplayWorld::level_mark`, T08-191).
    level_mark: u64,
}

/// How long a client waits for the host to tell its look before it asks again.
const LOOK_SECONDS: f32 = 1.0;
/// With nothing at all from the host for this long the connection is in trouble (he answers a ping every second).
const HOST_SILENT_US: u64 = 2_500_000;

impl CoopApp {
    /// Who the local player looks like ([`ss2_game::player_look`]).
    pub(crate) fn set_look(&mut self, look: Option<&str>) {
        self.look = ss2_game::player_look::clean_id(look.unwrap_or_default());
    }

    /// T09-009: a client whose look is not what the host tells (it just joined, the level changed) asks for it.
    fn ask_for_look(&mut self, session: &PlaySession, dt: f32) {
        let Live::Client { rt, .. } = &mut self.live else {
            return;
        };
        self.look_in -= dt;
        if self.look_in > 0.0
            || session.team().is_none()
            || session.player_look(session.local_player()) == self.look
        {
            return;
        }
        self.look_in = LOOK_SECONDS;
        let text = format!("{}{}", ss2_game::player_look::LOOK_MARK, self.look);
        crate::coop_runtime::ClientLink::say(rt.link_mut(), &text);
    }

    /// Open the socket the launch arguments ask for. A client may not know the level yet (`level` empty): it learns it from the host.
    ///
    /// # Errors
    /// The port cannot be bound or the host address cannot be resolved.
    pub(crate) fn start(args: &CoopArgs, level: &str) -> Result<Self, String> {
        Self::start_at(args, level, None)
    }

    /// [`CoopApp::start`] for a client whose host's address was looked up already (`remote`, T08-145): no name is resolved here, and
    /// the connection's time starts now.
    ///
    /// # Errors
    /// The port cannot be bound or no socket can be opened.
    pub(crate) fn start_at(
        args: &CoopArgs,
        level: &str,
        remote: Option<std::net::SocketAddr>,
    ) -> Result<Self, String> {
        let recording = matches!(&args.role, CoopRole::Client { addr } if addr.starts_with(crate::coop_tape::ADDRESS));
        let clock = if recording {
            AppClock::of_a_recording()
        } else {
            AppClock::new()
        };
        let players = args.max_players.unwrap_or_else(coop_net::max_players);
        let seats = coop_net::seats_for(players, args.dedicated);
        let live = match &args.role {
            CoopRole::Host { port } => Live::Host {
                port: *port,
                rt: coop_net::app_host(*port, &args.password, seats)?
                    .send_idle_away(args.dedicated),
            },
            CoopRole::Client { addr } => {
                let now = clock.now_us();
                let rt = match remote {
                    Some(remote) => {
                        coop_net::app_client_at(remote, &args.name, &args.password, now)?
                    }
                    None => coop_net::app_client(addr, &args.name, &args.password, now)?,
                };
                let mut rt = rt;
                if rt.link().played().is_none()
                    && let Some(recorder) = crate::coop_tape::start(&args.name)
                {
                    rt.link_mut().record(recorder);
                }
                Live::Client {
                    addr: addr.clone(),
                    rt: rt.manual_adopt(),
                }
            }
        };
        tracing::info!(level, "co-op: {}", status_of(&live));
        let name = match &live {
            Live::Client { rt, .. } => rt.link().played().map(crate::coop_tape::Player::name),
            Live::Host { .. } => None,
        };
        let name = coop_runtime::sanitize_player_name(name.unwrap_or(&args.name), 0);
        let host_note = match &live {
            Live::Host { port, .. } => {
                let addrs = crate::coop_lan::lan_addresses();
                let line = ss2_ui::coop_addr::join_line(&addrs, *port);
                // A line to copy from the log (T08-062).
                tracing::info!("co-op: {line}. {}", ss2_ui::coop_addr::internet_note(*port));
                Some((
                    ss2_ui::coop_addr::banner_line(&addrs, *port),
                    HOST_NOTE_SECONDS,
                ))
            }
            Live::Client { .. } => None,
        };
        let mapper = match &live {
            Live::Host { port, .. } => crate::coop_upnp::start(*port),
            Live::Client { .. } => None,
        };
        let router_line = match (&mapper, &live) {
            (Some(m), Live::Host { port, .. }) => {
                Some((crate::coop_upnp::lines(m.status().1, *port).0, m.status().0))
            }
            _ => None,
        };
        let beacon = match &live {
            Live::Host { port, .. } => {
                let locked = !args.password.is_empty();
                // Its list says how many can play: not the empty seat of a dedicated server.
                let players = seats - u8::from(args.dedicated);
                crate::coop_discovery::HostBeacon::open(*port, locked, players)
            }
            Live::Client { .. } => None,
        };
        Ok(Self {
            beacon,
            clock,
            watch: Default::default(),
            live,
            level: level.to_owned(),
            following: None,
            idle_at: 0,
            keys: Default::default(),
            stats_log: 0.0,
            stats_clients: 0,
            ended_for: 0.0,
            host_on_stats: false,
            host_note,
            mapper,
            router_line,
            name,
            dedicated: args.dedicated,
            left: false,
            look: String::new(),
            look_in: 0.0,
            showing: Showing::default(),
            host_part: None,
            scene_votes: None,
            level_showing: 0,
            level_mark: 0,
        })
    }

    /// A session of `level` was just built (the first one, the next one, a restart). The host seats the connected
    /// players in it and announces the level; a client that followed the host's announcement becomes the replica of its
    /// seat in it.
    pub(crate) fn level_started(&mut self, session: &mut PlaySession, level: &str) {
        level.clone_into(&mut self.level);
        self.host_on_stats = false;
        self.level_mark = session.gameplay().level_mark();
        self.level_showing = self.notice().map_or(0, |n| n.number);
        match &mut self.live {
            Live::Host { rt, .. } => {
                if self.dedicated {
                    session.host_only();
                } else {
                    // T08-069: the host's own seat goes by the host's name.
                    session.set_player_name(ss2_game::coop::PlayerSlot::HOST, &self.name);
                    session.set_player_look(ss2_game::coop::PlayerSlot::HOST, &self.look);
                }
                rt.set_level_mark(self.level_mark);
                rt.begin_level(session, level);
            }
            Live::Client { rt, .. } => {
                let was_following = self.following.take().is_some();
                // The host's newest announcement is this level: follow it. (If the host moved on while this one loaded,
                // or this is the first level, `level_to_follow` decides in the next frames.)
                if was_following
                    && rt
                        .pending_level()
                        .is_some_and(|a| a.level.eq_ignore_ascii_case(level))
                {
                    rt.rebind(session);
                    rt.leave_another_version(self.level_mark);
                    if let ConnState::Connected(slot) = rt.state() {
                        session.set_player_name(*slot, &self.name);
                    }
                }
            }
        }
    }

    /// A client: the level to load because the host changed level (or restarted it). `None` while the game is the
    /// host's level, while that level is loading and on a host.
    pub(crate) fn level_to_follow(&mut self) -> Option<String> {
        let Live::Client { rt, .. } = &mut self.live else {
            return None;
        };
        let a = rt.pending_level()?.clone();
        // The first level the player named is the host's: no reload.
        if rt.session_counter() == 0 && a.level.eq_ignore_ascii_case(&self.level) {
            rt.adopt_announced();
            rt.leave_another_version(self.level_mark);
            return None;
        }
        // T08-114: a host who was started again counts his levels anew.
        let start = (rt.hosts_before(), a.counter);
        if self.following == Some(start) {
            return None;
        }
        self.following = Some(start);
        Some(a.level)
    }

    /// T08-158: the level [`Self::level_to_follow`] named was not loaded, for the statistics of the finished one come first: it is
    /// named again when it is asked for next.
    pub(crate) fn not_followed_yet(&mut self) {
        self.following = None;
    }

    /// When the connection was last serviced with no level running.
    #[cfg(test)]
    pub(crate) fn idled_at(&self) -> u64 {
        self.idle_at
    }

    /// Keeps the connection alive while the app loads a level or shows the statistics (no frames of play).
    pub(crate) fn idle(&mut self) {
        self.clock.wait();
        let now = self.clock.now_us();
        let dt = now.saturating_sub(self.idle_at) as f32 / 1_000_000.0;
        self.idle_at = now;
        if self.is_over() {
            self.ended_for += dt.min(0.5);
        } else {
            self.ended_for = 0.0;
        }
        self.announce(now);
        self.poll_router();
        self.run_showing(dt.min(0.5));
        match &mut self.live {
            Live::Host { rt, .. } => rt.idle(now),
            Live::Client { rt, .. } => rt.idle(now),
        }
    }

    /// T08-171: the movies of `what` begin for the whole team. Not for a host none of whose guests can say how he stands with
    /// them: then they are everybody's own, as before.
    pub(crate) fn open_showing(&mut self, what: What) {
        if let Live::Host { rt, .. } = &self.live
            && rt.link().words().iter().any(|(_, word)| word.is_some())
        {
            self.showing.open(what);
        }
    }

    /// Whether a host's team still watches a movie: the world stands.
    pub(crate) fn is_showing(&self) -> bool {
        self.showing.is_open()
    }

    /// What the host says is shown (a client: `None` while he says nothing, and once he is gone).
    pub(crate) fn notice(&self) -> Option<Notice> {
        match &self.live {
            Live::Host { .. } => Some(self.showing.notice(self.scene_votes)),
            Live::Client { .. } if self.is_over() => None,
            Live::Client { rt, .. } => rt.link().host_word().map(Notice::of),
        }
    }

    /// How the player of this machine stands with what is shown.
    pub(crate) fn set_part(&mut self, part: Part) {
        match &mut self.live {
            Live::Host { .. } => self.host_part = Some(part),
            Live::Client { rt, .. } => rt.link_mut().set_word(part.word()),
        }
    }

    /// The part of a player with no movie on his screen, whose level is up (`playing`) or whose statistics are (`reading`): he
    /// is through with the movies before the level he is in, and with the one after the level whose statistics he reads.
    pub(crate) fn part_without_a_movie(&self, playing: bool, reading: bool) -> Part {
        let notice = self.notice().unwrap_or_default();
        let through = match notice.what {
            What::Entry => playing && !reading && self.level_showing == notice.number,
            What::Outro => reading,
            What::Nothing | What::Scene => false,
        };
        Part {
            number: notice.number,
            through,
            unseen: through,
            held: false,
            skip: false,
        }
    }

    /// The number of the showing before the level this machine has up, while it is not over: the level does not begin yet.
    pub(crate) fn shown_before_this_level(&self) -> Option<u8> {
        self.notice()
            .filter(|n| n.what == What::Entry && !n.over && n.number == self.level_showing)
            .map(|n| n.number)
    }

    /// Whether `notice` is still that of the movie after an earlier level (T08-172): it says nothing of the one after this.
    pub(crate) fn is_before_this_level(&self, notice: &Notice) -> bool {
        notice.what == What::Outro && notice.number == self.level_showing
    }

    fn run_showing(&mut self, dt: f32) {
        let Live::Host { rt, .. } = &mut self.live else {
            return;
        };
        if self.showing.is_open() {
            let mut parts: Vec<Part> = rt
                .link()
                .words()
                .iter()
                .filter_map(|(_, word)| word.map(Part::of))
                .collect();
            parts.extend(self.host_part);
            self.showing.step(dt, &parts);
        }
        let word = self.showing.notice(self.scene_votes).word();
        rt.link_mut().set_word(word);
    }

    /// T08-019b: answers LAN searches with what the hosted game is now.
    fn announce(&mut self, now_us: u64) {
        let (Some(beacon), Live::Host { rt, .. }) = (&mut self.beacon, &self.live) else {
            return;
        };
        let players = crate::coop_discovery::players_listed(rt.clients().count(), self.dedicated);
        beacon.poll(now_us, &self.name, &self.level, players);
    }

    /// T08-087: shows what the router said when it says something new. The public address goes to the screen, never to the log.
    fn poll_router(&mut self) {
        let (Some(mapper), Live::Host { port, .. }) = (&self.mapper, &self.live) else {
            return;
        };
        let (version, status) = mapper.status();
        if self
            .router_line
            .as_ref()
            .is_some_and(|(_, v)| *v == version)
        {
            return;
        }
        let (line, log) = crate::coop_upnp::lines(status, *port);
        tracing::info!("co-op: {log}");
        self.router_line = Some((line, version));
        // The banner comes back for the answer.
        let base = self.host_note.take().map_or_else(
            || {
                let addrs = crate::coop_lan::lan_addresses();
                ss2_ui::coop_addr::banner_line(&addrs, *port)
            },
            |(text, _)| text,
        );
        self.host_note = Some((base, ROUTER_NOTE_SECONDS));
    }

    /// One playing frame: instead of `session.update`, the session is stepped by the co-op loop (the host steps every
    /// seat, the client predicts its own and applies the host's snapshots). `input.look` turns the view first, so the
    /// loop works with the absolute view a [`NetInput`] carries.
    pub(crate) fn frame(&mut self, session: &mut PlaySession, input: &PlayInput, dt: f32) {
        if self.is_over() {
            self.ended_for += dt;
        } else {
            self.ended_for = 0.0;
        }
        self.clock.play(dt);
        self.announce(self.clock.now_us());
        self.poll_router();
        if self.is_host() {
            let small = |n: usize| u8::try_from(n).unwrap_or(u8::MAX);
            self.scene_votes = session
                .skip_votes()
                .map(|(have, need)| (small(have), small(need)));
        }
        self.run_showing(dt);
        self.ask_for_look(session, dt);
        let (yaw, pitch) = match self.recorded_input() {
            Some(recorded) => {
                session.set_view(recorded.yaw, recorded.pitch);
                (recorded.yaw, recorded.pitch)
            }
            None => session.turn_view(input.look),
        };
        // T08-092: the view key is this machine's own; the host only learns how he aims.
        if input.toggle_view {
            session.toggle_third_person();
        }
        let mut local: NetInput = net_from_play(input, yaw, pitch, 0, 0, 0);
        // T10-202: the host sprints a guest by its own rule.
        if !session.sprint_button_counts() {
            local.buttons &= !ss2_game::coop::held::SPRINT;
        }
        // T09-896, T09-894: said with every input, so that the host and this machine take the same step.
        local.buttons |= session.own_choices();
        local.buttons |= aim_buttons(session);
        self.keys.apply(&mut local, dt);
        match &mut self.live {
            Live::Host { rt, .. } => {
                if let Some((_, left)) = &mut self.host_note {
                    *left -= dt;
                    if *left <= 0.0 {
                        self.host_note = None;
                    }
                }
                coop_net::host_frame(rt, &self.clock, session, &local, dt);
                // T03-107: a frame is part way into the next tick: the view is drawn that far on.
                session.set_view_ahead(rt.ahead());
                self.stats_log += dt;
                if self.stats_log >= STATS_LOG_SECONDS {
                    self.stats_log = 0.0;
                    let s = rt.link().endpoint().stats();
                    let clients = rt.clients().count();
                    // T08-133: a server may stand empty for weeks: it says so once.
                    if clients > 0 || self.stats_clients > 0 {
                        tracing::info!(
                            clients,
                            full = s.full_snapshots,
                            delta = s.delta_snapshots,
                            out_per_sec = s.bytes_out_per_sec,
                            "co-op host link"
                        );
                    }
                    self.stats_clients = clients;
                }
            }
            Live::Client { rt, .. } => {
                // T08-043: the host tick the player is looking at (what a shot is judged against).
                if let Some(t) = rt.link().render_time_us() {
                    // T08-010b: the nearest one, not the one before: that alone was half a tick of a running enemy.
                    local.view_tick = ss2_game::play::coop_predict::tick_at_us(t);
                }
                // T08-067: the sequence of the shot this frame's weapon step may make, for the host to stamp its missile with.
                // T08-070: unless the input carries the press of a predicted hand grenade, whose sequence it is.
                if local.fire_seq == 0 {
                    local.fire_seq = session.next_fire_seq();
                }
                coop_net::client_frame(rt, &self.clock, session, &local, dt);
                session.set_view_ahead(rt.ahead());
                // The other players and the puppets are drawn between the snapshots around that time.
                if let Some(t) = rt.link().render_time_us() {
                    session.set_render_time_us(t);
                }
                self.stats_log += dt;
                if self.stats_log >= STATS_LOG_SECONDS {
                    self.stats_log = 0.0;
                    let s = rt.link().endpoint().stats();
                    tracing::info!(
                        full = s.full_snapshots,
                        delta = s.delta_snapshots,
                        dropped_deltas = s.dropped_deltas,
                        loss_permille = ?s.loss_permille,
                        rtt_us = ?s.rtt_us,
                        jitter_us = s.snapshot_jitter_us,
                        "co-op client link"
                    );
                    let p = session.prediction_stats();
                    tracing::info!(
                        corrections = p.corrections,
                        velocity_fixes = p.velocity_fixes,
                        resims = p.resims,
                        hit_fixes = p.hit_fixes,
                        snaps = p.snaps,
                        checks = p.checks,
                        mean_error = p.mean_error,
                        max_error = p.max_error,
                        unacked = p.unacked,
                        at_character = p.touched.character,
                        at_prop = p.touched.prop,
                        at_mover = p.touched.mover,
                        at_player = p.touched.player,
                        at_nothing = p.touched.nothing,
                        "co-op prediction"
                    );
                }
            }
        }
    }

    /// T08-025b: what the player of a recording does now, with the view as far on the way to the next tick as this frame is;
    /// `None` in a live game.
    pub(crate) fn recorded_input(&self) -> Option<NetInput> {
        let Live::Client { rt, .. } = &self.live else {
            return None;
        };
        rt.link()
            .played()?
            .coming(rt.ahead() * ss2_game::coop::TICK_HZ as f32)
    }

    /// A screen is over the game (Netricsa, a menu, the console, the scoreboard): the connection and the world go on
    /// behind it with no input of the local player (T08-069).
    pub(crate) fn modal_frame(&mut self, session: &mut PlaySession, dt: f32) {
        self.frame(session, &PlayInput::default(), dt);
    }

    /// Round trip (microseconds) and loss (tenths of a percent) of the link of `slot`, as this machine knows them (T08-062): a
    /// host for each client (an estimate from the snapshot confirmations), a client for its own link. `None` where unknown.
    pub(crate) fn link_of(
        &self,
        slot: ss2_game::coop::PlayerSlot,
        local: ss2_game::coop::PlayerSlot,
    ) -> (Option<u64>, Option<u32>) {
        match &self.live {
            Live::Host { rt, .. } if slot != local => rt
                .link()
                .endpoint()
                .link_quality(slot.0)
                .map_or((None, None), |q| (q.rtt_us(), q.loss_permille())),
            Live::Client { rt, .. } if slot == local => {
                let s = rt.link().endpoint().stats();
                (s.rtt_us, s.loss_permille)
            }
            _ => (None, None),
        }
    }

    /// T08-118, for tools: what the host's transport has of the confirmations of `slot`: the newest tick confirmed and how
    /// many of the last snapshots were.
    #[cfg(test)]
    pub(crate) fn host_acks(&self, slot: u8) -> Option<(Option<u32>, usize)> {
        match &self.live {
            Live::Host { rt, .. } => {
                let ep = rt.link().endpoint();
                Some((
                    ep.acked_snapshot_tick(slot),
                    ep.acked_snapshot_ticks(slot).len(),
                ))
            }
            Live::Client { .. } => None,
        }
    }

    /// The lines of the `net_graph` overlay (T08-044): ping, loss, traffic, snapshot sizes and the prediction's corrections.
    pub(crate) fn net_lines(&self, session: &PlaySession) -> Vec<String> {
        match &self.live {
            Live::Host { port, rt } => {
                let s = rt.link().endpoint().stats();
                let mut lines = vec![
                    format!(
                        "net_graph: host, UDP {port}, {} client(s)",
                        rt.clients().count()
                    ),
                    format!(
                        "out {} B/s   in {} B/s",
                        s.bytes_out_per_sec, s.bytes_in_per_sec
                    ),
                    format!(
                        "snapshots {} full, {} delta",
                        s.full_snapshots, s.delta_snapshots
                    ),
                ];
                // T08-018b: what the snapshots hold, for the first client (host only: a client does not take
                // its snapshot apart).
                if let Some(slot) = rt.clients().next()
                    && let Some(avg) = session.coop_snapshot_parts(ss2_game::coop::PlayerSlot(slot))
                    && let Some(line) = ss2_game::play::coop_replication::parts::parts_line(&avg, 4)
                {
                    lines.push(format!("slot {slot}: {line}"));
                }
                lines
            }
            Live::Client { rt, .. } => {
                let s = rt.link().endpoint().stats();
                let p = session.prediction_stats();
                let ping = s
                    .rtt_us
                    .map_or("-".to_owned(), |us| format!("{:.0} ms", us as f64 / 1000.0));
                let loss = s
                    .loss_permille
                    .map_or("-".to_owned(), |l| format!("{:.1} %", f64::from(l) / 10.0));
                vec![
                    format!("net_graph: client, ping {ping}, loss {loss}"),
                    format!(
                        "in {} B/s   out {} B/s",
                        s.bytes_in_per_sec, s.bytes_out_per_sec
                    ),
                    format!(
                        "snapshot full {} B, delta {} B ({} full, {} delta)",
                        s.last_full_bytes, s.last_delta_bytes, s.full_snapshots, s.delta_snapshots
                    ),
                    format!(
                        "prediction: {:.1} corrections/s, {} snaps, max error {:.2} m, {} unacked",
                        p.corrections_per_second, p.snaps, p.max_error, p.unacked
                    ),
                    format!("jitter {} ms", s.snapshot_jitter_us / 1000),
                ]
            }
        }
    }

    /// T10-014b: this player says `text`: a host's session tells everybody, a client's words go to the host first and come
    /// back with everybody's. `false` when they could not be sent.
    pub(crate) fn say(&mut self, session: &mut PlaySession, text: &str) -> bool {
        match &mut self.live {
            Live::Host { .. } => {
                session.chat(session.local_player(), text);
                true
            }
            Live::Client { rt, .. } => crate::coop_runtime::ClientLink::say(rt.link_mut(), text),
        }
    }

    /// T10-018b: throws the player in `slot` out of the game this machine hosts. His name, `None` when nobody sits there
    /// (or this is no host).
    pub(crate) fn kick(&mut self, slot: u8) -> Option<String> {
        match &mut self.live {
            Live::Host { rt, .. } => rt.kick(slot),
            Live::Client { .. } => None,
        }
    }

    /// T08-192: the seats of this host whose games are still loading the level.
    pub(crate) fn loading(&self) -> Vec<u8> {
        match &self.live {
            Live::Host { rt, .. } => rt.loading().collect(),
            Live::Client { .. } => Vec::new(),
        }
    }

    /// T08-177: the players of this host voted the one in `slot` out. His name, `None` when nobody sits there.
    pub(crate) fn vote_out(&mut self, slot: u8) -> Option<String> {
        match &mut self.live {
            Live::Host { rt, .. } => rt.vote_out(slot),
            Live::Client { .. } => None,
        }
    }

    /// T08-183: the host's console sends the one in `slot` away and keeps him out for a while. His name, `None` when nobody sits
    /// there.
    pub(crate) fn ban(&mut self, slot: u8) -> Option<String> {
        match &mut self.live {
            Live::Host { rt, .. } => rt.ban(slot),
            Live::Client { .. } => None,
        }
    }

    /// The weapon chosen for each hand (sent to the host with every input, T08-092).
    pub(crate) fn note_weapons(&mut self, right: Option<u16>, left: Option<u16>) {
        self.keys.note_weapons(right, left);
    }

    /// The grenade key went down.
    pub(crate) fn note_grenade(&mut self, seq: u8) {
        self.keys.note_grenade(seq);
    }

    /// T09-892: the reload key went down on this client (sent with the next inputs).
    pub(crate) fn note_reload(&mut self) {
        self.keys.note_reload();
    }

    /// T09-012: the mark key went down (sent with the next inputs, a host's own included).
    pub(crate) fn note_ping(&mut self) {
        self.keys.note_ping();
    }

    /// T08-075: a fire press while the host's camera sequence plays on this client (sent with the next inputs).
    pub(crate) fn note_skip(&mut self) {
        self.keys.note_skip();
    }

    /// A client was told the host's level is over: the snapshots stop while the host reads its statistics (T08-048).
    pub(crate) fn note_host_level_over(&mut self) {
        self.host_on_stats = true;
    }

    /// The host's tick and how far into the next one the last frame ended, seconds; `None` when this process does not host
    /// (T09-882: the drawing of what a tick moves is drawn on by it).
    pub(crate) fn host_ahead(&self) -> Option<(u32, f32)> {
        match &self.live {
            Live::Host { rt, .. } => Some((rt.tick(), rt.ahead())),
            _ => None,
        }
    }

    /// Whether this process hosts: its world steps in ticks of 60 a second whatever its frames do (T09-881).
    pub(crate) fn is_host(&self) -> bool {
        matches!(self.live, Live::Host { .. })
    }

    /// How many guests a host has; none on a client.
    pub(crate) fn guests(&self) -> usize {
        match &self.live {
            Live::Host { rt, .. } => rt.guests(),
            Live::Client { .. } => 0,
        }
    }

    /// Whether this process is a client (the host owns its seat's weapons).
    pub(crate) fn is_client(&self) -> bool {
        matches!(self.live, Live::Client { .. })
    }

    /// Whether this is a recording that is watched (T08-025c).
    pub(crate) fn is_recording(&self) -> bool {
        matches!(&self.live, Live::Client { rt, .. } if rt.link().played().is_some())
    }

    /// T08-025e: how the recording that plays is watched; `None` in a live game.
    pub(crate) fn watch(&mut self) -> Option<&mut crate::coop_watch::Watch> {
        self.is_recording().then_some(&mut self.watch)
    }

    /// T08-025e: what the screen says of the recording that plays.
    pub(crate) fn watch_line(&self) -> Option<String> {
        let Live::Client { rt, .. } = &self.live else {
            return None;
        };
        if !matches!(rt.state(), ConnState::Connected(_)) {
            return None;
        }
        self.watch.line(rt.link().played()?)
    }

    /// Whether this is a host none of whose guests is there (T08-133).
    pub(crate) fn nobody_connected(&self) -> bool {
        matches!(&self.live, Live::Host { rt, .. } if rt.clients().next().is_none())
    }

    /// T08-099: where others can join the game this machine hosts; `None` on a client.
    pub(crate) fn invite_line(&self) -> Option<String> {
        let Live::Host { port, .. } = &self.live else {
            return None;
        };
        let public = self.mapper.as_ref().and_then(|m| match m.status().1 {
            ss2_transport::upnp::Status::Mapped { external, port } => Some((external, port)),
            _ => None,
        });
        let addrs = ss2_ui::coop_addr::usable_lan(&crate::coop_lan::lan_addresses());
        Some(ss2_ui::coop_addr::invite_line(&addrs, *port, public))
    }

    /// What to say on the screen (T08-043): the text, and whether the picture behind it is black (no world yet).
    /// `None` on a host and while the game runs well.
    pub(crate) fn banner(&self) -> Option<(String, bool)> {
        let Live::Client { addr, rt } = &self.live else {
            // A host: for the first seconds, where the others can join.
            return self
                .host_note
                .as_ref()
                .map(|(text, _)| match &self.router_line {
                    Some((line, _)) => (format!("{text}\n{line}"), false),
                    None => (text.clone(), false),
                });
        };
        if self.level.is_empty() && matches!(rt.state(), ConnState::Connected(_)) {
            return Some(("Waiting for the host to choose the level...".into(), true));
        }
        match rt.state() {
            ConnState::Connecting => Some((format!("Connecting to {addr}..."), true)),
            // T08-074: the sentence says what happened and what to do.
            ConnState::Refused(r) => Some((
                ss2_ui::coop_addr::refused_text_with_mods(r, addr, &crate::coop_net::mod_names()),
                true,
            )),
            ConnState::Lost(r) => Some((ss2_ui::coop_addr::lost_text(r), true)),
            // T08-114: how long there is hope, so that nobody sits before a picture that never moves again.
            ConnState::Connected(_) if rt.link().reconnect_left_us().is_some() => {
                let left = rt
                    .link()
                    .reconnect_left_us()
                    .unwrap_or(0)
                    .div_ceil(1_000_000);
                Some((format!("Reconnecting to the host... {left}"), false))
            }
            ConnState::Connected(_) => match rt.link().snapshot_age_us() {
                None => Some(("Waiting for the host's first snapshot...".into(), true)),
                // T08-113: a host who starts the level again, loads a game or chooses a level answers all the while.
                Some(age)
                    if age > 1_500_000
                        && (self.host_on_stats || rt.link().silence_us() < HOST_SILENT_US) =>
                {
                    Some((WAITING_FOR_HOST.into(), false))
                }
                Some(age) if age > 1_500_000 => Some(("Reconnecting to the host...".into(), false)),
                Some(_) => None,
            },
        }
    }

    fn is_over(&self) -> bool {
        matches!(&self.live, Live::Client { rt, .. } if matches!(rt.state(), ConnState::Refused(_) | ConnState::Lost(_)))
    }

    /// Why the run is over: a refused or lost connection that stayed so for a few seconds (the app goes back to the menu).
    pub(crate) fn ended(&self) -> Option<String> {
        let Live::Client { addr, rt } = &self.live else {
            return None;
        };
        match rt.state() {
            ConnState::Refused(r) if self.ended_for > ENDED_AFTER => Some(
                ss2_ui::coop_addr::refused_text_with_mods(r, addr, &crate::coop_net::mod_names()),
            ),
            ConnState::Lost(r) if self.ended_for > ENDED_AFTER => {
                Some(ss2_ui::coop_addr::lost_text(r))
            }
            _ => None,
        }
    }

    /// The seat of the local player on a client that is connected (`None` on a host and before the join).
    pub(crate) fn client_slot(&self) -> Option<ss2_game::coop::PlayerSlot> {
        match &self.live {
            Live::Client { rt, .. } => match rt.state() {
                ConnState::Connected(slot) => Some(*slot),
                _ => None,
            },
            Live::Host { .. } => None,
        }
    }

    /// Leaves the co-op game: a host tells its clients it is stopping, a client says goodbye (T08-058).
    /// Idempotent (T08-072): every exit path of the app may call it, only the first one sends.
    pub(crate) fn leave(&mut self) {
        if std::mem::replace(&mut self.left, true) {
            return;
        }
        self.beacon = None;
        let now = self.clock.now_us();
        match &mut self.live {
            Live::Host { rt, .. } => rt.shutdown(now),
            Live::Client { rt, .. } => {
                rt.disconnect();
                rt.idle(now);
            }
        }
        // T08-087: the clients were told first; now the router forgets the port (a few seconds at most).
        self.mapper = None;
    }

    /// A client's connection state (tests).
    #[cfg(test)]
    fn live_state(&self) -> &ConnState {
        match &self.live {
            Live::Client { rt, .. } => rt.state(),
            Live::Host { .. } => panic!("a host has no connection state"),
        }
    }

    /// The connection in words, for the window title and the log.
    pub(crate) fn status(&self) -> String {
        status_of(&self.live)
    }
}

#[cfg(test)]
impl CoopApp {
    /// T08-119: what the host's loop cost since the last call; `None` for a client.
    #[cfg(test)]
    pub(crate) fn host_cost(&mut self) -> Option<coop_runtime::HostCost> {
        match &mut self.live {
            Live::Host { rt, .. } => Some(rt.take_cost()),
            Live::Client { .. } => None,
        }
    }

    /// T08-119: the bytes a second the host's link sends, over the last second; `None` for a client.
    #[cfg(test)]
    pub(crate) fn host_out_per_sec(&self) -> Option<u64> {
        match &self.live {
            Live::Host { rt, .. } => Some(rt.link().endpoint().stats().bytes_out_per_sec),
            Live::Client { .. } => None,
        }
    }

    /// Whether a press of the grenade or the reload key waits to be told to the host.
    #[cfg(test)]
    pub(crate) fn holds_a_press(&self) -> bool {
        self.keys.holds_a_press()
    }

    /// T08-025b: what this client hears and does is recorded in `dir`.
    #[cfg(test)]
    pub(crate) fn record_for_test(&mut self, dir: &std::path::Path) {
        if let Live::Client { rt, .. } = &mut self.live {
            let recorder = crate::coop_tape::Recorder::create(dir, &self.name).unwrap();
            rt.link_mut().record(recorder);
        }
    }

    /// T08-121: the host of a test is a dedicated server (nobody plays on its machine), as the app starts one.
    pub(crate) fn serve_dedicated_for_test(&mut self) {
        self.dedicated = true;
    }

    /// T08-116: a host over a link of the test's own, on the clock the test keeps (no socket, no search beacon, no
    /// router): the app plays the level as a hosted game does.
    pub(crate) fn host_for_test(
        transport: Box<dyn ss2_transport::Transport>,
        clock: AppClock,
        name: &str,
    ) -> Self {
        Self {
            beacon: None,
            clock,
            watch: Default::default(),
            live: Live::Host {
                port: 0,
                rt: coop_net::host_with(AppTransport::Test(transport), ""),
            },
            level: String::new(),
            following: None,
            idle_at: 0,
            keys: Default::default(),
            stats_log: 0.0,
            stats_clients: 0,
            ended_for: 0.0,
            host_on_stats: false,
            host_note: None,
            mapper: None,
            router_line: None,
            name: coop_runtime::sanitize_player_name(name, 0),
            dedicated: false,
            left: false,
            look: String::new(),
            look_in: 0.0,
            showing: Showing::default(),
            host_part: None,
            scene_votes: None,
            level_showing: 0,
            level_mark: 0,
        }
    }
}

impl Drop for CoopApp {
    fn drop(&mut self) {
        self.leave();
    }
}

fn status_of(live: &Live) -> String {
    match live {
        Live::Host { port, rt } => {
            let n = rt.clients().count();
            format!("hosting on UDP port {port}, {n} client(s)")
        }
        Live::Client { addr, rt } => match rt.state() {
            ConnState::Connecting => format!("connecting to {addr}"),
            ConnState::Connected(slot) => format!("connected as player {}", slot.0),
            ConnState::Refused(reason) => format!("refused: {reason}"),
            ConnState::Lost(reason) => format!("connection lost ({reason})"),
        },
    }
}

/// Whether the launch flags ask for a co-op client.
pub(crate) fn requested_client() -> bool {
    requested().is_some_and(|a| matches!(a.role, CoopRole::Client { .. }))
}

/// Whether this run is a co-op run (a co-op flag was given).
pub(crate) fn requested() -> Option<&'static CoopArgs> {
    coop_runtime::launch_args()
}

#[cfg(test)]
#[path = "coop_app_tests.rs"]
mod tests;

/// T08-145: where the Cancel button of the wait for a host stands, canvas units. It is a finger's size: a touch player has no
/// Escape key.
pub(crate) fn cancel_rect() -> ss2_ui::Rect {
    use ss2_ui::{CANVAS_H, CANVAS_W, Rect};
    Rect {
        x: CANVAS_W / 2.0 - 220.0,
        y: CANVAS_H * 0.66,
        w: 440.0,
        h: 120.0,
    }
}

/// T08-145: the way out of the wait for a host (the connection, the host's choice of a level): a button to press or tap, and a line
/// under it that names the keys. `label` and `hint` are said in the player's language already.
pub(crate) fn draw_cancel(list: &mut ss2_ui::DrawList, label: &str, hint: &str) {
    use ss2_ui::{CANVAS_W, Color, Quad, TextAlign, TextRun, Vec2};
    let rect = cancel_rect();
    list.quads.push(Quad {
        rect,
        color: Color([0.35, 0.08, 0.05, 0.9]),
    });
    let line = |y: f32, text: &str, size: f32| TextRun {
        pos: Vec2 {
            x: CANVAS_W / 2.0,
            y,
        },
        text: text.to_owned().into(),
        size,
        color: Color([1.0, 0.9, 0.5, 1.0]),
        align: TextAlign::Center,
        wrap: None,
        spans: Vec::new(),
    };
    list.texts.push(line(rect.y + 34.0, label, 48.0));
    list.texts.push(line(rect.y + rect.h + 36.0, hint, 34.0));
}

/// Draw `text` over the screen: on a black picture when `cover` (no world to show yet), else on a strip. A `\n` starts another line
/// (T08-087: the host's banner has the router's answer on a second one, in smaller type).
pub(crate) fn draw_banner(list: &mut ss2_ui::DrawList, text: &str, cover: bool) {
    use ss2_ui::geometry::COVER;
    use ss2_ui::{CANVAS_H, CANVAS_W, Color, Quad, Rect, TextAlign, TextRun, Vec2};
    const STEP: f32 = 46.0;
    // T10-185: the renderer cuts a line off after its second row, and lays that one over the line below. So only a sentence
    // that stands alone may take two rows; what is longer is broken here, into rows of the smaller letters.
    const BIG_ROW: usize = 52;
    const SMALL_ROW: usize = 74;
    let alone = text.lines().count() < 2;
    let mut lines: Vec<(String, f32)> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let length = line.chars().count();
        if i == 0 && length <= BIG_ROW * if alone { 2 } else { 1 } {
            lines.push((line.to_owned(), 48.0));
        } else if length <= SMALL_ROW {
            lines.push((line.to_owned(), 34.0));
        } else {
            let rows = ss2_ui::notice::wrap(line, SMALL_ROW);
            lines.extend(rows.into_iter().map(|row| (row, 34.0)));
        }
    }
    let extra = lines.len().saturating_sub(1) as f32 * STEP;
    let first_y = CANVAS_H * 0.46 - extra / 2.0;
    let (y, h, alpha) = if cover {
        (COVER.y, COVER.h, 1.0)
    } else {
        (first_y - 0.04 * CANVAS_H, 140.0 + extra, 0.6)
    };
    list.quads.push(Quad {
        rect: Rect {
            x: COVER.x,
            y,
            w: COVER.w,
            h,
        },
        color: Color([0.0, 0.0, 0.0, alpha]),
    });
    for (i, (line, size)) in lines.into_iter().enumerate() {
        list.texts.push(TextRun {
            pos: Vec2 {
                x: CANVAS_W / 2.0,
                y: first_y + STEP * i as f32,
            },
            text: line.into(),
            size,
            color: Color([1.0, 0.9, 0.5, 1.0]),
            align: TextAlign::Center,
            wrap: None,
            spans: Vec::new(),
        });
    }
}

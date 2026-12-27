//! T07-100, data-gated, does nothing unless asked: one lift with two players, a host (the whole app, a hosted game on a
//! clock the tool keeps) and a guest (a replica that follows him over an in-memory link). It joins two tools:
//! [`super::Run`] of `campaign_guest_tests.rs` and the list of rides of `campaign_lifts_tests.rs`. It says how far the
//! guest's own picture of himself on the lift is from the host's, how it jerks, and what becomes of the one who was
//! not on it when it went. Nothing is judged: it prints. Needs the game data; what it prints is game content and stays out
//! of the repository. How to start it: `docs/SCENARIOS.md`.

use super::super::stuck::lifts as one;
use super::*;
use ss2_core::math::Mat4;

/// Who stands where when the lift goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Who {
    /// Both on it.
    Both,
    /// The host on it, the guest beside it.
    Host,
    /// The guest on it, the host beside it.
    Guest,
    /// Both on it, and the guest falls to his death in the middle of the way.
    Dies,
    /// Both on it, and the guest jumps once a second.
    Hops,
}

/// How a picture of someone who stands on the lift moves against the lift.
#[derive(Default)]
struct Slip {
    first: Option<Vec3>,
    last: Option<Vec3>,
    /// The farthest from his first place, the biggest step in a frame, frames with a step over 2 cm.
    off: f32,
    step: (f32, f32),
    jerks: u32,
    frames: u32,
}

impl Slip {
    fn see(&mut self, on_lift: Vec3, t: f32) {
        let first = *self.first.get_or_insert(on_lift);
        self.off = self.off.max(on_lift.distance(first));
        if let Some(last) = self.last {
            let step = on_lift.distance(last);
            if step > self.step.0 {
                self.step = (step, t);
            }
            if step > 0.02 {
                self.jerks += 1;
            }
        }
        self.last = Some(on_lift);
        self.frames += 1;
    }

    fn text(&self) -> String {
        format!(
            "slips {:.2} m, biggest step {:.3} m at {:.1} s, {} of {} frames over 2 cm",
            self.off, self.step.0, self.step.1, self.jerks, self.frames
        )
    }
}

fn placed(s: &PlaySession, id: EntityId) -> Mat4 {
    s.gameplay()
        .mover_placed(id, None)
        .unwrap_or(Mat4::IDENTITY)
}

/// `SS2_LIFTS_DUO` is a list of `both`, `host`, `guest` (who stands on the lift) and `dies` (both, and the guest dies as by a
/// fall in the middle), `hops` (both, and the guest jumps once a second). `SS2_LIFTS_LEVEL`, `SS2_LIFTS_ONLY`,
/// `SS2_LIFTS_CLIP` and `SS2_LIFTS_CHAPTER` name the ride as the lines of `every_lift_carries_him` do; `SS2_GUEST_LINK` the link.
#[test]
#[allow(clippy::too_many_lines)]
fn two_on_a_lift() {
    let (Ok(_), Ok(who), Ok(level), Ok(only)) = (
        ss2_testkit::game_data_dir(),
        std::env::var("SS2_LIFTS_DUO"),
        std::env::var("SS2_LIFTS_LEVEL"),
        std::env::var("SS2_LIFTS_ONLY"),
    ) else {
        eprintln!("skipped: no game data, or no ride asked for");
        return;
    };
    ss2_core::logging::init_for_tests();
    let chapter = std::env::var("SS2_LIFTS_CHAPTER").ok();
    let clip = std::env::var("SS2_LIFTS_CLIP").ok();
    let seconds = std::env::var("SS2_LIFTS_SECONDS")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(90.0);
    let trace = std::env::var_os("SS2_LIFTS_TRACE").is_some();
    let word = std::env::var("SS2_GUEST_LINK").unwrap_or_default();
    let asks = Arc::new(Asks {
        link: link_by(&word),
        bursts: bursts_by(&word),
        guest_does: false,
        most: 0.0,
        late: 0.0,
        dies: 0.0,
        all: false,
        lives: 0.5,
        pack: 1,
        dies_all: false,
        bad_last: false,
    });
    for who in [
        ("both", Who::Both),
        ("host", Who::Host),
        ("guest", Who::Guest),
        ("dies", Who::Dies),
        ("hops", Who::Hops),
    ]
    .into_iter()
    .filter(|(n, _)| who.split(',').any(|w| w == *n))
    .map(|(_, w)| w)
    {
        let Some(mut run) = Run::start(&level, chapter.as_deref(), asks.clone()) else {
            return;
        };
        run.join("Ann");
        for _ in 0..240 {
            run.step();
            run.kill_old();
        }
        let orders = one::orders(run.g());
        let Some(order) = orders.iter().find(|o| {
            let name = format!(
                "{}#{}",
                run.g().entity_name(o.mover).unwrap_or("?"),
                o.mover.index()
            );
            name.starts_with(only.as_str())
                && clip.as_ref().is_none_or(|c| o.clip.as_ref() == Some(c))
        }) else {
            eprintln!("LIFT DUO {level} {only}: no such ride");
            return;
        };
        let mover = order.mover;
        let mut places = one::stands(&run.d, mover);
        let all = places.clone();
        let value = |(p, edge): &(Vec3, f32)| edge.min(3.0) + 4.0 * one::floor_share(&all, *p);
        places.sort_by(|a, b| value(b).total_cmp(&value(a)));
        let Some(&(middle, _)) = places.first() else {
            eprintln!("LIFT DUO {level} {only}: no place to stand");
            return;
        };
        let second = places
            .iter()
            .map(|(p, _)| *p)
            .find(|p| (1.0..3.0).contains(&p.distance(middle)) && (p.y - middle.y).abs() < 0.6)
            .unwrap_or(middle);
        let now = placed(run.d.session(), mover);
        let board = now.transform_point3(middle);
        // Where nothing beside it can be stood on, the one left behind waits where the chapter put him.
        let outside = one::beside(&run.d, mover, board).unwrap_or_else(|| run.d.session().feet());
        let (host_at, guest_at) = match who {
            Who::Both | Who::Dies | Who::Hops => (board, now.transform_point3(second)),
            Who::Host => (board, outside),
            Who::Guest => (outside, board),
        };
        run.d.teleport(host_at + Vec3::Y * 0.05);
        run.d
            .playing_mut()
            .session
            .as_seat(GUEST, |s| s.teleport(guest_at + Vec3::Y * 0.05));
        for _ in 0..90 {
            run.step();
            run.kill_old();
        }
        // What its script waits for, one after another, until it goes.
        let clock = |run: &Run| {
            let m = run.g().mover(mover)?;
            let name = run.g().mover_clip(mover)?.name.to_string();
            (m.state == ss2_game::mechanisms::MoverState::Moving
                && order
                    .clip
                    .as_ref()
                    .is_none_or(|c| c.eq_ignore_ascii_case(&name)))
            .then_some(())
        };
        for (event, wait) in one::plan(order) {
            if clock(&run).is_some() {
                break;
            }
            if let Some((object, name)) = event
                && one::listens(run.g(), object, &name)
            {
                run.d.playing_mut().session.gameplay_mut().send_event_after(
                    GameEvent::Named {
                        name,
                        object: Some(object),
                    },
                    0.0,
                );
            }
            let end = run.time() + wait;
            while run.time() < end && clock(&run).is_none() {
                run.step();
                run.kill_old();
            }
        }
        let started = clock(&run).is_some();
        if !started {
            run.d.playing_mut().session.gameplay_mut().mover_play_named(
                mover,
                order.clip.as_deref(),
                false,
            );
        }
        for guest in &mut run.guests {
            guest.hops = who == Who::Hops;
        }
        let began = run.time();
        let (mut host_slip, mut own, mut drawn_host) =
            (Slip::default(), Slip::default(), Slip::default());
        let mut truth = Slip::default();
        let (mut hop_first, mut hop_off, mut landings, mut was_grounded) =
            (None::<Vec3>, 0.0_f32, 0, true);
        let mut lift_step = (0.0_f32, 0.0_f32);
        let mut lift_last: Option<Vec3> = None;
        let mut rest = 0;
        let mut moved_guest: Option<String> = None;
        let mut guest_last = guest_at;
        let mut back: Option<f32> = None;
        let mut gone = 0.0_f32;
        let len = run.g().mover(mover).map_or(0.0, |m| m.anim_len);
        let mut dead = false;
        let before = run
            .guests
            .first()
            .map(|g| g.s.prediction_stats())
            .unwrap_or_default();
        while run.time() - began < seconds {
            if !run.step() {
                eprintln!("LIFT DUO the level ended");
                break;
            }
            run.kill_old();
            // As the app does after each of a guest's frames: the others are drawn between two snapshots, on their lifts.
            for guest in &mut run.guests {
                if let Some(t) = guest.rt.link().render_time_us() {
                    guest.s.set_render_time_us(t);
                }
            }
            let t = run.time() - began;
            if who == Who::Dies && !dead && t > (len * 0.5).min(seconds * 0.5) {
                dead = true;
                run.d
                    .playing_mut()
                    .session
                    .as_seat(GUEST, |s| s.hurt_by_world(1.0e6));
            }
            let session = run.d.session();
            let lift = placed(session, mover);
            let moving = session.gameplay().mover(mover).is_some_and(|m| {
                m.state == ss2_game::mechanisms::MoverState::Moving
                    && (m.looping || m.clock() <= f64::from(m.anim_len))
            });
            rest = if moving { 0 } else { rest + 1 };
            let host_feet = session.feet();
            let guest_truth = session.player_info(GUEST).map(|p| (p.feet, p.grounded));
            let Some(guest) = run.guests.first() else {
                break;
            };
            let its = guest.s.gameplay().replica_local_id(mover.to_u64());
            let seen = placed(&guest.s, its);
            let at = seen.transform_point3(middle);
            if let Some(last) = lift_last {
                let step = at.distance(last);
                if step > lift_step.0 {
                    lift_step = (step, t);
                }
            }
            lift_last = Some(at);
            let my = guest.s.visual_feet();
            if moving {
                if who != Who::Guest {
                    host_slip.see(lift.inverse().transform_point3(host_feet), t);
                    if let Some(p) = guest.s.player_info(PlayerSlot(0)) {
                        drawn_host.see(seen.inverse().transform_point3(p.feet), t);
                    }
                }
                if who != Who::Host {
                    own.see(seen.inverse().transform_point3(my), t);
                    if let Some((p, _)) = guest_truth {
                        truth.see(lift.inverse().transform_point3(p), t);
                    }
                }
            }
            if let Some((p, grounded)) = guest_truth
                && who == Who::Hops
                && moving
                && grounded
            {
                let on = lift.inverse().transform_point3(p);
                landings += u32::from(!was_grounded);
                hop_off = hop_off.max(on.distance(*hop_first.get_or_insert(on)));
            }
            was_grounded = guest_truth.is_some_and(|(_, grounded)| grounded);
            if let Some((p, _)) = guest_truth {
                if p.distance(guest_last) > 3.0 && moved_guest.is_none() {
                    moved_guest = Some(format!(
                        "the level put him from {} to {} at {t:.1} s",
                        super::super::stuck::at(guest_last),
                        super::super::stuck::at(p)
                    ));
                }
                guest_last = p;
            }
            if trace && ((t * 60.0).round() as u32).is_multiple_of(6) {
                eprintln!(
                    "LIFT DUO TRACE {t:.2} lift {} (guest sees {}) host {} guest {:?} he sees himself at {}",
                    super::super::stuck::at(lift.transform_point3(middle)),
                    super::super::stuck::at(at),
                    super::super::stuck::at(host_feet),
                    guest_truth.map(|(p, _)| super::super::stuck::at(p)),
                    super::super::stuck::at(my),
                );
            }
            let away = lift.transform_point3(middle).distance(board);
            gone = gone.max(away);
            if back.is_none() && gone > 0.5 && away < 0.4 {
                back = Some(t);
            }
            // The ones on it are looked at to its end, the one left behind for longer.
            if rest > 240 && (matches!(who, Who::Both | Who::Dies | Who::Hops) || back.is_some()) {
                break;
            }
        }
        let session = run.d.session();
        let g = session.gameplay();
        let lift = placed(session, mover).transform_point3(middle);
        let on_lift = |p: Option<usize>| p.and_then(|p| g.mover_of_part(p)) == Some(mover);
        let host_on = on_lift(session.stands_on_part());
        let portals: Vec<(String, Vec3)> = g
            .portal_models()
            .iter()
            .filter(|(id, _, _)| g.portal_active(*id))
            .map(|(id, _, m)| {
                let to = m.transform_point3(Vec3::ZERO);
                let name = g.entity_name(*id).unwrap_or("?");
                (format!("{name} at {}", super::super::stuck::at(to)), to)
            })
            .collect();
        let stats = run
            .guests
            .first()
            .map(|g| g.s.prediction_stats())
            .unwrap_or_default();
        eprintln!(
            "LIFT DUO {level} {only} {:?} link {word:?} {who:?}: {}; host ends {:.1} m, guest {:.1} m from the lift ({}, {}); the host {} on it; way {gone:.1} m, back {back:?}; active portals {:?}; {}",
            order.clip,
            if started {
                "its script started it"
            } else {
                "STARTED BY HAND"
            },
            session.feet().distance(lift),
            guest_last.distance(lift),
            super::super::stuck::at(session.feet()),
            super::super::stuck::at(guest_last),
            if host_on { "is" } else { "is not" },
            portals.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            moved_guest.unwrap_or_else(|| "nobody moved him".into()),
        );
        // The one who is left behind: where each portal that is on takes him.
        let guest_on = |run: &Run| {
            let s = run.guests.first().map(|g| &g.s);
            s.and_then(|s| {
                Some((
                    s.visual_feet(),
                    s.gameplay().mover_of_part(s.stands_on_part()?)?,
                ))
            })
        };
        eprintln!(
            "LIFT DUO   the guest stands on {:?}",
            guest_on(&run).map(|(p, id)| (super::super::stuck::at(p), id.index()))
        );
        if who == Who::Hops {
            eprintln!(
                "LIFT DUO   he jumped and came down {landings} times, at most {hop_off:.2} m from where he began on it"
            );
        }
        if who == Who::Host || who == Who::Dies {
            for (name, to) in &portals {
                run.d
                    .playing_mut()
                    .session
                    .as_seat(GUEST, |s| s.teleport(*to + Vec3::Y * 0.1));
                for _ in 0..120 {
                    run.step();
                    run.kill_old();
                }
                let session = run.d.session();
                let there = session.player_info(GUEST).map_or(*to, |p| p.feet);
                eprintln!(
                    "LIFT DUO   {name} takes him to {}, {:.1} m from the host, {:.1} m from the lift",
                    super::super::stuck::at(there),
                    there.distance(session.feet()),
                    there.distance(placed(session, mover).transform_point3(middle))
                );
            }
        }
        // Or he goes over the edge where the lift stood: does he land on it, or die and come back, and where?
        if who == Who::Host {
            run.d
                .playing_mut()
                .session
                .as_seat(GUEST, |s| s.teleport(board + Vec3::Y * 0.1));
            let (mut died, mut lowest) = (None, board.y);
            let from = run.time();
            while run.time() - from < 14.0 && run.step() {
                run.kill_old();
                if let Some(p) = run.d.session().player_info(GUEST) {
                    if !p.alive && died.is_none() {
                        died = Some(run.time() - from);
                    }
                    lowest = lowest.min(p.feet.y);
                }
            }
            let session = run.d.session();
            let there = session.player_info(GUEST).map_or(board, |p| p.feet);
            eprintln!(
                "LIFT DUO   he jumps after it: died {died:?}, fell {:.1} m, 14 s later at {}, {:.1} m from the host, {:.1} m from the lift; he stands on {:?}",
                board.y - lowest,
                super::super::stuck::at(there),
                there.distance(session.feet()),
                there.distance(placed(session, mover).transform_point3(middle)),
                guest_on(&run).map(|(_, id)| id.index()),
            );
        }
        if who != Who::Guest {
            eprintln!("LIFT DUO   the host on the host's: {}", host_slip.text());
            eprintln!("LIFT DUO   the host on the guest's: {}", drawn_host.text());
        }
        if who != Who::Host {
            eprintln!("LIFT DUO   the guest on the host's: {}", truth.text());
            eprintln!("LIFT DUO   the guest on his own: {}", own.text());
            eprintln!(
                "LIFT DUO   corrections {} of {} checks, {} snaps, mean {:.3} m, biggest {:.3} m; the lift's biggest step on his screen {:.3} m at {:.1} s",
                stats.corrections - before.corrections,
                stats.checks - before.checks,
                stats.snaps - before.snaps,
                stats.mean_error,
                stats.max_error,
                lift_step.0,
                lift_step.1
            );
        }
    }
}

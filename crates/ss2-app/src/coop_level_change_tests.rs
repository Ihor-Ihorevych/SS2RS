//! T08-058: the host moves to another level, restarts one, leaves, or is busy loading, over the real endpoints
//! (loopback, injected clock) with real test-room `PlaySession`s on both sides. The replica must end up agreeing with
//! the host (`first_difference`) after every change, keep its seat, and never be thrown out while the host is not
//! stepping or the client loads for a long time.

use std::sync::Arc;

use ss2_game::coop::{CoopReplica, NetInput, PlayerSlot};
use ss2_game::play::PlaySession;
use ss2_game::play::coop_debug::first_difference;
use ss2_sim::{EntityId, Record, RecordValue, Transform};
use ss2_transport::{LoopbackNet, Transport};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use super::{NetClientLink, NetHostLink, client_over, host_over};
use crate::coop_runtime::{ClientRuntime, ConnState, HostRuntime, LevelAnnounce};

const DT: f32 = 1.0 / 60.0;
const FRAME_US: u64 = 16_667;

fn session(ids: &[u32]) -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    let records: Vec<Record> = ids
        .iter()
        .map(|&id| {
            Record {
                placement: Some(Transform::from_translation([id as f32, 0.0, -4.0])),
                ..Record::new(id, "SLeggedCharacterEntity")
            }
            .member("CEntityProperties", "4", RecordValue::Text("Target".into()))
            .member("CEntity", "1", RecordValue::Int(id.into()))
            .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
            .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
            .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
            .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
            .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
        })
        .collect();
    s.gameplay_mut().spawn_records(&records);
    s
}

/// A client's game that counts the snapshots it was given.
struct Rep {
    s: PlaySession,
    applied: u32,
}

impl Rep {
    fn new(s: PlaySession) -> Self {
        Self { s, applied: 0 }
    }
}

impl CoopReplica for Rep {
    fn become_replica(&mut self, local: PlayerSlot) {
        self.s.become_replica(local);
    }
    fn predict(&mut self, tick: u32, input: &NetInput, dt: f32) {
        self.s.predict(tick, input, dt);
    }
    fn apply_snapshot(&mut self, tick: u32, acked: u32, bytes: &[u8]) {
        self.applied += 1;
        self.s.apply_snapshot(tick, acked, bytes);
    }
    fn apply_event(&mut self, bytes: &[u8]) {
        self.s.apply_event(bytes);
    }
}

struct Rig<T: Transport> {
    host: HostRuntime<NetHostLink<T>>,
    client: ClientRuntime<NetClientLink<T>>,
    now: u64,
}

fn rig() -> Rig<impl Transport> {
    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    Rig {
        host: host_over(ht),
        client: client_over(ct, server, "Ann", 0).manual_adopt(),
        now: 0,
    }
}

impl<T: Transport> Rig<T> {
    /// Frames of the host (stepping `hs`) and of the client (playing `cs`, or only keeping alive without a game).
    fn run(&mut self, hs: &mut PlaySession, cs: &mut Option<Rep>, frames: usize) {
        let input = NetInput {
            yaw: 0.3,
            ..NetInput::default()
        };
        for _ in 0..frames {
            self.now += FRAME_US;
            self.host.frame(hs, &input, DT, self.now);
            match cs {
                Some(s) => self.client.frame(s, &input, DT, self.now),
                None => self.client.idle(self.now),
            }
        }
    }

    /// The host is not stepping (a loading or statistics screen) for `secs` of clock; the client plays or idles.
    fn host_busy(&mut self, cs: &mut Option<Rep>, secs: u64) {
        let input = NetInput::default();
        let end = self.now + secs * 1_000_000;
        while self.now < end {
            self.now += FRAME_US;
            self.host.idle(self.now);
            match cs {
                Some(s) => self.client.frame(s, &input, DT, self.now),
                None => self.client.idle(self.now),
            }
        }
    }

    /// The client is loading (no game, only the connection kept up) for `secs` while the host plays on.
    fn client_loads(&mut self, hs: &mut PlaySession, secs: u64) {
        let end = self.now + secs * 1_000_000;
        while self.now < end {
            self.run(hs, &mut None, 1);
        }
    }

    fn seat(&self) -> Option<u8> {
        match self.client.state() {
            ConnState::Connected(s) => Some(s.0),
            _ => None,
        }
    }

    /// The client joins the host's first level `name` with its own session of it.
    fn join(&mut self, hs: &mut PlaySession, name: &str, ids: &[u32]) -> Rep {
        self.host.begin_level(hs, name);
        let mut cs = None;
        self.run(hs, &mut cs, 60);
        assert_eq!(self.client.pending_level().unwrap().level, name);
        let mut rs = Rep::new(session(ids));
        self.client.adopt_announced();
        self.client.rebind(&mut rs);
        let mut cs = Some(rs);
        self.run(hs, &mut cs, 90);
        let rs = cs.unwrap();
        assert_eq!(first_difference(hs, &rs.s), None);
        rs
    }
}

/// (a) The host goes from one level to the next: the announcement comes first, the old game gets nothing more, the
/// client keeps its seat, and the new replica agrees with the host.
#[test]
fn the_host_moves_to_the_next_level_and_the_replica_follows() {
    let mut r = rig();
    let mut a = session(&[1, 2]);
    let old = r.join(&mut a, "1_1_jungle", &[1, 2]);
    assert_eq!(r.seat(), Some(1));
    let applied = old.applied;

    let mut b = session(&[5, 6, 7]);
    r.host.begin_level(&mut b, "1_2_ApproachingVillage");
    assert_eq!(
        b.seat_count(),
        2,
        "the client's seat is taken in the next level"
    );
    assert_eq!(b.player_name(PlayerSlot(1)), Some("Ann"));
    let mut cs = Some(old);
    r.run(&mut b, &mut cs, 40);
    let pending = r.client.pending_level().cloned().unwrap();
    assert_eq!(pending.level, "1_2_ApproachingVillage");
    assert_eq!(
        cs.as_ref().unwrap().applied,
        applied,
        "the old game gets nothing of the new level"
    );

    let mut rb = Rep::new(session(&[5, 6, 7]));
    r.client.rebind(&mut rb);
    assert!(r.client.pending_level().is_none());
    let mut cs = Some(rb);
    r.run(&mut b, &mut cs, 90);
    assert_eq!(r.seat(), Some(1));
    assert_eq!(first_difference(&b, &cs.as_ref().unwrap().s), None);
    assert_eq!(cs.as_ref().unwrap().s.gameplay().alive_puppets().count(), 3);
}

/// T12-027: a client names the host tick its screen shows with every shot, and the host judges the shot against the
/// world of that tick. The connection's ticks go on over a level change while each level's session is new, so the
/// session must count with the connection: on the second level every named tick was "in the future" and no shot was
/// judged as its shooter saw it.
#[test]
fn a_shot_on_the_second_level_is_judged_as_its_shooter_saw_it_too() {
    let mut r = rig();
    let mut a = session(&[1, 2]);
    let old = r.join(&mut a, "1_1_jungle", &[1, 2]);
    assert_eq!(a.net_tick(), r.host.tick());
    assert!(a.rewound_puppet_positions(r.host.tick() - 6).is_some());

    let mut b = session(&[5, 6]);
    r.host.begin_level(&mut b, "1_2_ApproachingVillage");
    let mut cs = Some(old);
    r.run(&mut b, &mut cs, 40);
    assert_eq!(b.net_tick(), r.host.tick(), "the tick on its snapshots");
    assert_eq!(
        b.rewound_puppet_positions(r.host.tick() - 6)
            .map(|c| c.len()),
        Some(2)
    );
    // Now, and what is still to come, are the live world.
    assert!(b.rewound_puppet_positions(r.host.tick()).is_none());
}

/// (b) A restart of the same level is a new start: the counter rises and the client rebuilds its game.
#[test]
fn a_restart_of_the_same_level_is_followed_too() {
    let mut r = rig();
    let mut a = session(&[1, 2]);
    let old = r.join(&mut a, "1_1_jungle", &[1, 2]);
    let before = r.client.session_counter();

    // The team died: the same level, a fresh session, the same name.
    let mut again = session(&[1, 2]);
    r.host.begin_level(&mut again, "1_1_jungle");
    let mut cs = Some(old);
    r.run(&mut again, &mut cs, 30);
    let pending = r.client.pending_level().cloned().unwrap();
    assert_eq!(pending.level, "1_1_jungle");
    assert_eq!(pending.counter, before + 1);

    let mut fresh = Rep::new(session(&[1, 2]));
    r.client.rebind(&mut fresh);
    let mut cs = Some(fresh);
    r.run(&mut again, &mut cs, 90);
    assert_eq!(first_difference(&again, &cs.as_ref().unwrap().s), None);
    assert_eq!(r.seat(), Some(1));
}

/// (c) A client that joins while the host is on its loading or statistics screen waits, is not dropped, and is told the
/// level as soon as the host plays.
#[test]
fn a_client_that_joins_while_the_host_is_busy_waits_and_is_then_told_the_level() {
    let mut r = rig();
    let mut none = None;
    // The host has no frames for ten seconds (the connection handshake and keep-alive run in `idle`).
    r.host_busy(&mut none, 10);
    assert!(
        !matches!(r.client.state(), ConnState::Lost(_) | ConnState::Refused(_)),
        "{:?}",
        r.client.state()
    );
    assert!(r.client.announced().is_none());

    let mut a = session(&[1]);
    r.host.begin_level(&mut a, "1_1_jungle");
    r.run(&mut a, &mut none, 60);
    assert_eq!(r.seat(), Some(1));
    assert_eq!(r.client.pending_level().unwrap().level, "1_1_jungle");
    assert_eq!(a.seat_count(), 2);
}

/// (c) The same for a client that is already playing when the host goes to its statistics screen and loads the next
/// level for a long while: it is not dropped.
#[test]
fn a_long_host_pause_does_not_drop_a_playing_client() {
    let mut r = rig();
    let mut a = session(&[1]);
    let old = r.join(&mut a, "1_1_jungle", &[1]);
    let mut cs = Some(old);
    r.host_busy(&mut cs, 20);
    assert_eq!(r.seat(), Some(1));
}

/// (d) A slow loader: the client needs a long time, the host plays on; the new level's snapshots that arrive meanwhile
/// are not applied to anything, and once the game is ready it gets a state that agrees with the host.
#[test]
fn a_client_that_loads_for_a_long_time_is_kept_and_catches_up() {
    let mut r = rig();
    let mut a = session(&[1, 2]);
    let old = r.join(&mut a, "1_1_jungle", &[1, 2]);

    let mut b = session(&[5, 6]);
    r.host.begin_level(&mut b, "1_2_ApproachingVillage");
    let mut cs = Some(old);
    r.run(&mut b, &mut cs, 20);
    assert!(r.client.pending_level().is_some());
    drop(cs);
    // Twelve seconds of loading, host stepping the whole time (snapshots flow and are acked at transport level).
    r.client_loads(&mut b, 12);
    assert_eq!(r.seat(), Some(1), "{:?}", r.client.state());

    let mut rb = Rep::new(session(&[5, 6]));
    r.client.rebind(&mut rb);
    let mut cs = Some(rb);
    r.run(&mut b, &mut cs, 120);
    assert_eq!(first_difference(&b, &cs.as_ref().unwrap().s), None);
}

/// (f) Two level changes in a row: the client loads only the newest, and ends in the right game.
#[test]
fn two_level_changes_in_a_row_leave_the_client_in_the_last_one() {
    let mut r = rig();
    let mut a = session(&[1]);
    let old = r.join(&mut a, "1_1_jungle", &[1]);

    let mut b = session(&[5]);
    r.host.begin_level(&mut b, "1_2_ApproachingVillage");
    r.run(&mut b, &mut None, 1);
    let mut c = session(&[8, 9]);
    r.host.begin_level(&mut c, "1_3_next");
    let mut cs = Some(old);
    r.run(&mut c, &mut cs, 30);
    let pending = r.client.pending_level().cloned().unwrap();
    assert_eq!(pending.level, "1_3_next");

    let mut rc = Rep::new(session(&[8, 9]));
    r.client.rebind(&mut rc);
    let mut cs = Some(rc);
    r.run(&mut c, &mut cs, 90);
    assert_eq!(first_difference(&c, &cs.as_ref().unwrap().s), None);

    // And one more change after the client has followed the previous one.
    let mut d = session(&[3]);
    r.host.begin_level(&mut d, "1_4_more");
    r.run(&mut d, &mut cs, 5);
    assert_eq!(r.client.pending_level().unwrap().level, "1_4_more");
    let mut rd = Rep::new(session(&[3]));
    r.client.rebind(&mut rd);
    let mut cs = Some(rd);
    r.run(&mut d, &mut cs, 90);
    assert_eq!(first_difference(&d, &cs.as_ref().unwrap().s), None);
    assert_eq!(r.seat(), Some(1));
}

/// (g) The host quits to the menu: the client is told why, at once, and does not have to wait for a timeout.
#[test]
fn the_host_quitting_tells_the_client() {
    let mut r = rig();
    let mut a = session(&[1]);
    let old = r.join(&mut a, "1_1_jungle", &[1]);
    let mut cs = Some(old);
    r.host.shutdown(r.now);
    r.run(&mut a, &mut cs, 3);
    assert_eq!(
        *r.client.state(),
        ConnState::Lost("the host stopped".into())
    );
}

#[test]
fn the_announcement_names_the_level_and_the_start() {
    let a = LevelAnnounce {
        counter: 2,
        level: "x".into(),
        mark: None,
    };
    assert_eq!(LevelAnnounce::decode(&a.encode()), Some(a.clone()));
    // T08-191: what the file holds stands behind what an older build reads.
    let marked = LevelAnnounce {
        mark: Some(7),
        ..a.clone()
    };
    let bytes = marked.encode();
    assert!(bytes.starts_with(&a.encode()));
    assert_eq!(LevelAnnounce::decode(&bytes), Some(marked));
}

/// T08-191: a guest whose file of the level holds other things leaves and says why; one with the same file, and one whose
/// host does not say, play on.
#[test]
fn a_guest_with_another_version_of_the_level_leaves() {
    for (hosts, own, stays) in [(7, 7, true), (7, 8, false), (0, 8, true), (7, 0, true)] {
        let mut r = rig();
        r.host.set_level_mark(hosts);
        let mut a = session(&[1]);
        let mut cs = Some(r.join(&mut a, "1_1_jungle", &[1]));
        r.client.leave_another_version(own);
        r.run(&mut a, &mut cs, 30);
        let why = ConnState::Lost(ss2_ui::coop_addr::ANOTHER_VERSION_OF_THE_LEVEL.into());
        assert_eq!(*r.client.state() != why, stays, "{hosts} {own}");
        assert_eq!(r.host.guests() == 1, stays, "the seat, {hosts} {own}");
    }
}

/// T08-076: a client that joins a game in progress is shown the secrets the host found and hears the music the host's
/// script started, over the real endpoints (the roster of the host repeats the music for a joiner).
#[test]
fn a_joiner_gets_the_secrets_and_the_scripted_music_of_the_host() {
    use ss2_game::music::{ForceSound, MusicType};
    let secrets = |mut s: PlaySession| {
        let records: Vec<Record> = (21..24)
            .map(|id| Record {
                placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
                ..Record::new(id, "CSecretEntity")
            })
            .collect();
        s.gameplay_mut().spawn_records(&records);
        s
    };
    let mut r = rig();
    let mut host = secrets(session(&[1]));
    r.host.begin_level(&mut host, "1_1_jungle");
    let mut none = None;
    r.run(&mut host, &mut none, 60);
    // The host's play goes on: two secrets found, a script's boss music.
    host.gameplay_mut().replica_set_secrets_found(2);
    host.gameplay_mut().music_mut().force_music(
        "Continuous",
        &ForceSound::Given(Some("Sounds/Music/boss.ogg".into())),
    );
    let mut rs = Rep::new(secrets(session(&[1])));
    r.client.adopt_announced();
    r.client.rebind(&mut rs);
    let mut cs = Some(rs);
    r.run(&mut host, &mut cs, 400);
    let rs = cs.unwrap();
    assert!(rs.applied > 0);
    assert_eq!(rs.s.gameplay().secrets_found(), 2);
    assert_eq!(
        rs.s.level_statistics(0).secrets,
        host.level_statistics(0).secrets
    );
    assert_eq!(
        rs.s.gameplay().music().current(),
        Some(MusicType::Continuous)
    );
    assert_eq!(
        rs.s.gameplay().music().slot_sound(MusicType::Continuous),
        Some("Sounds/Music/boss.ogg")
    );
}

/// T06-015b: the level's sound entities are commanded by scripts only, which a client does not run: it queues what the
/// host's audio layer was given, and a client that joins later gets the loops that play.
#[test]
fn a_client_queues_the_level_sounds_the_hosts_scripts_play() {
    use ss2_game::entities::StaticSoundCommand as C;
    let (looped, once) = (EntityId::from_u64(501), EntityId::from_u64(502));
    let mut r = rig();
    let mut host = session(&[1]);
    // A loop started before anyone joined; the host's app has long taken the command.
    host.gameplay_mut()
        .inject_static_sound(C::PlayLooping(looped));
    let _ = host.gameplay_mut().take_static_sound_commands();
    let mut cs = Some(r.join(&mut host, "1_1_jungle", &[1]));
    r.run(&mut host, &mut cs, 200);
    let heard = |cs: &mut Option<Rep>| {
        cs.as_mut()
            .unwrap()
            .s
            .gameplay_mut()
            .take_static_sound_commands()
    };
    // Told again and again, started once.
    assert_eq!(heard(&mut cs), [C::PlayLooping(looped)]);

    for command in [C::PlayOnce(once), C::Stop(looped)] {
        host.gameplay_mut().inject_static_sound(command);
        // As the app does once a frame.
        let _ = host.gameplay_mut().take_static_sound_commands();
        r.run(&mut host, &mut cs, 10);
        assert_eq!(heard(&mut cs), [command]);
    }
    r.run(&mut host, &mut cs, 200);
    assert_eq!(heard(&mut cs), []);
}

/// A static model entity, as the level file would place it.
fn gate(s: &mut PlaySession, id: u32) -> EntityId {
    let record = Record {
        placement: Some(Transform::from_translation([0.0, 0.0, -8.0])),
        ..Record::new(id, "CStaticModelEntity")
    }
    .member(
        "CStaticModelProperties",
        "1",
        RecordValue::Text("Models/Gate.mdl".into()),
    );
    let report = s.gameplay_mut().spawn_records(&[record]);
    report.entities[0].1.unwrap()
}

/// The puppet of [`session`]`(&[1])`.
fn the_puppet(s: &PlaySession) -> EntityId {
    s.gameplay().alive_puppets().next().unwrap().entity
}

/// T08-077: scripts run on the host alone, so a client is told the clips they start on static models and characters,
/// also when it joins after they started, and its macro clock runs so that they play on.
#[test]
fn a_client_plays_the_clips_the_hosts_scripts_start() {
    let clips = |s: &PlaySession, id| -> Vec<String> {
        s.gameplay()
            .macro_animations(id)
            .iter()
            .map(|a| a.clip.clone())
            .collect()
    };
    let level = || {
        let mut s = session(&[1]);
        let model = gate(&mut s, 2);
        (s, model)
    };
    let mut r = rig();
    let (mut host, model) = level();
    let puppet = the_puppet(&host);
    // Opened before anyone joined.
    assert!(
        host.gameplay_mut()
            .script_anim_command(model, "PlayAnimStay", "Open")
    );
    r.host.begin_level(&mut host, "1_1_jungle");
    let mut none = None;
    r.run(&mut host, &mut none, 60);
    let mut rs = Rep::new(level().0);
    r.client.adopt_announced();
    r.client.rebind(&mut rs);
    let mut cs = Some(rs);
    r.run(&mut host, &mut cs, 200);
    let client = &cs.as_ref().unwrap().s;
    assert_eq!(clips(client, model), ["Open"]);
    assert!(clips(client, puppet).is_empty());
    // Told again and again, started once.
    let started = client.gameplay().macro_animations(model)[0].started_tick;
    let clock = client.gameplay().macro_clock_seconds();
    r.run(&mut host, &mut cs, 200);
    let client = &cs.as_ref().unwrap().s;
    assert_eq!(
        client.gameplay().macro_animations(model)[0].started_tick,
        started
    );
    assert!(client.gameplay().macro_clock_seconds() > clock + 2.0);

    assert!(
        host.gameplay_mut()
            .script_anim_command(puppet, "PlayAnimLoop", "Wave")
    );
    assert!(
        host.gameplay_mut()
            .script_anim_command(model, "StopAllAnims", "")
    );
    r.run(&mut host, &mut cs, 10);
    let client = &cs.as_ref().unwrap().s;
    assert_eq!(clips(client, puppet), ["Wave"]);
    assert!(clips(client, model).is_empty());
}

/// T08-077: a puppet the host's flamer set alight burns on the client too, for a late joiner as well.
#[test]
fn a_client_sees_the_hosts_puppets_burn() {
    let mut r = rig();
    let mut host = session(&[1]);
    r.host.begin_level(&mut host, "1_1_jungle");
    let puppet = the_puppet(&host);
    assert!(host.ignite_puppet(puppet));
    let mut cs = Some(r.join(&mut host, "1_1_jungle", &[1]));
    r.run(&mut host, &mut cs, 30);
    let burning = cs.as_ref().unwrap().s.burning_puppets();
    assert_eq!(burning.len(), 1);
    assert_eq!(burning[0].flames, 1);
    // The fire entity's life ends on the host.
    r.run(&mut host, &mut cs, 1800);
    assert!(host.burning_puppets().is_empty());
    assert!(cs.as_ref().unwrap().s.burning_puppets().is_empty());
}

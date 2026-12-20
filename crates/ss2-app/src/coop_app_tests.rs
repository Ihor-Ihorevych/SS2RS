//! The host and the client loops on two real `PlaySession`s of a small synthetic world (no game data), over the loopback.

use std::sync::Arc;

use ss2_core::math::Vec2;
use ss2_game::coop::PlayerSlot;
use ss2_game::play::{PlayInput, PlaySession};
use ss2_sim::{Record, RecordValue, Transform};
use ss2_transport::{HostConfig, HostEndpoint, LoopbackNet};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use crate::coop_net::{
    AppClock, NetHostLink, client_frame, client_over, handshake, host_frame, level_hash,
};
use crate::coop_runtime::{ConnState, HostRuntime, net_from_play};

fn session() -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    PlaySession::new(room, physics)
}

fn puppet(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Target".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

#[test]
fn a_client_session_ends_up_with_the_hosts_puppets_and_a_second_player() {
    let records = [
        puppet(1, [3.0, 0.0, -4.0]),
        puppet(2, [-2.5, 0.0, -6.25]),
        puppet(3, [1.0, 0.0, -9.0]),
    ];
    let (mut host, mut replica) = (session(), session());
    host.gameplay_mut().spawn_records(&records);
    replica.gameplay_mut().spawn_records(&records);

    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let mut cfg = HostConfig::new(handshake());
    cfg.mod_hash = level_hash("test_room");
    let mut hrt = HostRuntime::new(NetHostLink::new(HostEndpoint::new(ht, cfg)));
    let mut crt = client_over(ct, server, "Ann", "test_room", 0);

    // The frames run on the clock of the real time; the loopback needs only that time passes, so the frames are paced.
    let clock = AppClock::new();
    let dt = 1.0 / 60.0;
    for frame in 0..120 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        let look = Vec2::new(if frame < 10 { 4.0 } else { 0.0 }, 0.0);
        let input = PlayInput {
            look,
            ..PlayInput::default()
        };
        let (yaw, pitch) = host.turn_view(input.look);
        host_frame(
            &mut hrt,
            &clock,
            &mut host,
            &net_from_play(&input, yaw, pitch, 0, 0, 0),
            dt,
        );
        let (yaw, pitch) = replica.turn_view(input.look);
        client_frame(
            &mut crt,
            &clock,
            &mut replica,
            &net_from_play(&input, yaw, pitch, 0, 0, 0),
            dt,
        );
    }

    assert_eq!(*crt.state(), ConnState::Connected(PlayerSlot(1)));
    assert_eq!(host.seat_count(), 2, "the client has a seat on the host");
    assert_eq!(host.player_name(PlayerSlot(1)), Some("Ann"));
    assert_eq!(replica.gameplay().alive_puppets().count(), 3);
    for p in host.gameplay().alive_puppets() {
        assert!(replica.gameplay().puppet(p.entity).is_some());
    }
}

#[test]
fn a_banner_covers_the_screen_or_a_strip() {
    let mut list = ss2_ui::DrawList::default();
    super::draw_banner(&mut list, "Connecting...", true);
    assert_eq!(list.quads.len(), 1);
    assert_eq!(list.texts[0].text, "Connecting...");
    assert!(list.quads[0].rect.h >= ss2_ui::CANVAS_H);
    let mut strip = ss2_ui::DrawList::default();
    super::draw_banner(&mut strip, "x", false);
    assert!(strip.quads[0].rect.h < ss2_ui::CANVAS_H);
}

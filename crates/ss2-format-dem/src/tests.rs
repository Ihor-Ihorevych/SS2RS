use crate::bits::{BitReader, Kind, Value, decode_members};
use crate::puppet::{PUPPET_KINDS, PuppetState};
use crate::timeline::{Role, Timeline};
use crate::{Demo, Message, MessageType};

/// Builds bodies the way the spec describes them (a test-side writer; the crate only reads).
#[derive(Default)]
struct BitWriter {
    bits: Vec<bool>,
}

impl BitWriter {
    fn new() -> Self {
        BitWriter {
            bits: vec![false; 3],
        }
    }
    fn put(&mut self, v: u32, n: u32) {
        for i in 0..n {
            self.bits.push((v >> i) & 1 == 1);
        }
    }
    fn ulong(&mut self, v: u32) {
        if v < 0xff {
            self.put(0, 2);
            self.put(v, 8);
        } else if v < 0xffff {
            self.put(1, 2);
            self.put(v, 16);
        } else if v < 0xff_ffff {
            self.put(2, 2);
            self.put(v >> 16, 8);
            self.put(v & 0xffff, 16);
        } else {
            self.put(3, 2);
            self.put(v, 32);
        }
    }
    fn float(&mut self, f: f32) {
        let q = (f * 256.0).round() as i64;
        self.put(u32::from(q < 0), 1);
        self.ulong(q.unsigned_abs() as u32);
    }
    fn finish(mut self) -> Vec<u8> {
        // eight bits used in the last byte are written as 0
        let end = (self.bits.len() % 8) as u32;
        for i in 0..3 {
            self.bits[i] = (end >> i) & 1 == 1;
        }
        let mut out = vec![0u8; self.bits.len().div_ceil(8)];
        for (i, b) in self.bits.iter().enumerate() {
            if *b {
                out[i / 8] |= 1 << (i % 8);
            }
        }
        out
    }
}

#[test]
fn spec_test_vector_bit_layout() {
    // docs/re/demo-format.md test vector 3: member 30 (position x) = 503.8828125 = 128,994 / 256.
    // End mark 6, then index 30, sign 0, size 2 (24 bits), high 0x01, low 0xf7e2, least significant bit first.
    let mut w = BitWriter::new();
    w.put(30, 8);
    w.float(503.882_8);
    let body = w.finish();
    assert_eq!(body, [0xf6, 0x60, 0x80, 0xf8, 0x3d]);
    let m = decode_members(&body, &PUPPET_KINDS);
    assert!(m.complete);
    assert_eq!(m.values, vec![(30, Value::Float(503.882_8))]);
}

#[test]
fn integer_encodings_round_trip() {
    for v in [
        0u32,
        1,
        0xfe,
        0xff,
        0x1234,
        0xfffe,
        0xffff,
        0x12_3456,
        0xff_ffff,
        u32::MAX,
    ] {
        let mut w = BitWriter::new();
        w.ulong(v);
        let b = w.finish();
        assert_eq!(BitReader::new(&b).ulong(), Ok(v), "{v:#x}");
    }
    for f in [0.0f32, -1.5, 1e6, -3000.25, 0.00390625] {
        let mut w = BitWriter::new();
        w.float(f);
        let b = w.finish();
        assert_eq!(BitReader::new(&b).value(Kind::Float), Ok(Value::Float(f)));
    }
}

#[test]
fn puppet_state_follows_updates_and_death() {
    let mut w = BitWriter::new();
    w.put(0, 8);
    w.ulong(80); // max health
    w.put(4, 8);
    w.ulong(80); // health
    w.put(20, 8);
    w.put(1, 1); // alive
    for (i, f) in [(30u32, 10.0f32), (31, 2.5), (32, -7.0)] {
        w.put(i, 8);
        w.float(f);
    }
    let mut s = PuppetState::default();
    assert!(s.apply(&w.finish()).complete);
    assert_eq!(s.position(), Some([10.0, 2.5, -7.0]));
    assert_eq!((s.health, s.alive), (Some(80), Some(true)));

    let mut w = BitWriter::new();
    w.put(4, 8);
    w.ulong(0);
    w.put(20, 8);
    w.put(0, 1);
    w.put(90, 8); // a member of a derived class: reading stops, earlier members stay
    w.put(5, 3);
    let m = s.apply(&w.finish());
    assert!(!m.complete);
    assert_eq!((s.health, s.alive), (Some(0), Some(false)));
}

#[test]
fn the_game_info_tells_the_settings() {
    use crate::game_info::GameInfo;
    let mut w = BitWriter::new();
    for (index, value) in [(2, 245), (3, 243), (4, 26_600), (5, 445)] {
        w.put(index, 8);
        w.ulong(value);
    }
    w.put(7, 8);
    w.put(1, 1); // saving
    w.put(10, 8);
    w.ulong(4); // Hard
    w.put(26, 8);
    w.put(0, 1); // no lives
    w.put(29, 8);
    w.ulong(4); // enemy multiplier
    w.put(31, 8);
    w.ulong(50); // enemy max multiplier, per cent
    w.put(34, 8);
    w.put(1, 1); // combo weapons
    let mut game = GameInfo::default();
    assert_eq!((game.difficulty, game.enemy_multiplier), (3, -1));
    assert_eq!(game.enemy_max_multiplier, 100);
    assert!(game.apply(&w.finish()).complete);
    assert_eq!((game.kills, game.kills_total), (245, 243));
    assert_eq!((game.score, game.seconds_played), (26_600, 445));
    assert_eq!((game.game_type, game.difficulty), (1, 4));
    assert_eq!((game.enemy_multiplier, game.enemy_max_multiplier), (4, 50));
}

#[test]
fn bodies_out_of_order_or_past_the_end_stop_cleanly() {
    assert!(decode_members(&[], &PUPPET_KINDS).complete);
    // index 4 then index 3: order broken
    let mut w = BitWriter::new();
    w.put(4, 8);
    w.ulong(1);
    w.put(3, 8);
    w.ulong(1);
    let m = decode_members(&w.finish(), &PUPPET_KINDS);
    assert_eq!(m.values.len(), 1);
    assert!(!m.complete);
    // a 24-bit value cut short
    let m = decode_members(&[0x05, 0x1e, 0x02], &PUPPET_KINDS);
    assert!(!m.complete);
}

fn s(x: &str) -> Vec<u8> {
    let mut v = (x.len() as u16).to_le_bytes().to_vec();
    v.extend_from_slice(x.as_bytes());
    v
}

fn tiny_demo() -> Vec<u8> {
    let sec = 1i64 << 32;
    let mut d = b"DMSTAVTR".to_vec();
    d.extend(16u32.to_le_bytes());
    d.extend(b"TIME");
    d.extend((10 * sec).to_le_bytes());
    // block 1: connect, strings, a puppet create
    d.extend(b"TIME");
    d.extend((10 * sec).to_le_bytes());
    d.extend(b"MSGS");
    d.push(4);
    d.extend(s("$Version: test$"));
    d.extend(s("DemoRec"));
    d.extend(s("Content/Levels/Test.wld"));
    d.extend([1, 16]);
    d.extend((10 * sec).to_le_bytes());
    d.push(9);
    d.extend(s("Content/SeriousSam2/Databases/Puppets/Enemies/Test.ep"));
    d.extend(7u32.to_le_bytes());
    let mut w = BitWriter::new();
    w.put(1, 8);
    w.ulong(7);
    w.put(4, 8);
    w.ulong(60); // health
    w.put(20, 8);
    w.put(1, 1);
    for i in 30..33 {
        w.put(i, 8);
        w.float(1.0);
    }
    w.put(36, 8);
    w.float(0.5); // heading
    let body = w.finish();
    d.push(10);
    d.extend(500u32.to_le_bytes());
    d.extend(u32::MAX.to_le_bytes());
    d.push(0);
    d.extend(0x1c003u32.to_le_bytes());
    d.extend((body.len() as u16).to_le_bytes());
    d.extend(&body);
    d.push(7);
    d.extend(1u16.to_le_bytes());
    d.extend(9000u32.to_le_bytes());
    d.extend(600u32.to_le_bytes());
    d.push(13);
    d.extend(600u32.to_le_bytes());
    d.push(0);
    // block 2: the puppet dies, a keep-alive, an RPC
    d.extend(b"TIME");
    d.extend((11 * sec).to_le_bytes());
    d.extend(b"MSGS");
    let mut w = BitWriter::new();
    w.put(4, 8);
    w.ulong(0); // health
    w.put(20, 8);
    w.put(0, 1);
    w.put(36, 8);
    w.float(1.5); // heading
    let body = w.finish();
    d.push(12);
    d.extend(500u32.to_le_bytes());
    d.push(body.len() as u8);
    d.extend(&body);
    d.push(16);
    d.push(15);
    d.push(0);
    d.extend(500u32.to_le_bytes());
    d.extend(3u32.to_le_bytes());
    d.extend(2u16.to_le_bytes());
    d.extend([1, 2]);
    // block 3: deleted
    d.extend(b"TIME");
    d.extend((12 * sec).to_le_bytes());
    d.extend(b"MSGS");
    d.push(11);
    d.extend(500u32.to_le_bytes());
    d.extend(b"DMEN");
    d
}

#[test]
fn a_synthetic_demo_reads_and_builds_a_timeline() {
    let demo = Demo::from_bytes(&tiny_demo()).unwrap();
    assert_eq!(demo.recorder_slot, 16);
    assert_eq!(demo.blocks.len(), 3);
    assert_eq!(demo.world(), Some("Content/Levels/Test.wld"));
    assert_eq!(demo.duration_seconds(), 2.0);
    let c = demo.counts();
    assert_eq!(c[&MessageType::CreateEntity], 1);
    assert_eq!(c[&MessageType::InitialUpdate], 1);
    assert_eq!(c[&MessageType::UnreliableRpc], 1);
    assert!(matches!(
        demo.blocks[1].messages[2],
        Message::Rpc { function: 3, .. }
    ));

    let tl = Timeline::build(&demo);
    let e = tl.puppets().next().unwrap();
    assert_eq!(e.role(), Role::Enemy);
    assert_eq!(e.params_name(), Some("Test"));
    assert!(e.in_snapshot);
    assert_eq!(tl.seconds(e.died_at.unwrap()), 1.0);
    assert_eq!(tl.seconds(e.deleted_at.unwrap()), 2.0);
    assert_eq!(e.position_at(e.created_at), Some([1.0, 1.0, 1.0]));
    // the health and heading tracks (T11-019): what the create said, then the update's values
    let (t0, t1) = (demo.blocks[0].time, demo.blocks[1].time);
    assert_eq!((e.health_at(t0), e.health_at(t1)), (Some(60), Some(0)));
    assert_eq!((e.heading_at(t0), e.heading_at(t1)), (Some(0.5), Some(1.5)));
    assert_eq!(e.armor_at(t0), None);
    assert_eq!(e.heading_at(t0 - 1), None, "nothing before the create");
    assert_eq!(tl.alive_count(Role::Enemy, demo.blocks[0].time), 1);
    assert_eq!(tl.alive_count(Role::Enemy, demo.blocks[1].time), 0);
    // the static entity from the initial update knows its level id from the remap list
    assert!(
        tl.entities
            .iter()
            .any(|e| e.handle == 600 && e.level_id == Some(9000))
    );
}

#[test]
fn every_truncation_and_many_corruptions_fail_without_panicking() {
    let good = tiny_demo();
    for n in 0..good.len() {
        assert!(Demo::from_bytes(&good[..n]).is_err(), "prefix {n} accepted");
    }
    // xorshift corruption of single bytes; the result may parse or not, but must not panic
    let mut x = 0x2545_f491_4f6c_dd1du64;
    for _ in 0..20_000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let mut d = good.clone();
        let at = (x as usize) % d.len();
        d[at] ^= (x >> 32) as u8 | 1;
        if let Ok(demo) = Demo::from_bytes(&d) {
            let tl = Timeline::build(&demo);
            let _ = tl.alive_count(Role::Enemy, tl.end_time);
        }
    }
    // random bodies through the member decoder
    for _ in 0..20_000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let len = (x % 40) as usize;
        let body: Vec<u8> = (0..len)
            .map(|i| (x >> (i % 8 * 8)) as u8 ^ i as u8)
            .collect();
        let _ = PuppetState::default().apply(&body);
    }
}

/// The shipped demos (and any other `.dem` under `Content/SeriousSam2/Demos/`) read to their
/// last byte; prints the level, the length and the message counts. Skips without `SS2_DATA_DIR`.
#[test]
fn every_demo_of_the_install_reads() {
    let dir = ss2_testkit::require_game_data!();
    let demos = dir.join("Content/SeriousSam2/Demos");
    let mut files: Vec<_> = std::fs::read_dir(&demos)
        .map(|r| r.filter_map(|e| e.ok()).map(|e| e.path()).collect())
        .unwrap_or_default();
    files.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dem")));
    files.sort();
    let mut shipped = 0;
    for path in &files {
        let bytes = std::fs::read(path).unwrap();
        let demo = Demo::from_bytes(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let tl = Timeline::build(&demo);
        // every call on a puppet the stream created is named, in either build (T11-018)
        let unnamed: Vec<u32> = tl
            .calls
            .iter()
            .filter(|c| {
                c.name.is_none()
                    && tl
                        .puppets()
                        .any(|e| e.handle == c.handle && e.exists_at(c.time))
            })
            .map(|c| c.id)
            .collect();
        assert!(unnamed.is_empty(), "{}: {unnamed:?}", path.display());
        let counts: Vec<String> = demo
            .counts()
            .iter()
            .map(|(k, v)| format!("{} {v}", k.name()))
            .collect();
        let enemies = tl.puppets().filter(|e| e.role() == Role::Enemy).count();
        let enemy_deaths = tl
            .puppets()
            .filter(|e| e.role() == Role::Enemy && e.died_at.is_some())
            .count();
        println!(
            "{}: {} B, {}, {:.2} s, {} steps, slot {}; {}; enemies {} ({} died), NPCs {}, player track {} samples",
            path.file_name().unwrap().to_string_lossy(),
            bytes.len(),
            demo.world().unwrap_or("?"),
            demo.duration_seconds(),
            demo.blocks.len(),
            demo.recorder_slot,
            counts.join(", "),
            enemies,
            enemy_deaths,
            tl.puppets().filter(|e| e.role() == Role::Npc).count(),
            tl.player().map_or(0, |p| p.track.len()),
        );
        // every create and update body of the classes with a table reads to its end
        read_every_body(&demo);
        let player = tl.player().unwrap();
        println!(
            "  pitch samples {}, tool samples {}, projectiles {}, items {}",
            player.pitch_track.len(),
            player.tool_track.len(),
            tl.entities
                .iter()
                .filter(|e| e.thing() == Some(crate::members::Thing::Projectile))
                .count(),
            tl.entities
                .iter()
                .filter(|e| e.thing() == Some(crate::members::Thing::Item))
                .count(),
        );
        assert!(
            player.pitch_track.iter().all(|(_, p)| p.abs() < 1.6),
            "{name_of}: the pitch is a look angle",
            name_of = path.display()
        );
        assert!(tl.chapter.is_some(), "the player names its chapter");
        let game = tl.game.expect("one game info entity");
        println!("  {game:?}");
        assert!(
            (1..=5).contains(&game.difficulty) && game.kills_total > 0,
            "{game:?}"
        );
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let expect = match name.as_str() {
            "Demo_0001.dem" => Some((2_029_309, 350, 306, 186, 244_672)),
            "Demo_0002.dem" => Some((1_052_862, 295, 280, 117, 95_223)),
            "Demo_0003.dem" => Some((1_430_104, 301, 274, 171, 141_725)),
            _ => None,
        };
        if let Some((size, creates, deletes, initial, updates)) = expect {
            shipped += 1;
            let c = demo.counts();
            assert_eq!(bytes.len(), size, "{name}");
            assert_eq!(c[&MessageType::CreateEntity], creates, "{name}");
            assert_eq!(c[&MessageType::DeleteEntity], deletes, "{name}");
            assert_eq!(c[&MessageType::InitialUpdate], initial, "{name}");
            assert_eq!(c[&MessageType::Update], updates, "{name}");
            assert_eq!(demo.recorder_slot, 16);
            assert!(
                tl.player().is_some_and(|p| p.track.len() > 100),
                "{name}: player track"
            );
            assert!(enemies > 0, "{name}: no enemy");
            let player = tl.player().unwrap();
            assert!(
                !player.health_track.is_empty() && player.heading_track.len() > 10,
                "{name}: the player's health and heading are tracked"
            );
        }
    }
    assert_eq!(
        shipped,
        3,
        "the three shipped demos were not all found in {}",
        demos.display()
    );
}

#[test]
fn a_body_that_fills_its_last_byte_reads() {
    // end mark, index 4 and a 16-bit health, then three one-bit members: 56 bits, so the mark
    // says 0 and all eight bits of the last byte are used
    let mut w = BitWriter::new();
    w.put(4, 8);
    w.ulong(0x1234);
    for index in 6..9 {
        w.put(index, 8);
        w.put(1, 1);
    }
    let body = w.finish();
    assert_eq!((body.len(), body[0] & 7), (7, 0));
    let m = decode_members(&body, &PUPPET_KINDS);
    assert!(m.complete, "{m:?}");
    assert_eq!(m.values.len(), 4);
}

#[test]
fn the_class_tables_have_the_members_the_spec_lists() {
    use crate::members::{self, Thing};
    for (code, len) in [
        (0x1c003, 84),
        (0x1c004, 82),
        (0x1c007, 90),
        (0x11000, 26),
        (0x11001, 131),
        (0x13001, 26),
        (0x16013, 29),
        (0x16017, 22),
        (0x17016, 4),
        (0x19001, 34),
        (86_019, 21),
    ] {
        assert_eq!(
            members::kinds_of(code).map(<[Kind]>::len),
            Some(len),
            "{code:#x}"
        );
    }
    assert_eq!(members::PLAYER_KINDS_SHIPPED.len(), 128);
    assert_eq!(Thing::of(0x16017), Some(Thing::Projectile));
    assert_eq!(Thing::of(0x1c003), None);
    // item classes whose size comes after "Item" count too
    assert_eq!(Thing::of(86_274), Some(Thing::Item));
    // a prop's position follows the quaternion of its placement
    assert_eq!(members::PROP_KINDS[25..28], [Kind::Float; 3]);
}

/// A create message of the tiny demos below.
fn create(d: &mut Vec<u8>, handle: u32, class: u32, body: &[u8]) {
    d.push(10);
    d.extend(handle.to_le_bytes());
    d.extend(u32::MAX.to_le_bytes());
    d.push(0);
    d.extend(class.to_le_bytes());
    d.extend((body.len() as u16).to_le_bytes());
    d.extend(body);
}

fn update(d: &mut Vec<u8>, handle: u32, body: &[u8]) {
    d.push(12);
    d.extend(handle.to_le_bytes());
    d.push(body.len() as u8);
    d.extend(body);
}

#[test]
fn the_player_pitch_tools_and_projectiles_reach_the_timeline() {
    let sec = 1i64 << 32;
    let block = |d: &mut Vec<u8>, t: i64| {
        d.extend(b"TIME");
        d.extend((t * sec).to_le_bytes());
        d.extend(b"MSGS");
    };
    let mut d = b"DMSTAVTR".to_vec();
    d.extend(16u32.to_le_bytes());
    d.extend(b"TIME");
    d.extend((10 * sec).to_le_bytes());
    block(&mut d, 10);
    d.push(9);
    d.extend(s("Content/Tools/PlayerWeapon_Test_R.ctl"));
    d.extend(34u32.to_le_bytes());
    d.push(9);
    d.extend(s("Content/Projectiles/Rocket.ep"));
    d.extend(35u32.to_le_bytes());
    d.push(9);
    d.extend(s(""));
    d.extend(36u32.to_le_bytes());
    let mut w = BitWriter::new();
    w.put(63, 8);
    w.ulong(34);
    create(&mut d, 1, 0x11001, &w.finish());
    let mut w = BitWriter::new();
    w.put(0, 8);
    w.put(0, 8);
    w.ulong(1); // the brain drives puppet 1
    create(&mut d, 2, 0x11000, &w.finish());
    let mut w = BitWriter::new();
    w.put(3, 8);
    w.ulong(35);
    for (i, f) in [(9u32, 1.0f32), (11, 3.0)] {
        w.put(i, 8);
        w.float(f);
    }
    create(&mut d, 3, 0x16017, &w.finish());
    block(&mut d, 11);
    let mut w = BitWriter::new();
    w.put(7, 8);
    w.float(0.25);
    update(&mut d, 2, &w.finish());
    let mut w = BitWriter::new();
    w.put(63, 8);
    w.ulong(36); // the empty string: nothing in the hand
    update(&mut d, 1, &w.finish());
    let mut w = BitWriter::new();
    w.put(10, 8);
    w.float(2.0);
    update(&mut d, 3, &w.finish());
    d.extend(b"DMEN");

    let tl = Timeline::build(&Demo::from_bytes(&d).unwrap());
    let (t0, t1) = (10 * sec, 11 * sec);
    let player = tl.player().unwrap();
    assert_eq!(
        player.tool_at(0, t0),
        Some("Content/Tools/PlayerWeapon_Test_R.ctl")
    );
    assert_eq!(player.tool_at(0, t1), None);
    assert_eq!(player.tool_at(1, t0), None);
    assert_eq!(
        (player.pitch_at(t0), player.pitch_at(t1)),
        (Some(0.0), Some(0.25))
    );
    let rocket = tl.entities.iter().find(|e| e.handle == 3).unwrap();
    assert_eq!(rocket.params_name(), Some("Rocket"));
    // the create leaves y at the default, the update moves it
    assert_eq!(rocket.position_at(t0), Some([1.0, 0.0, 3.0]));
    assert_eq!(rocket.position_at(t1), Some([1.0, 2.0, 3.0]));
}

/// Decodes every create and update body with its class's member table and reports, per class,
/// those that do not read to their end.
fn read_every_body(demo: &Demo) {
    use crate::members;
    use std::collections::BTreeMap;
    let mut player: &[Kind] = &members::PLAYER_KINDS;
    let mut classes: BTreeMap<u32, u32> = BTreeMap::new();
    let mut counts: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
    for (_, m) in demo.messages() {
        let (handle, body) = match m {
            Message::CreateEntity {
                handle,
                class_code,
                body,
                ..
            } => {
                // the handle may have been another entity's before
                classes.insert(*handle, *class_code);
                if *class_code == 0x11001 && !decode_members(body, player).complete {
                    player = &members::PLAYER_KINDS_SHIPPED;
                }
                (handle, body)
            }
            Message::Update { handle, body, .. } => (handle, body),
            _ => continue,
        };
        let Some(&class) = classes.get(handle) else {
            continue;
        };
        let kinds = if class == 0x11001 {
            Some(player)
        } else {
            members::kinds_of(class)
        };
        let Some(kinds) = kinds.filter(|_| !body.is_empty()) else {
            continue;
        };
        let (bodies, partial) = counts.entry(class).or_default();
        *bodies += 1;
        *partial += usize::from(!decode_members(body, kinds).complete);
    }
    let (mut bodies, mut partial) = (0, 0);
    for (class, (b, p)) in &counts {
        bodies += b;
        partial += p;
        if *p > 0 {
            println!("  class {class:#x}: {p} of {b} bodies do not read to their end");
        }
    }
    println!("  {partial} of {bodies} bodies do not read to their end");
    assert!(partial * 1000 < bodies, "{partial} of {bodies}");
}

/// T09-110: the player puppet's create names the current chapter by handle, the remap list its
/// level-file id; the member sits at the same place from the end in both player tables.
#[test]
fn the_timeline_says_which_chapter_the_player_was_in() {
    for member in [111u8, 108] {
        let mut w = BitWriter::new();
        w.put(u32::from(member), 8);
        w.put(0, 8); // the handle's high byte
        w.ulong(600);
        let body = w.finish();
        let kinds: &[_] = if member == 111 {
            &crate::members::PLAYER_KINDS
        } else {
            &crate::members::PLAYER_KINDS_SHIPPED
        };
        assert_eq!(crate::timeline::chapter_handle(&body, kinds), Some(600));
    }
}

#[test]
fn a_call_is_named_by_its_number_and_its_targets_class() {
    use crate::calls::name_of;
    // the same number on two classes is two functions
    assert_eq!(name_of("SPropEntity", 93, false), Some("Destroy"));
    assert_eq!(
        name_of("SHealthItemLEntity", 93, false),
        Some("OnItemPicked")
    );
    // a legged character has the puppet's calls and its own
    let legged = "SLeggedCharacterEntity";
    assert_eq!(name_of(legged, 137, false), Some("DoExplode"));
    assert_eq!(name_of(legged, 261, false), Some("DoKnockOut"));
    assert_eq!(name_of("SAircraftCharacterEntity", 261, false), None);
    // the shipped demos' build numbers the puppet calls differently
    assert_eq!(name_of(legged, 132, true), Some("DoExplode"));
    assert_eq!(name_of(legged, 261, true), Some("DoGenericLeapOntoFoe"));
    assert_eq!(name_of(legged, 137, true), None);
    assert_eq!(name_of("SDoorEntity", 93, false), None);
}

/// A level door's updates and a pickup call reach the timeline when the caller gives the level's
/// classes; without them the doors are not read.
#[test]
fn doors_and_calls_on_level_entities_need_the_levels_classes() {
    let sec = 1i64 << 32;
    let block = |d: &mut Vec<u8>, t: i64| {
        d.extend(b"TIME");
        d.extend((t * sec).to_le_bytes());
        d.extend(b"MSGS");
    };
    let door = |d: &mut Vec<u8>, kind: u8, state: Option<u32>, offset: f32| {
        let mut w = BitWriter::new();
        w.put(3, 8);
        w.float(offset);
        if let Some(v) = state {
            w.put(4, 8);
            w.ulong(v);
        }
        let body = w.finish();
        d.push(kind);
        d.extend(700u32.to_le_bytes());
        d.push(body.len() as u8);
        d.extend(body);
    };
    let mut d = b"DMSTAVTR".to_vec();
    d.extend(16u32.to_le_bytes());
    d.extend(b"TIME");
    d.extend((10 * sec).to_le_bytes());
    block(&mut d, 10);
    d.push(7);
    d.extend(2u16.to_le_bytes());
    for (level, handle) in [(9000u32, 700u32), (9001, 701)] {
        d.extend(level.to_le_bytes());
        d.extend(handle.to_le_bytes());
    }
    // opening, then an update with the time alone keeps the state
    door(&mut d, 13, Some(3), 0.125);
    block(&mut d, 11);
    door(&mut d, 12, None, 0.25);
    d.push(14);
    d.push(0);
    d.extend(701u32.to_le_bytes());
    d.extend(93u32.to_le_bytes());
    d.extend(8u16.to_le_bytes());
    d.extend(0u32.to_le_bytes());
    d.extend(55u32.to_le_bytes());
    d.extend(b"DMEN");
    let demo = Demo::from_bytes(&d).unwrap();

    let bare = Timeline::build(&demo);
    assert!(bare.doors.is_empty());
    assert_eq!((bare.calls.len(), bare.calls[0].name), (1, None));

    let tl = Timeline::build_with_level(&demo, |id| match id {
        9000 => Some("SDoorEntity"),
        9001 => Some("SHealthItemMEntity"),
        _ => None,
    });
    let at = |t: i64| tl.door_at(9000, t * sec).map(|s| (s.state, s.offset));
    assert_eq!(at(9), None);
    assert_eq!(at(10), Some((Some(3), 0.125)));
    assert_eq!(at(11), Some((Some(3), 0.25)));
    let call = &tl.calls[0];
    assert_eq!(call.name, Some("OnItemPicked"));
    assert_eq!(
        (call.level_id, call.word(1), call.word(2)),
        (Some(9001), Some(55), None)
    );
}

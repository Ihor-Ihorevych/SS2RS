use std::sync::{Arc, Mutex, PoisonError};

use super::*;
use crate::coop_runtime::encode_input;

/// A sink the tests read back.
#[derive(Clone, Default)]
pub(crate) struct Shared(pub(crate) Arc<Mutex<Vec<u8>>>);

impl Write for Shared {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn snapshot(tick: u32, bytes: Vec<u8>) -> ClientLinkEvent {
    ClientLinkEvent::Snapshot {
        tick,
        acked_input_tick: tick / 2,
        bytes,
    }
}

fn input(yaw: f32, buttons: u16) -> NetInput {
    NetInput {
        yaw,
        buttons,
        ..NetInput::default()
    }
}

/// Everything a link can tell, two inputs in between, and a word.
fn a_recording() -> (Vec<ClientLinkEvent>, Vec<u8>) {
    let out = Shared::default();
    let mut r = Recorder::over(Box::new(out.clone()), "test".into(), "Ann").unwrap();
    let first = [
        ClientLinkEvent::Connected { slot: 2 },
        ClientLinkEvent::Event { bytes: vec![7, 8] },
        snapshot(10, vec![1; 400]),
    ];
    let mut later = vec![1; 400];
    later[200] = 9;
    let second = [snapshot(12, later), ClientLinkEvent::AnotherHost];
    r.heard(&first, None);
    r.stepped(1, &encode_input(&input(0.0, 0)));
    r.heard(&second, Some(5));
    r.heard(&[], Some(5));
    r.stepped(2, &encode_input(&input(1.0, held::ALT_FIRE)));
    drop(r);
    let bytes = out.0.lock().unwrap().clone();
    (first.into_iter().chain(second).collect(), bytes)
}

#[test]
fn what_the_host_said_comes_back_before_the_tick_it_came_before() {
    let (events, file) = a_recording();
    let mut p = Player::parse(&file).unwrap();
    assert_eq!(p.name(), "Ann");
    assert!(matches!(p.step(), Next::Wait), "the host speaks first");
    assert_eq!(p.poll(), events[..3]);
    assert!(p.poll().is_empty(), "the tick comes first");
    assert_eq!(p.word(), None);
    assert!(matches!(p.step(), Next::Input(i) if i == input(0.0, 0)));
    assert!(matches!(p.step(), Next::Wait));
    assert_eq!(p.poll(), events[3..]);
    assert_eq!(p.word(), Some(5));
    // The view goes from one tick to the next with the frames between them.
    let half = p.coming(0.5).unwrap();
    assert!((half.yaw - 0.5).abs() < 1.0e-6);
    assert_eq!(fire_of(half), [false, true]);
    assert!(matches!(p.step(), Next::Input(_)));
    // It is over once.
    assert!(matches!(
        p.poll().as_slice(),
        [ClientLinkEvent::Disconnected { .. }]
    ));
    assert!(p.poll().is_empty());
}

#[test]
fn the_view_turns_the_short_way_round() {
    let out = Shared::default();
    let mut r = Recorder::over(Box::new(out.clone()), "test".into(), "Ann").unwrap();
    r.stepped(1, &encode_input(&input(3.1, 0)));
    r.stepped(2, &encode_input(&input(-3.1, 0)));
    drop(r);
    let mut p = Player::parse(&out.0.lock().unwrap().clone()).unwrap();
    assert!(matches!(p.step(), Next::Input(_)));
    let yaw = p.coming(0.5).unwrap().yaw;
    assert!((yaw - std::f32::consts::PI).abs() < 0.01, "{yaw}");
}

#[test]
fn a_cut_a_damaged_and_a_foreign_file_do_no_harm() {
    let (events, file) = a_recording();
    // The game that recorded it crashed: it plays up to there.
    for cut in 0..file.len() {
        let Ok(mut p) = Player::parse(&file[..cut]) else {
            continue;
        };
        let mut heard = Vec::new();
        for _ in 0..8 {
            heard.extend(p.poll());
            let _ = p.step();
        }
        let end = heard.pop();
        assert!(matches!(end, Some(ClientLinkEvent::Disconnected { .. })));
        assert_eq!(heard, events[..heard.len()]);
    }
    // Any byte changed: no panic, whatever it is taken for.
    for at in 0..file.len() {
        let mut bad = file.clone();
        bad[at] ^= 0x55;
        if let Ok(mut p) = Player::parse(&bad) {
            for _ in 0..8 {
                let _ = (p.poll(), p.step());
            }
        }
    }
    // Good checksums over nonsense.
    for data in [
        vec![],
        vec![0],
        vec![0, 200],
        vec![5, 1],
        vec![5; 20],
        vec![6, 1],
        vec![99],
    ] {
        let mut w = ReplayWriter::new(header("Ann")).unwrap();
        w.push(Record::Event { tick: 0, data }).unwrap();
        w.push(Record::Input {
            tick: 1,
            player: 0,
            data: vec![1, 2, 3],
        })
        .unwrap();
        let mut p = Player::parse(&w.finish()).unwrap();
        assert!(matches!(
            p.poll().as_slice(),
            [ClientLinkEvent::Disconnected { .. }]
        ));
        assert!(matches!(p.step(), Next::Wait));
    }
    let foreign = ReplayHeader {
        schema_hash: 1,
        build: "ss2rs 9.0".into(),
        ..header("Ann")
    };
    let file = ReplayWriter::new(foreign).unwrap().finish();
    let e = Player::parse(&file).err().unwrap();
    assert!(e.contains("ss2rs 9.0"), "{e}");
}

#[test]
fn only_the_newest_recordings_are_kept_and_no_other_file_is_touched() {
    let dir = std::env::temp_dir().join(format!("ss2rs-tape-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mine = |n: usize| dir.join(format!("co-op-{n}.{EXTENSION}"));
    for n in 1..=12 {
        std::fs::write(mine(n), "x").unwrap();
    }
    let others = ["co-op-1.txt", "co-op-mine.ss2replay", "save.ss2replay"];
    for o in others {
        std::fs::write(dir.join(o), "x").unwrap();
    }
    // T08-185: a host who does not let him in costs no recording and leaves none.
    for _ in 0..3 {
        let mut r = Recorder::create(&dir, "Ann").unwrap();
        let refused = ClientLinkEvent::Refused {
            reason: "the game is full".into(),
        };
        r.heard(&[refused], None);
        let path = r.path.clone();
        assert!(path.exists());
        drop(r);
        assert!(!path.exists());
    }
    assert_eq!(newest_first(&dir).len(), 12);
    let mut r = Recorder::create(&dir, "Ann").unwrap();
    r.heard(&[ClientLinkEvent::Connected { slot: 1 }], None);
    let path = r.path.clone();
    drop(r);
    assert!(Player::open(&path).is_ok());
    let left = (1..=12).filter(|n| mine(*n).exists()).collect::<Vec<_>>();
    assert_eq!(left, [4, 5, 6, 7, 8, 9, 10, 11, 12]);
    assert!(others.iter().all(|o| dir.join(o).exists()));
    // T08-025c: the list has them the newest first, each with its time.
    let list = newest_first(&dir);
    assert_eq!((list.len(), &list[0].0), (KEPT, &path));
    let second = std::time::UNIX_EPOCH + std::time::Duration::from_millis(12);
    assert_eq!(list[1], (mine(12), second));
    std::fs::remove_dir_all(&dir).unwrap();
}

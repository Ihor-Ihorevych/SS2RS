use std::sync::Mutex;

use ss2_audio_api::{PlayParams, SoundId};
use ss2_vfs::MemoryVfs;

use super::*;
use crate::{EngineConfig, NullDevice, wav};

const WAIT: Duration = Duration::from_secs(10);

/// A sink that records what the loader gave it.
#[derive(Default)]
struct Recorder {
    added: Mutex<Vec<(SoundId, SampleBuffer)>>,
    removed: Mutex<Vec<SoundId>>,
}

impl SoundSink for Recorder {
    fn add_sound(&self, sound: SoundId, buffer: SampleBuffer) {
        self.added.lock().unwrap().push((sound, buffer));
    }

    fn remove_sound(&self, sound: SoundId) {
        self.removed.lock().unwrap().push(sound);
    }
}

fn tone(rate: u32, channels: u8, frames: usize) -> Vec<u8> {
    let samples: Vec<f32> = (0..frames * usize::from(channels))
        .map(|i| 0.5 * (i as f32 * 0.05).sin())
        .collect();
    wav::encode_pcm16(rate, channels, &samples).unwrap()
}

/// A WAV of `channels` 16-bit channels, written by hand because `wav::encode_pcm16` writes one or two.
fn wide_wav(channels: u16, frames: u32) -> Vec<u8> {
    let data_len = frames * u32::from(channels) * 2;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&channels.to_le_bytes());
    b.extend_from_slice(&44_100u32.to_le_bytes());
    b.extend_from_slice(&(44_100 * u32::from(channels) * 2).to_le_bytes());
    b.extend_from_slice(&(channels * 2).to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    b.resize(b.len() + data_len as usize, 0);
    b
}

fn bank_with(files: &[(&str, Vec<u8>)], config: BankConfig) -> (SoundBank, Arc<Recorder>) {
    let vfs = MemoryVfs::from_files(files.iter().map(|(p, d)| (*p, d.as_slice()))).unwrap();
    let sink = Arc::new(Recorder::default());
    (SoundBank::new(Arc::new(vfs), sink.clone(), config), sink)
}

#[test]
fn a_path_gives_one_id_however_it_is_written() {
    let (mut bank, _) = bank_with(
        &[("sounds/a.wav", tone(22_050, 1, 100))],
        BankConfig::default(),
    );
    let a = bank.sound("Sounds/A.wav");
    assert_eq!(a, bank.sound("sounds\\a.WAV"));
    assert_eq!(a, bank.sound("/sounds/./a.wav"));
    let b = bank.sound("sounds/b.wav");
    assert_ne!(a, b);
    assert_eq!(bank.path_of(a).as_deref(), Some("sounds/a.wav"));
}

#[test]
fn a_sound_is_decoded_and_handed_to_the_sink() {
    let (mut bank, sink) = bank_with(
        &[
            ("m.wav", tone(22_050, 1, 441)),
            ("s.wav", tone(44_100, 2, 100)),
        ],
        BankConfig::default(),
    );
    let m = bank.sound("m.wav");
    let s = bank.sound("s.wav");
    assert!(bank.wait_idle(WAIT));
    assert_eq!(
        bank.status(m),
        Some(SoundStatus::Ready {
            frames: 441,
            rate: 22_050,
            channels: 1,
            bytes: 2 * 441,
        })
    );
    assert_eq!(
        bank.status(s),
        Some(SoundStatus::Ready {
            frames: 100,
            rate: 44_100,
            channels: 2,
            bytes: 2 * 100 * 2,
        })
    );
    let added = sink.added.lock().unwrap();
    assert_eq!(added.len(), 2);
    let (_, buffer) = added.iter().find(|(id, _)| *id == m).unwrap();
    // 16-bit quantization of the tone, within one step.
    let expect = 0.5 * (7.0f32 * 0.05).sin();
    assert!((buffer.samples.get(7).unwrap() - expect).abs() < 1.0 / 16_384.0);
    assert_eq!(
        bank.stats(),
        BankStats {
            ready: 2,
            // 441 mono frames and 100 stereo ones, four bytes a sample.
            decoded_bytes: (441 + 100 * 2) * 2,
            ..BankStats::default()
        }
    );
}

#[test]
fn what_cannot_be_loaded_is_a_silent_failure_that_says_why() {
    let (mut bank, sink) = bank_with(
        &[
            ("junk.wav", b"this is not a sound at all".to_vec()),
            ("five.wav", wide_wav(5, 10)),
            ("set.scs", b"RIFF".to_vec()),
        ],
        BankConfig::default(),
    );
    let ids = [
        bank.sound("missing.wav"),
        bank.sound("junk.wav"),
        bank.sound("five.wav"),
        bank.sound("set.scs"),
        bank.sound("../escape.wav"),
    ];
    assert!(bank.wait_idle(WAIT));
    let reasons: Vec<String> = ids
        .iter()
        .map(|id| match bank.status(*id) {
            Some(SoundStatus::Failed(why)) => why,
            other => panic!("{other:?}"),
        })
        .collect();
    assert!(reasons[0].contains("cannot read"), "{reasons:?}");
    assert!(reasons[1].contains("cannot decode"), "{reasons:?}");
    assert!(reasons[2].contains("5 channels"), "{reasons:?}");
    assert!(reasons[3].contains("T06-004"), "{reasons:?}");
    assert!(reasons[4].contains("not a game-data path"), "{reasons:?}");
    assert!(sink.added.lock().unwrap().is_empty());
    assert_eq!(bank.stats().failed, 5);
}

#[test]
fn a_long_sound_is_streamed_not_decoded() {
    let config = BankConfig {
        policy: DeliveryPolicy {
            stream_above_decoded_bytes: 1_000,
            ..DeliveryPolicy::default()
        },
    };
    let (mut bank, sink) = bank_with(
        &[
            ("short.wav", tone(22_050, 1, 500)),
            ("long.wav", tone(22_050, 1, 501)),
        ],
        config,
    );
    let short = bank.sound("short.wav");
    let long = bank.sound("long.wav");
    assert!(bank.wait_idle(WAIT));
    assert!(
        matches!(bank.status(short), Some(SoundStatus::Ready { .. })),
        "exactly at the limit is still decoded"
    );
    assert_eq!(
        bank.status(long),
        Some(SoundStatus::Streamed { frames: Some(501) })
    );
    assert_eq!(sink.added.lock().unwrap().len(), 1);
    assert_eq!((bank.stats().ready, bank.stats().streamed), (1, 1));
}

#[test]
fn clear_drops_the_sounds_and_never_reuses_an_id() {
    let (mut bank, sink) = bank_with(&[("a.wav", tone(22_050, 1, 100))], BankConfig::default());
    let a = bank.sound("a.wav");
    assert!(bank.wait_idle(WAIT));
    bank.clear();
    assert_eq!(*sink.removed.lock().unwrap(), vec![a]);
    assert_eq!(bank.status(a), None);
    let again = bank.sound("a.wav");
    assert_ne!(a, again, "an old id stays dead");
    assert!(bank.wait_idle(WAIT));
    assert!(matches!(
        bank.status(again),
        Some(SoundStatus::Ready { .. })
    ));
}

#[test]
fn a_job_finishing_after_clear_is_dropped() {
    struct Gate(Mutex<bool>, Condvar);
    struct SlowVfs(MemoryVfs, Arc<Gate>);
    impl Vfs for SlowVfs {
        fn stat(&self, p: &VfsPath) -> ss2_core::Result<ss2_vfs::Stat> {
            self.0.stat(p)
        }
        fn open(&self, p: &VfsPath) -> ss2_core::Result<Box<dyn ss2_vfs::ReadSeek>> {
            let mut open = self.1.0.lock().unwrap();
            while !*open {
                open = self.1.1.wait(open).unwrap();
            }
            self.0.open(p)
        }
        fn list(&self, p: &VfsPath) -> ss2_core::Result<Vec<ss2_vfs::DirEntry>> {
            self.0.list(p)
        }
    }
    let gate = Arc::new(Gate(Mutex::new(false), Condvar::new()));
    let vfs = SlowVfs(
        MemoryVfs::from_files([("a.wav", &tone(22_050, 1, 100)[..])]).unwrap(),
        gate.clone(),
    );
    let sink = Arc::new(Recorder::default());
    let mut bank = SoundBank::new(Arc::new(vfs), sink.clone(), BankConfig::default());
    let a = bank.sound("a.wav");
    assert_eq!(bank.status(a), Some(SoundStatus::Pending));
    bank.clear();
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    assert!(bank.wait_idle(WAIT));
    assert!(sink.added.lock().unwrap().is_empty(), "the level was gone");
    assert_eq!(bank.status(a), None);
}

/// Through the real engine on a headless device: the loaded sound plays, and a sound that failed or is gone does not.
#[test]
fn a_loaded_sound_plays_through_the_engine() {
    let device = NullDevice::manual(48_000);
    device.set_capture(true);
    let engine = Arc::new(AudioEngine::start_null(EngineConfig::default(), &device).unwrap());
    let vfs = MemoryVfs::from_files([("beep.wav", &tone(44_100, 1, 4_410)[..])]).unwrap();
    let mut bank = SoundBank::new(Arc::new(vfs), engine.clone(), BankConfig::default());
    let beep = bank.sound("beep.wav");
    let nothing = bank.sound("nothing.wav");
    assert!(bank.wait_idle(WAIT));
    assert!(engine.play(nothing, &PlayParams::ui()).is_err());
    let voice = engine.play(beep, &PlayParams::ui()).unwrap();
    let deadline = Instant::now() + WAIT;
    while engine.is_playing(voice) && Instant::now() < deadline {
        device.consume(2_048);
        std::thread::sleep(Duration::from_millis(1));
    }
    let out = device.captured();
    assert!(out.iter().any(|s| s.abs() > 0.1), "the beep was mixed");
    bank.clear();
    // Dropped from the engine too: a new play is refused (the engine learns of it at once).
    assert!(engine.play(beep, &PlayParams::ui()).is_err());
}

/// The real install (data-gated): sample the install's sounds through the bank and say what the policy did.
#[test]
fn the_install_s_sounds_load_through_the_bank() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let paths = [
        "content/serioussam2/sounds/weapons/autoshotgun/autoshotgun_fire05.wav",
        "content/serioussam2/sounds/weapons/autoshotgun/autoshotgun_reload02.wav",
    ];
    let (mut bank, sink) = {
        let sink = Arc::new(Recorder::default());
        (
            SoundBank::new(Arc::new(vfs), sink.clone(), BankConfig::default()),
            sink,
        )
    };
    let ids: Vec<SoundId> = paths.iter().map(|p| bank.sound(p)).collect();
    assert!(bank.wait_idle(WAIT));
    for id in ids {
        assert!(
            matches!(
                bank.status(id),
                Some(SoundStatus::Ready { channels: 1, .. })
            ),
            "{:?}",
            bank.status(id)
        );
    }
    assert_eq!(sink.added.lock().unwrap().len(), 2);
}

/// Every `.wav` of the install goes through the bank: all of them load or are streamed by the policy, none fails (data-gated).
#[test]
fn every_wav_of_the_install_loads_or_is_streamed() {
    use ss2_vfs::EntryKind;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut wavs = Vec::new();
    let mut stack = vec![VfsPath::root()];
    while let Some(d) = stack.pop() {
        for e in vfs.list(&d).unwrap() {
            let path = d.join(&e.name).unwrap();
            if e.kind == EntryKind::Dir {
                stack.push(path);
            } else if path.extension() == Some("wav") {
                wavs.push(path);
            }
        }
    }
    let sink = Arc::new(Recorder::default());
    let mut bank = SoundBank::new(Arc::new(vfs), sink.clone(), BankConfig::default());
    for path in &wavs {
        bank.sound(path.as_str());
    }
    assert!(bank.wait_idle(Duration::from_secs(300)));
    let stats = bank.stats();
    eprintln!("{} wav: {stats:?}", wavs.len());
    assert_eq!(wavs.len(), 1_868);
    assert_eq!(stats.failed, 0, "{stats:?}");
    assert_eq!(stats.pending, 0);
    assert_eq!(stats.ready + stats.streamed, wavs.len());
    assert_eq!(sink.added.lock().unwrap().len(), stats.ready);
}

#[test]
fn another_vfs_replaces_the_files_and_drops_the_old_sounds() {
    let (mut bank, sink) = bank_with(&[("a.wav", tone(22_050, 1, 100))], BankConfig::default());
    let old = bank.sound("a.wav");
    assert!(bank.wait_idle(WAIT));
    assert!(matches!(
        bank.status(old),
        Some(SoundStatus::Ready { frames: 100, .. })
    ));
    let other = MemoryVfs::from_files([("a.wav", &tone(22_050, 1, 300)[..])]).unwrap();
    bank.set_vfs(Arc::new(other));
    assert_eq!(bank.status(old), None);
    assert_eq!(*sink.removed.lock().unwrap(), vec![old]);
    let new = bank.sound("a.wav");
    assert!(bank.wait_idle(WAIT));
    assert!(
        matches!(
            bank.status(new),
            Some(SoundStatus::Ready { frames: 300, .. })
        ),
        "read from the new file system"
    );
}

/// A file system whose one file can be replaced.
struct Editable(Mutex<Vec<u8>>);

impl Vfs for Editable {
    fn stat(&self, _: &VfsPath) -> ss2_core::Result<ss2_vfs::Stat> {
        Ok(ss2_vfs::Stat {
            kind: ss2_vfs::EntryKind::File,
            size: self.0.lock().unwrap().len() as u64,
        })
    }

    fn open(&self, _: &VfsPath) -> ss2_core::Result<Box<dyn ss2_vfs::ReadSeek>> {
        Ok(Box::new(std::io::Cursor::new(
            self.0.lock().unwrap().clone(),
        )))
    }

    fn list(&self, _: &VfsPath) -> ss2_core::Result<Vec<ss2_vfs::DirEntry>> {
        Ok(Vec::new())
    }
}

#[test]
fn a_reload_keeps_the_id_and_a_bad_file_keeps_the_old_sound() {
    let file = Arc::new(Editable(Mutex::new(tone(22_050, 1, 100))));
    let sink = Arc::new(Recorder::default());
    let mut bank = SoundBank::new(file.clone(), sink.clone(), BankConfig::default());
    let path = VfsPath::new("a.wav").unwrap();
    assert!(!bank.reload(&path), "nothing has asked for it yet");
    let a = bank.sound("a.wav");
    assert!(bank.wait_idle(WAIT));
    let frames = |bank: &SoundBank| match bank.status(a) {
        Some(SoundStatus::Ready { frames, .. }) => frames,
        other => panic!("{other:?}"),
    };
    assert_eq!(frames(&bank), 100);

    *file.0.lock().unwrap() = tone(22_050, 1, 250);
    assert!(bank.reload(&path));
    assert!(bank.wait_idle(WAIT));
    assert_eq!(frames(&bank), 250);
    assert_eq!(bank.sound("a.wav"), a);

    *file.0.lock().unwrap() = b"half a fi".to_vec();
    assert!(bank.reload(&path));
    assert!(bank.wait_idle(WAIT));
    assert_eq!(frames(&bank), 250);

    let added = sink.added.lock().unwrap();
    assert_eq!(added.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [a, a]);
    assert!(sink.removed.lock().unwrap().is_empty());
}

/// A file system whose reading of one file panics (a damaged archive entry that a decoder or the reader cannot take).
struct Panicky(MemoryVfs);

impl Vfs for Panicky {
    fn stat(&self, path: &VfsPath) -> ss2_core::Result<ss2_vfs::Stat> {
        self.0.stat(path)
    }
    fn open(&self, path: &VfsPath) -> ss2_core::Result<Box<dyn ss2_vfs::ReadSeek>> {
        self.0.open(path)
    }
    fn list(&self, dir: &VfsPath) -> ss2_core::Result<Vec<ss2_vfs::DirEntry>> {
        self.0.list(dir)
    }
    fn read(&self, path: &VfsPath) -> ss2_core::Result<Vec<u8>> {
        assert!(!path.as_str().contains("damaged"), "the reader fell over");
        self.0.read(path)
    }
}

/// T07-096: one sound whose loading panics is one failed sound; the loader goes on with the next ones.
#[test]
fn a_sound_whose_loading_panics_fails_alone_and_the_loader_goes_on() {
    let files = [
        ("sounds/damaged.wav", tone(22_050, 1, 100)),
        ("sounds/fine.wav", tone(22_050, 1, 100)),
    ];
    let vfs = MemoryVfs::from_files(files.iter().map(|(p, d)| (*p, d.as_slice()))).unwrap();
    let sink = Arc::new(Recorder::default());
    let mut bank = SoundBank::new(Arc::new(Panicky(vfs)), sink.clone(), BankConfig::default());
    let damaged = bank.sound("sounds/damaged.wav");
    let fine = bank.sound("sounds/fine.wav");
    assert!(bank.wait_idle(WAIT), "the loader must still answer");
    match bank.status(damaged) {
        Some(SoundStatus::Failed(why)) => assert!(why.contains("panicked"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(bank.status(fine), Some(SoundStatus::Ready { .. })));
    // A sound asked for after the panic is loaded too.
    let later = bank.sound("sounds/fine.wav");
    assert_eq!(later, fine);
    assert_eq!(sink.added.lock().unwrap().len(), 1);
}

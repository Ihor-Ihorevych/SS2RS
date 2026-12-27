//! The app's sound output (T06-001): open the audio engine at start-up, and the `--play-sound` debug mode that sends one sound from
//! the install through decode, mixer, resampler and the device.
//!
//! What plays *which* sound in the game is `crate::game_sound`'s (T06-024): the app wraps the engine started here in
//! [`ss2_audio::GameAudio`] (`docs/AUDIO_DEVICE.md`) with the install's files to load sounds from.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use std::sync::Arc;

use ss2_audio::bank::BankConfig;
use ss2_audio::{
    AudioEngine, DeviceState, EngineConfig, GameAudio, NullDevice, SampleBuffer, decode::decode,
    wav,
};
use ss2_audio_api::{PlayParams, SoundId};
use ss2_vfs::{MemoryVfs, Vfs, VfsPath};

/// The environment variable that picks the output: `off` or `null` for the headless device (no sound, for a machine where opening
/// the sound card misbehaves); anything else, or nothing, is the default device.
pub(crate) const AUDIO_ENV: &str = "SS2_AUDIO";

/// The rate of the headless device when it stands in for hardware.
const NULL_RATE: u32 = 48_000;

/// Start the engine for an interactive run: the output device named `device` (`None`: the default), or the null device when `SS2_AUDIO` says `off` or `null`.
/// Never fails the app: a machine without sound runs silent (the engine keeps looking for a device), and a configuration error is a
/// warning.
pub(crate) fn start_interactive(
    vfs: Option<Arc<dyn Vfs>>,
    device: Option<String>,
) -> Option<GameAudio> {
    let off = std::env::var(AUDIO_ENV)
        .is_ok_and(|v| v.eq_ignore_ascii_case("off") || v.eq_ignore_ascii_case("null"));
    let result = if off {
        tracing::info!("{AUDIO_ENV}: the headless audio device is used, there will be no sound");
        AudioEngine::start_null(EngineConfig::default(), &NullDevice::realtime(NULL_RATE))
    } else {
        AudioEngine::start_default_on(EngineConfig::default(), device)
    };
    report(result).map(|engine| game_audio(engine, vfs))
}

/// The engine on the headless device (the automated smoke run).
pub(crate) fn start_headless(vfs: Option<Arc<dyn Vfs>>) -> Option<GameAudio> {
    report(AudioEngine::start_null(
        EngineConfig::default(),
        &NullDevice::realtime(NULL_RATE),
    ))
    .map(|engine| game_audio(engine, vfs))
}

/// The game's `Audio` over `engine`, loading sounds from `vfs` (none: from an empty file system until the game data folder is chosen).
pub(crate) fn game_audio(engine: AudioEngine, vfs: Option<Arc<dyn Vfs>>) -> GameAudio {
    let vfs = vfs.unwrap_or_else(|| Arc::new(MemoryVfs::new()));
    GameAudio::new(engine, vfs, BankConfig::default())
}

fn report(result: ss2_core::Result<AudioEngine>) -> Option<AudioEngine> {
    // The engine opens its device on its own thread and logs what it found; the window must not wait for that.
    result
        .inspect_err(|e| tracing::warn!("audio disabled: {e}"))
        .ok()
}

/// What `--play-sound` was asked.
#[derive(Debug, PartialEq)]
pub(crate) struct PlaySound {
    /// The sound's path in the install, e.g. `Sounds/Weapons/Shotgun/Fire.wav`.
    pub path: String,
    /// The install folder (`--data`), else `SS2_DATA_DIR`, else the search.
    pub data: Option<PathBuf>,
    /// Play on the headless device and write what came out (the device-rate stereo mix) to this WAV instead of to the speakers.
    pub capture: Option<PathBuf>,
    /// Volume, 0 to 1.
    pub volume: f32,
}

/// Play one sound from the install through the whole path and report what happened.
///
/// # Errors
/// When the install, the file or the sound cannot be read, or the engine cannot start.
pub(crate) fn play_sound(request: &PlaySound) -> Result<String, String> {
    let dir = crate::level_session::data_dir(request.data.as_deref())?;
    let vfs = ss2_vfs::mount_install(&dir)
        .map_err(|e| format!("cannot mount the game data in {}: {e}", dir.display()))?;
    let path = VfsPath::new(&request.path).map_err(|e| format!("{}: {e}", request.path))?;
    let bytes = vfs
        .read(&path)
        .map_err(|e| format!("cannot read {}: {e}", request.path))?;
    let pcm = decode(&bytes).map_err(|e| format!("cannot decode {}: {e}", request.path))?;
    let channels = u8::try_from(pcm.channels)
        .ok()
        .filter(|c| (1..=2).contains(c))
        .ok_or_else(|| {
            format!(
                "{} has {} channels: only mono and stereo play",
                request.path, pcm.channels
            )
        })?;
    let seconds = pcm.seconds();
    let buffer = SampleBuffer::new(pcm.rate, channels, pcm.samples).map_err(|e| e.to_string())?;
    let sound = SoundId::from_raw(1).ok_or("no sound id")?;
    let params = PlayParams::ui().with_volume(request.volume);

    let mut report = format!(
        "{}: {} ch, {} Hz, {seconds:.2} s\n",
        request.path, channels, buffer.rate
    );
    match &request.capture {
        Some(out) => {
            let device = NullDevice::manual(NULL_RATE);
            device.set_capture(true);
            let engine = AudioEngine::start_null(EngineConfig::default(), &device)
                .map_err(|e| e.to_string())?;
            engine.add_sound(sound, buffer);
            let voice = engine.play(sound, &params).map_err(|e| e.to_string())?;
            // The manual device takes frames as fast as the engine makes them; stop when the voice is over and its tail is out.
            let deadline = Instant::now() + Duration::from_secs_f64(seconds * 2.0 + 10.0);
            while engine.is_playing(voice) {
                device.consume(2048);
                if Instant::now() > deadline {
                    return Err("the sound did not end".into());
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let target = device.captured_frames() + 4096;
            while device.captured_frames() < target {
                device.consume(2048);
                std::thread::sleep(Duration::from_millis(1));
            }
            engine.shutdown();
            let samples = device.captured();
            let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            let bytes = wav::encode_pcm16(NULL_RATE, 2, &samples).map_err(|e| e.to_string())?;
            std::fs::write(out, bytes)
                .map_err(|e| format!("cannot write {}: {e}", out.display()))?;
            report += &format!(
                "captured {} frames at {NULL_RATE} Hz (peak {peak:.3}) to {}\n",
                samples.len() / 2,
                out.display()
            );
        }
        None => {
            let engine =
                AudioEngine::start_default(EngineConfig::default()).map_err(|e| e.to_string())?;
            engine.wait_ready(Duration::from_secs(10));
            let DeviceState::Open {
                name,
                sample_rate,
                channels,
            } = engine.status().device
            else {
                return Err(format!(
                    "no audio output device: {:?}",
                    engine.status().device
                ));
            };
            report += &format!("playing on {name} ({sample_rate} Hz, {channels} channels)\n");
            engine.add_sound(sound, buffer);
            let voice = engine.play(sound, &params).map_err(|e| e.to_string())?;
            let deadline = Instant::now() + Duration::from_secs_f64(seconds * 2.0 + 10.0);
            while engine.is_playing(voice) {
                if Instant::now() > deadline {
                    return Err("the sound did not end".into());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            // The mixer is done with the voice a little before the device has played its end.
            std::thread::sleep(Duration::from_millis(300));
            let status = engine.status();
            report += &format!(
                "mixed {} frames, {} underruns, {} times late, mix-ahead {} ms\n",
                status.rendered_frames, status.underruns, status.late, status.latency_ms
            );
            engine.shutdown();
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_headless_engine_starts_and_shuts_down() {
        let audio = start_headless(None).expect("the headless engine starts");
        let engine = audio.engine();
        assert!(engine.wait_ready(Duration::from_secs(5)));
        assert!(matches!(
            engine.status().device,
            DeviceState::Open {
                sample_rate: NULL_RATE,
                ..
            }
        ));
    }

    /// A real sound of the install goes through the whole path to a captured WAV (data-gated).
    #[test]
    fn a_game_sound_plays_through_to_a_capture() {
        let dir = ss2_testkit::require_game_data!();
        let out = tempfile::tempdir().unwrap().keep().join("shot.wav");
        let report = play_sound(&PlaySound {
            path: "content/serioussam2/sounds/weapons/autoshotgun/autoshotgun_fire05.wav".into(),
            data: Some(dir),
            capture: Some(out.clone()),
            volume: 1.0,
        })
        .unwrap();
        assert!(report.contains("1 ch, 44100 Hz"), "{report}");
        let wav = wav::decode(&std::fs::read(&out).unwrap()).unwrap();
        // The shot is 1.19 s at 44.1 kHz: 1.19 s of 48 kHz frames come out, plus the mix-ahead's silence and the tail.
        assert!(
            wav.samples.len() / 2 > 57_000,
            "{} frames",
            wav.samples.len() / 2
        );
        let peak = wav.samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!((0.5..0.8).contains(&peak), "peak {peak}");
        let _ = std::fs::remove_dir_all(out.parent().unwrap());
    }

    #[test]
    fn a_missing_sound_and_a_missing_install_are_errors_that_say_what() {
        let e = play_sound(&PlaySound {
            path: "nope.wav".into(),
            data: Some(PathBuf::from("Z:/no/such/folder")),
            capture: None,
            volume: 1.0,
        })
        .unwrap_err();
        assert!(e.contains("cannot mount"), "{e}");
    }
}

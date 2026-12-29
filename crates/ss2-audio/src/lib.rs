//! ss2-audio — audio mixer, 3D sound and music (track T06)
//!
//! Today this crate holds the **mixer core** (`mixer`: voices, buses, ducking, voice management, an offline renderer), WAV writing for it
//! (`wav`), a tolerance for golden-audio tests (`compare`) and the **decoders** (`decode`: WAV and Ogg Vorbis, T06-002, `docs/AUDIO_DECODERS.md`). See
//! `docs/MIXER.md`. The **output device and the mixer thread** (`device`, `engine`, `resample`, `ring`: T06-001, `docs/AUDIO_DEVICE.md`)
//! drive the mixer from a `cpal` stream, or from a headless null device, on stereo, 5.1 or 7.1 [`Speakers`]. The **sound bank** (`bank`: sounds by path, T06-002b) loads and decodes
//! them through the VFS, and **`GameAudio`** (`game_audio`: `impl Audio` over the engine and the bank, T06-017b) is what the app hands the game. **Music** (T06-005,
//! `docs/MUSIC.md`) is `stream` (Ogg Vorbis read from the archive a packet at a time on one worker thread, looped, seekable) and `music` (the player that keeps one
//! stream voice per slot of the game's music state machine in step with it). The rest of the track is not built.

mod adapt;
pub mod bank;
pub mod compare;
pub mod decode;
pub mod device;
mod device_list;
pub mod engine;
pub mod game_audio;
mod held;
mod mix_block;
pub mod mixer;
pub mod music;
mod priority;
pub mod resample;
pub mod reverb;
pub mod ring;
mod speakers;
pub mod stream;
mod vorbis_headers;
pub mod wav;

#[cfg(test)]
mod decode_tests;

pub use compare::{AudioDiff, AudioTolerance, compare};
pub use device::{
    CpalBackend, DeviceCounters, DeviceError, DeviceHealth, DeviceRequest, NullBackend, NullDevice,
    OpenedDevice, OutputBackend,
};
pub use engine::{
    AudioEngine, DeviceState, EngineConfig, EngineStatus, ORIGINAL_MAX_SOUNDS, ORIGINAL_MIX_RATE,
};
pub use game_audio::{
    DEFAULT_EFFECTS_VOLUME, DEFAULT_MASTER_VOLUME, DEFAULT_MUSIC_VOLUME, GameAudio, Sounding,
};
pub use mixer::{
    Ducking, Mixer, MixerConfig, MixerStats, SampleBuffer, Samples, VoiceState, render_offline,
};
pub use music::{MusicPlayer, MusicSlot, MusicStats};
pub use resample::Resampler;
pub use reverb::{ENVIRONMENT_NAMES, Reverb, ReverbParams, reverb_for_environment};
pub use speakers::Speakers;
pub use stream::{OggDecoder, StreamConfig, StreamHandle, StreamHub, StreamReader, StreamStatus};

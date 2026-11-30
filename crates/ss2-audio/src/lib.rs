//! ss2-audio — audio mixer, 3D sound and music (track T06)
//!
//! Today this crate holds the **mixer core** (`mixer`: voices, buses, ducking, voice management, an offline renderer), WAV writing for it
//! (`wav`), a tolerance for golden-audio tests (`compare`) and the **decoders** (`decode`: WAV and Ogg Vorbis, T06-002, `docs/AUDIO_DECODERS.md`). See
//! `docs/MIXER.md`. The **output device and the mixer thread** (`device`, `engine`, `resample`, `ring`: T06-001, `docs/AUDIO_DEVICE.md`)
//! drive the mixer from a `cpal` stream, or from a headless null device. The **sound bank** (`bank`: sounds by path, T06-002b) loads and decodes
//! them through the VFS, and **`GameAudio`** (`game_audio`: `impl Audio` over the engine and the bank, T06-017b) is what the app hands the game. The rest of the track is not built.

pub mod bank;
pub mod compare;
pub mod decode;
pub mod device;
pub mod engine;
pub mod game_audio;
pub mod mixer;
pub mod resample;
pub mod ring;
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
    DEFAULT_EFFECTS_VOLUME, DEFAULT_MASTER_VOLUME, DEFAULT_MUSIC_VOLUME, GameAudio,
};
pub use mixer::{
    Ducking, Mixer, MixerConfig, MixerStats, SampleBuffer, VoiceState, render_offline,
};
pub use resample::Resampler;

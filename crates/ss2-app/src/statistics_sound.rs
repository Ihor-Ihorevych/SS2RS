//! The statistics screen's sounds (T10-044), on the interface bus like every menu sound: the counting
//! loop, its end and the zero bonus's. A child of `game_sound`, whose audio they use.

use std::time::Duration;

use ss2_audio_api::{Audio, PlayParams, VoiceId};
use ss2_ui::statistics_screen::StatisticsSound;

use super::AppAudio;

/// The sound of each of the screen's sounds (`Sounds/Menu`).
pub(crate) fn path(sound: StatisticsSound) -> &'static str {
    match sound {
        StatisticsSound::Count => "content/serioussam2/sounds/menu/score_count.wav",
        StatisticsSound::CountEnd => "content/serioussam2/sounds/menu/score_count_end.wav",
        StatisticsSound::Zero => "content/serioussam2/sounds/menu/score_zero.wav",
    }
}

impl AppAudio {
    /// Ask for the screen's sounds, so that the first count is heard.
    pub(crate) fn load_statistics_sounds(&mut self) {
        let Some(audio) = &mut self.audio else {
            return;
        };
        for sound in StatisticsSound::ALL {
            audio.resources().sound(path(sound));
        }
    }

    /// Play `sound`, once or (`looped`) until [`Self::stop_statistics_sound`]; the voice of a loop.
    pub(crate) fn statistics_sound(
        &mut self,
        sound: StatisticsSound,
        looped: bool,
    ) -> Option<VoiceId> {
        let audio = self.audio.as_mut()?;
        let id = audio.resources().sound(path(sound));
        let params = PlayParams {
            looped,
            ..PlayParams::ui()
        };
        match audio.play(id, &params) {
            Ok(voice) => looped.then_some(voice),
            Err(why) => {
                tracing::warn!("statistics sound not played: {why}");
                None
            }
        }
    }

    /// Stop the loop `voice` of [`Self::statistics_sound`].
    pub(crate) fn stop_statistics_sound(&mut self, voice: VoiceId) {
        if let Some(audio) = &mut self.audio {
            audio.stop(voice, Duration::ZERO);
        }
    }
}

//! The names of the settings rows in the game's own text tables (roadmap T10-142).
//!
//! The original's option screens write every caption as a key of its translation tables, `<Screen>.<gadget>.Name` (for example `VideoOptions.opslQuality.Name`,
//! `GameOptions.opslSamVoice.Name`; read from the menu layouts of the install). The retail install has no table (`docs/re/localization.md`), so there every
//! caption reads as its English text; a language pack or a mod that brings tables is picked up. This module says which key each row of our screen has,
//! where the original has the matching box, and translates the captions of a built screen through a lookup the host gives it.
//!
//! The words a choice row offers (`Windowed`, `Low`, ...) and the buttons' captions are not translated yet.

use ss2_ui::options_hub::OptionsHub;
use ss2_ui::settings_model::SettingsScreen;

/// The key of the caption of row `id`, or `None` for a row the original's screens have no box for.
pub fn row_key(id: &str) -> Option<&'static str> {
    Some(match id {
        "window_mode" => "VideoOptions.opslDisplayMode.Name",
        "resolution" => "VideoOptions.opslResolution.Name",
        "msaa" => "VideoOptions.opslAntiAliasing.Name",
        "texture_detail" => "VideoOptions.opslTextureSize.Name",
        "quality_preset" => "VideoOptions.opslQuality.Name",
        "max_fps" => "VideoOptions.opslMaxFPS.Name",
        "gamma" => "VideoOptions.sldGamma.Name",
        "vsync" => "AdvancedVideoOptions.opslWaitVSyncs.Name",
        "shadows" => "AdvancedVideoOptions.opslDynamicShadows.Name",
        "anisotropy" => "AdvancedVideoOptions.opslAnisotropy.Name",
        "lod_bias" => "AdvancedVideoOptions.opslLODBias.Name",
        "particle_density" => "AdvancedVideoOptions.opslParticleAmount.Name",
        "bloom" => "AdvancedVideoOptions.opslBloom.Name",
        "brightness" => "AdvancedVideoOptions.sldBrightness.Name",
        "contrast" => "AdvancedVideoOptions.sldContrast.Name",
        "master_volume" => "AudioOptions.sldMasterVolume.Name",
        "music_volume" => "AudioOptions.sldMusicVolume.Name",
        "sfx_volume" => "AudioOptions.sldEffectsVolume.Name",
        "movie_volume" => "AudioOptions.sldMovieVolume.Name",
        "menu_music" => "AudioOptions.opslMenuMusic.Name",
        "voice_level" => "AudioOptions.opslVoice.Name",
        "sound_count" => "AudioOptions.opslMaxSounds.Name",
        "crumbs" => "AdvancedVideoOptions.opslCrumbs.Name",
        "netricsa_voice" => "GameOptions.opslNetricsaVoice.Name",
        "netricsa_subtitles" => "GameOptions.opslNetricsaSubtitles.Name",
        "sam_voice" => "GameOptions.opslSamVoice.Name",
        "sam_subtitles" => "GameOptions.opslSamSubtitles.Name",
        "npc_voice" => "GameOptions.opslNpcVoice.Name",
        "npc_subtitles" => "GameOptions.opslNpcSubtitles.Name",
        "combo_weapons" => "GameOptions.opslUseComboWeapons.Name",
        "sprinting" => "GameOptions.opslEnableSprinting.Name",
        // Ours: the original has no language row.
        "language" => "SS2RSOptions.opslLanguage.Name",
        "connection_type" => "NetworkOptions.opslConnectionType.Name",
        "max_bps_down" => "NetworkOptions.islMaxBPSDown.Name",
        "max_bps_up" => "NetworkOptions.islMaxBPSUp.Name",
        _ => return None,
    })
}

/// The key of the caption of the page titled `title` (the titles [`super::options_hub`] gives), or `None` for a page the original has no screen for.
pub fn page_key(title: &str) -> Option<&'static str> {
    Some(match title {
        "VIDEO OPTIONS" => "VideoOptions.lblCaption.Name",
        "ADVANCED VIDEO OPTIONS" => "AdvancedVideoOptions.lblCaption.Name",
        "AUDIO OPTIONS" => "AudioOptions.lblCaption.Name",
        "GAME OPTIONS" => "GameOptions.lblCaption.Name",
        "NETWORK OPTIONS" => "NetworkOptions.lblCaption.Name",
        _ => return None,
    })
}

/// Put the captions of `screen`'s rows and of `hub`'s pages through `translate`, which is given a tagged text (`"<key>=<English caption>"`) and returns the
/// text to show (`ss2_ui::l10n::StringTable::translate` is such a lookup). A row or page without a key keeps its caption.
pub fn localize(
    screen: &mut SettingsScreen,
    hub: Option<&mut OptionsHub>,
    translate: &dyn Fn(&str) -> String,
) {
    let ids: Vec<(String, String)> = (0..screen.tab_names().len())
        .flat_map(|tab| screen.rows_in(tab).iter())
        .filter_map(|r| row_key(&r.id).map(|k| (r.id.clone(), format!("{k}={}", r.label))))
        .collect();
    for (id, tagged) in ids {
        let text = translate(&tagged);
        screen.set_label(&id, &text);
    }
    if let Some(hub) = hub {
        for page in &mut hub.pages {
            if let Some(key) = page_key(&page.title) {
                page.title = translate(&format!("{key}={}", page.title));
            }
        }
    }
}

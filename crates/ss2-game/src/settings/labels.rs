//! The names of the settings rows in the game's own text tables (roadmap T10-142).
//!
//! The original's option screens write every caption as a key of its translation tables, `<Screen>.<gadget>.Name` (for example `VideoOptions.opslQuality.Name`,
//! `GameOptions.opslSamVoice.Name`; read from the menu layouts of the install). The retail install has no table (`docs/re/localization.md`), so there every
//! caption reads as its English text; a language pack or a mod that brings tables is picked up. This module says which key each row of our screen has,
//! where the original has the matching box (a row without one takes `SS2RSOptions.Row.<id>`, T10-053), and translates the captions of a built screen through a lookup the host gives it.
//!
//! The words the rows offer and the buttons under them go the same way (T10-143): a word of one of the original's boxes has that box's key
//! (`<Screen>.<gadget>.Option<NN>`), any other word of ours a key `SS2RSOptions.Word.<Word>`, which `ss2_ui::l10n::own_table` carries in German and Russian.
//! The stored values stay English.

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
        "auto_weapon_change" => "AdvancedOptions.opslAutoWeaponChange.Name",
        "view_bobbing" => "AdvancedOptions.opslViewBobbing.Name",
        "auto_jump" => "AdvancedOptions.opslUseAutoJump.Name",
        "flip_fire_buttons" => "AdvancedOptions.opslFlipFireButtons.Name",
        "puppet_radar" => "GameOptions.opslShowPuppetRadar.Name",
        "puppet_radar_offset" => "AdvancedOptions.isRadarOffsetY.Name",
        // Ours: the original has no language row.
        "language" => "SS2RSOptions.opslLanguage.Name",
        "connection_type" => "NetworkOptions.opslConnectionType.Name",
        "max_bps_down" => "NetworkOptions.islMaxBPSDown.Name",
        "max_bps_up" => "NetworkOptions.islMaxBPSUp.Name",
        _ => return None,
    })
}

/// The key of the caption of a row that the original's screens have no box for: ours, `SS2RSOptions.Row.<id>`, which `ss2_ui::l10n::own_table` carries in
/// German and Russian (T10-053, T10-194).
pub fn own_row_key(id: &str) -> String {
    // The pad's row of an action says what the key's row says.
    match id.strip_prefix(ss2_ui::options_panel::PAD_ROW_PREFIX) {
        Some(action) => format!("SS2RSOptions.Row.key_{action}"),
        None => format!("SS2RSOptions.Row.{id}"),
    }
}

/// The key of the caption of row `id`: the original's, else ours.
pub fn caption_key(id: &str) -> String {
    row_key(id).map_or_else(|| own_row_key(id), str::to_owned)
}

/// The key of word `word` of row `id`: the option of the original's box that says the same, or one of our own. `None` for a word that is a number
/// or a name (a resolution, a language), which is not translated.
pub fn word_key(id: &str, word: &str, shown: &str) -> Option<String> {
    let yes_no = || ["on", "off"].iter().position(|w| *w == word);
    let at = |words: &[&str]| words.iter().position(|w| *w == word);
    let original = match id {
        "netricsa_voice" | "netricsa_subtitles" | "sam_voice" | "sam_subtitles" | "npc_voice"
        | "npc_subtitles" | "combo_weapons" | "sprinting" | "view_bobbing" | "auto_jump"
        | "flip_fire_buttons" | "menu_music" | "vsync" => row_key(id).zip(yes_no()),
        "auto_weapon_change" => row_key(id).zip(
            crate::weapon_switch::AutoChangeWeapon::WORDS
                .iter()
                .position(|w| w.0 == word),
        ),
        "window_mode" => row_key(id).zip(at(&["exclusive", "windowed", "borderless"])),
        "max_fps" => row_key(id).zip(at(&["no limit"])),
        "msaa" => row_key(id).zip(at(&["off"])),
        // The original's five levels and Custom. Ours are four, so its Minimum has no word here.
        "quality_preset" => row_key(id).zip(match word {
            "low" => Some(1),
            "medium" => Some(2),
            "high" => Some(3),
            "ultra" => Some(4),
            "custom" => Some(5),
            _ => None,
        }),
        "voice_level" => row_key(id).zip(at(&["low", "high"])),
        "crumbs" => row_key(id).zip(at(&["none", "low", "optimal", "high", "maximum"])),
        "puppet_radar" => row_key(id).zip(
            crate::radar::RadarPlace::WORDS
                .iter()
                .position(|w| w.0 == word),
        ),
        "connection_type" => row_key(id).zip(at(&["56k modem", "ISDN", "Cable/ADSL", "Custom"])),
        _ => None,
    };
    if let Some((name_key, n)) = original {
        let gadget = name_key.strip_suffix(".Name")?;
        return Some(format!("{gadget}.Option{n:02}"));
    }
    let a_word = id != "language"
        && !shown.is_empty()
        && shown.chars().all(|c| c.is_ascii_alphabetic() || c == ' ');
    // Words that take another form beside the caption of these rows in Russian (T10-209).
    let own_form = matches!(id, "shadows" | "subtitle_size") && word != "off";
    let of = if own_form {
        format!("SS2RSOptions.Row.{id}")
    } else {
        "SS2RSOptions.Word".to_owned()
    };
    a_word.then(|| format!("{of}.{}", shown.replace(' ', "")))
}

/// The word of the language row that asks for the language of the install or the system, and the key of our line for it.
/// The key of the output device row's first word.
const SYSTEM_DEFAULT_KEY: &str = "SS2RSOptions.Word.SystemDefault";

const LANGUAGE_AUTO: (&str, &str) = ("auto", "SS2RSOptions.Word.Auto");

/// A language by its own name (T10-195): what the language row shows for the folder `folder` (`deu`, `rus`, `enu`; the word `english` too). `None` for
/// a folder this build knows no name for, which keeps its folder name. The stored value stays the folder name, so an options file
/// written before still reads.
pub fn language_name(folder: &str) -> Option<&'static str> {
    match folder.to_ascii_lowercase().as_str() {
        "english" | "enu" | "eng" | "en" => Some("English"),
        "deu" | "ger" | "de" => Some("Deutsch"),
        "rus" | "ru" => Some("Русский"),
        // The folders of the other editions are not known here: Windows' and the usual abbreviations (T10-200).
        "fra" | "fre" | "fr" => Some("Français"),
        "esp" | "esn" | "spa" | "es" => Some("Español"),
        "ita" | "it" => Some("Italiano"),
        "plk" | "pol" | "pl" => Some("Polski"),
        "csy" | "cze" | "ces" | "cs" => Some("Čeština"),
        _ => None,
    }
}

/// The key of the caption of the page titled `title` (the titles [`super::options_hub`] gives): the original's, or ours for the pages it has no screen for;
/// `None` for a title this module does not know.
pub fn page_key(title: &str) -> Option<&'static str> {
    Some(match title {
        "VIDEO OPTIONS" => "VideoOptions.lblCaption.Name",
        "ADVANCED VIDEO OPTIONS" => "AdvancedVideoOptions.lblCaption.Name",
        "AUDIO OPTIONS" => "AudioOptions.lblCaption.Name",
        "GAME OPTIONS" => "GameOptions.lblCaption.Name",
        "NETWORK OPTIONS" => "NetworkOptions.lblCaption.Name",
        // Ours: the original has no such screens.
        "CONTROLS" => "SS2RSOptions.Page.Controls",
        "ACCESSIBILITY" => "SS2RSOptions.Page.Accessibility",
        "CONTROLLER" => "SS2RSOptions.Page.Controller",
        _ => return None,
    })
}

/// Put the captions of `screen`'s rows and of `hub`'s pages through `translate`, which is given a tagged text (`"<key>=<English caption>"`) and returns the
/// text to show (`ss2_ui::l10n::StringTable::translate` is such a lookup). A row or page the original has no box for takes a key of ours (`SS2RSOptions.Row.<id>`, `SS2RSOptions.Page.<Name>`), so it reads in German or Russian; with no line in any table it keeps its English caption.
pub fn localize(
    screen: &mut SettingsScreen,
    hub: Option<&mut OptionsHub>,
    translate: &dyn Fn(&str) -> String,
) {
    let ids: Vec<(String, String)> = (0..screen.tab_names().len())
        .flat_map(|tab| screen.rows_in(tab).iter())
        .map(|r| (r.id.clone(), format!("{}={}", caption_key(&r.id), r.label)))
        .collect();
    for (id, tagged) in ids {
        let text = translate(&tagged);
        screen.set_label(&id, &text);
    }
    let rows: Vec<String> = (0..screen.tab_names().len())
        .flat_map(|tab| screen.rows_in(tab).iter().map(|r| r.id.clone()))
        .collect();
    for id in rows {
        let labels: Vec<(String, String)> = screen
            .words_of(&id)
            .into_iter()
            .filter_map(|(word, shown)| {
                // The language row names each language in its own words; only "Auto" is ours to say.
                if id == super::LANGUAGE_ROW {
                    let text = match language_name(&word) {
                        Some(name) => name.to_owned(),
                        None if word == LANGUAGE_AUTO.0 => {
                            translate(&format!("{}={shown}", LANGUAGE_AUTO.1))
                        }
                        None => return None,
                    };
                    return (text != shown).then_some((word, text));
                }
                let key = word_key(&id, &word, &shown)?;
                let text = translate(&format!("{key}={shown}"));
                (text != shown).then_some((word, text))
            })
            .collect();
        screen.set_value_labels(&id, labels);
    }
    // The output device row shows the system's names for its devices as they are; only its first word is ours to say.
    let said = translate(&format!(
        "{SYSTEM_DEFAULT_KEY}={}",
        super::SYSTEM_DEFAULT_DEVICE
    ));
    if said != super::SYSTEM_DEFAULT_DEVICE {
        screen.set_value_labels(
            super::OUTPUT_DEVICE_ROW,
            vec![(super::SYSTEM_DEFAULT_DEVICE.to_owned(), said)],
        );
    }
    if let Some(hub) = hub {
        let buttons = &mut hub.buttons;
        for (key, caption) in [
            ("VideoOptions.btnAutoDetect.Name", &mut buttons.auto_detect),
            (
                "VideoOptions.btnDefaultSettings.Name",
                &mut buttons.defaults,
            ),
            ("VideoOptions.btnApply.Name", &mut buttons.apply),
            ("SS2RSOptions.Word.Back", &mut buttons.back),
        ] {
            *caption = translate(&format!("{key}={caption}"));
        }
        for page in &mut hub.pages {
            if let Some(key) = page_key(&page.title) {
                page.title = translate(&format!("{key}={}", page.title));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::word_key;

    #[test]
    fn the_quality_words_take_the_original_s_keys_and_the_top_one_is_its_maximum() {
        let key = |word, shown| word_key("quality_preset", word, shown);
        let option = |n| Some(format!("VideoOptions.opslQuality.Option{n:02}"));
        assert_eq!(key("low", "Low"), option(1));
        assert_eq!(key("ultra", "Ultra"), option(4));
        assert_eq!(key("custom", "Custom"), option(5));
    }
}

//! T10-195: the census of what the game says. Every text the code looks up under a key (`"ETRSKey=English"`, `"SS2RSKey=English"`) has a line in German and in
//! Russian, with the same holes: a lookup added without its translation fails here. The census reads the sources of the three crates that look texts up
//! (`ss2-ui`, `ss2-app`, `ss2-game`), without their tests, so that no list has to be kept by hand.

use std::path::Path;

use crate::l10n::{StringTable, own_table};

/// The keys of the names of things that stay as the original writes them (weapons: their names are not translated).
const STAY: [&str; 16] = [
    "CircularSawItem.Name",
    "ZapGunItem.Name",
    "AutoShotgunItem.Name",
    "DoubleShotgunItem.Name",
    "UziItem.Name",
    "MiniGunItem.Name",
    "RocketLauncherItem.Name",
    "GrenadeLauncherItem.Name",
    "PlasmaRifleItem.Name",
    "KlodovikItem.Name",
    "CannonItem.Name",
    "SeriousBombItem.Name",
    "ColtItem.Name",
    "SniperItem.Name",
    "ComboWeaponsItem.Name",
    "BeamGunItem.Name",
];

/// The lines that read the same in German as in English (names, and words the two languages share), by key.
const SAME_GERMAN: [&str; 23] = [
    "SS2RSMovies.Trailer",
    "SS2RSMovies.Trailer2",
    "SS2RSMovies.EpisodeCaps",
    "SS2RSMovies.IntroCaps",
    "SS2RSMovies.OutroCaps",
    "PlayerProfile.Difficulty.Tourist",
    "PlayerProfile.Difficulty.Normal",
    "PlayerProfile.Difficulty.Serious",
    "SelectDifficulty.btnTourist.Name",
    "SelectDifficulty.btnNormal.Name",
    "SelectDifficulty.btnSerious.Name",
    "CooperativeSettings.opslDifficulty.Option00",
    "CooperativeSettings.opslDifficulty.Option02",
    "CooperativeSettings.opslDifficulty.Option04",
    "MainMenu.lnkExtras.Name",
    "PopupMenuOk.btnOk.Name",
    "PlasmaItem.Name",
    "NapalmItem.Name",
    "HUD.Netricsa.Level",
    "HUD.Netricsa.Lite",
    "SS2RSScores.Ping",
    "SS2RSMenu.Port",
    "SS2RSMenu.PortRow",
];

/// The lines that read the same in Russian as in English.
const SAME_RUSSIAN: [&str; 1] = ["HUD.Netricsa.Lite"];

/// The lines that leave a hole of the English text out on purpose: the English text has the system's own words for what went wrong in it, a line of ours
/// says it in its own words.
const HOLE_LEFT_OUT: [&str; 1] = ["SS2RSWizard.NotSaved"];

/// The tagged texts of a source file: `(key, English text)` of each string literal of the form `[ETRS|DTRS]Key.Name=Text`.
fn tagged(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for literal in literals(text) {
        if literal.starts_with("TTRS:") {
            continue;
        }
        let body = literal
            .strip_prefix("ETRS")
            .or_else(|| literal.strip_prefix("DTRS"))
            .unwrap_or(&literal);
        let Some((key, english)) = body.split_once('=') else {
            continue;
        };
        let tag = body.len() != literal.len();
        let key_like = (tag || key.contains('.'))
            && key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
        if key_like && key.chars().next().is_some_and(char::is_alphabetic) {
            out.push((key.to_owned(), english.to_owned()));
        }
    }
    out
}

/// The string literals of Rust source: comments and char literals skipped, escapes of `\"`, `\\`, `\n` and a line continued with `\` taken.
fn literals(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '/' if chars.get(i + 1) == Some(&'/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '\'' => {
                // A char literal ('"', '\"', '\n') or a lifetime.
                if chars.get(i + 1) == Some(&'\\') {
                    i += 4;
                } else if chars.get(i + 2) == Some(&'\'') {
                    i += 3;
                } else {
                    i += 1;
                }
            }
            '"' => {
                i += 1;
                let mut s = String::new();
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' {
                        i += 1;
                        match chars.get(i) {
                            Some('n') => s.push('\n'),
                            Some('"') => s.push('"'),
                            Some('\\') => s.push('\\'),
                            Some('\n') => {
                                while chars.get(i + 1).is_some_and(|c| c.is_whitespace()) {
                                    i += 1;
                                }
                            }
                            Some(&c) => {
                                s.push('\\');
                                s.push(c);
                            }
                            None => {}
                        }
                    } else {
                        s.push(chars[i]);
                    }
                    i += 1;
                }
                out.push(s);
                i += 1;
            }
            _ => i += 1,
        }
    }
    out
}

/// The sources of `crate_dir`'s `src` that are not tests, each cut before its test module.
fn sources(crate_dir: &str) -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(crate_dir)
        .join("src");
    let mut out = Vec::new();
    let mut stack = vec![dir];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if name != "tests" {
                    stack.push(path);
                }
                continue;
            }
            if !name.ends_with(".rs") || name.contains("test") || name == "l10n.rs" {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
            let cut = ["\n#[cfg(test)]\nmod ", "\n#[cfg(test)]\n#[path"]
                .iter()
                .filter_map(|m| text.find(m))
                .min()
                .unwrap_or(text.len());
            out.push((format!("{crate_dir}/{name}"), text[..cut].to_owned()));
        }
    }
    out
}

/// Every `(file, key, English)` the sources look up.
fn lookups() -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for crate_dir in ["ss2-ui", "ss2-app", "ss2-game"] {
        for (file, text) in sources(crate_dir) {
            for (key, english) in tagged(&text) {
                out.push((file.clone(), key, english));
            }
        }
    }
    out
}

fn has_line(table: &StringTable, key: &str) -> bool {
    table.translate(&format!("{key}=\u{1}")) != "\u{1}"
}

fn marks(text: &str) -> Vec<String> {
    let mut found: Vec<String> = text
        .split('{')
        .skip(1)
        .filter_map(|part| part.split_once('}').map(|(name, _)| format!("{{{name}}}")))
        .collect();
    found.extend(
        ["%1", "%2"]
            .iter()
            .filter(|m| text.contains(**m))
            .map(|m| (*m).to_owned()),
    );
    found.sort();
    found
}

#[test]
fn the_census_finds_the_lookups_of_the_code() {
    let all = lookups();
    // A few of each kind: the HUD, the options, the pickup lines, a menu of the wizard, the Netricsa.
    for key in [
        "ObjectActionMessage.UseButtonToTake",
        "HealthItem.Name",
        "HUD.Netricsa.Score",
        "SS2RSWizard.Title",
        "GamePlayerRespawn",
        "Scores.Frags",
    ] {
        assert!(all.iter().any(|(_, k, _)| k == key), "{key} was not found");
    }
    assert!(all.len() > 80, "{}", all.len());
}

#[test]
fn every_text_the_code_looks_up_has_a_german_and_a_russian_line() {
    let all = lookups();
    let (german, russian) = (own_table("deu"), own_table("rus"));
    let mut missing = Vec::new();
    for (file, key, _) in &all {
        if STAY.contains(&key.as_str()) {
            continue;
        }
        for (language, table) in [("German", &german), ("Russian", &russian)] {
            if !has_line(table, key) {
                missing.push(format!("{file}: {key} has no {language} line"));
            }
        }
    }
    missing.sort();
    missing.dedup();
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

#[test]
fn a_line_has_the_holes_of_its_english_text_and_is_a_translation() {
    let (german, russian) = (own_table("deu"), own_table("rus"));
    let mut wrong = Vec::new();
    for (file, key, english) in lookups() {
        if STAY.contains(&key.as_str()) {
            continue;
        }
        let tagged = format!("{key}={english}");
        for (language, table) in [("German", &german), ("Russian", &russian)] {
            let said = table.translate(&tagged);
            if !has_line(table, &key) {
                continue;
            }
            // The hole of the key a player bound, in the lines whose English text names it in words ("fire", "Esc").
            let mut want = marks(&english);
            if !said.contains("{key}") != !english.contains("{key}") && said.contains("{key}") {
                want.push("{key}".to_owned());
                want.sort();
            }
            if marks(&said) != want && !HOLE_LEFT_OUT.contains(&key.as_str()) {
                wrong.push(format!(
                    "{file}: {language} {key}: the holes differ: {said}"
                ));
            }
            let same = if language == "German" {
                SAME_GERMAN.contains(&key.as_str())
            } else {
                SAME_RUSSIAN.contains(&key.as_str())
            };
            let letters = english.chars().any(char::is_alphabetic);
            if said == english && !same && letters {
                wrong.push(format!("{file}: {language} {key} is not translated"));
            }
        }
    }
    wrong.sort();
    wrong.dedup();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The notifications the co-op HUD writes are looked up under keys it builds (`GameNotification.<name>`), so the scan cannot see them: they are named here, and
/// the source of `team_notes.rs` is checked to hold no other.
#[test]
fn every_notification_of_the_team_has_its_lines() {
    const NOTICES: [(&str, &str); 8] = [
        ("PlayerKilled", "%1 got himself killed."),
        ("PlayerKilledSelf", "%1 killed himself."),
        ("FellIntoAbyss", "%1 fell into the abyss."),
        ("PlayerHitTheground", "%1 hit the ground too hard."),
        ("PlayerFroze", "%1 froze to death."),
        ("PlayerKilledNoWeapon", "%1 killed %2"),
        ("PlayerLeft", "%1 has left the game."),
        ("PlayerJoined", "%1 has joined the game."),
    ];
    let source = sources("ss2-app")
        .into_iter()
        .find(|(file, _)| file.ends_with("team_notes.rs"))
        .unwrap()
        .1;
    let in_source: Vec<String> = literals(&source)
        .into_iter()
        .filter(|l| l.contains("=%1"))
        .collect();
    assert_eq!(in_source.len(), NOTICES.len(), "{in_source:?}");
    for (name, english) in NOTICES {
        assert!(
            in_source.contains(&format!("{name}={english}")),
            "{name} is not in team_notes.rs"
        );
        for table in [own_table("deu"), own_table("rus")] {
            let key = format!("GameNotification.{name}");
            assert!(has_line(&table, &key), "{key}");
            let tagged = format!("{key}={english}");
            let said = table.translate(&tagged);
            assert_eq!(marks(&said), marks(english), "{key}");
            assert_ne!(said, english, "{key}");
        }
    }
}

/// The menu: every label of the original's screens that our menus write has its lines.
#[test]
fn every_label_of_the_menus_has_a_german_and_a_russian_line() {
    let (german, russian) = (own_table("deu"), own_table("rus"));
    let mut missing = Vec::new();
    for (page, english, key) in crate::menu_strings::KEYS {
        let tagged = format!("{key}={english}");
        for (language, table) in [("German", &german), ("Russian", &russian)] {
            let said = table.translate(&tagged);
            if !has_line(table, key) {
                missing.push(format!("{page} {key} has no {language} line"));
            } else if marks(&said) != marks(english) {
                missing.push(format!("{page} {key}: the holes differ: {said}"));
            } else if !key.starts_with("SS2RS")
                && said.matches('\n').count() != english.matches('\n').count()
            {
                missing.push(format!("{page} {key}: the lines differ: {said}"));
            } else if said == *english
                && english.chars().any(char::is_alphabetic)
                && !(language == "German" && SAME_GERMAN.contains(key))
            {
                missing.push(format!("{page} {key} is not translated into {language}"));
            }
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

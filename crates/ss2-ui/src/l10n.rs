//! The game's own strings (roadmap T10-011): the lookup the original runs for every text it shows, and the translation tables it reads.
//!
//! **How the original works.** Every text in the game's code is written as `"<Key>=<English text>"` (for example `ETRSObjectActionMessage.UseButtonToTake=Press
//! {plcmdUse} to take`). Looking one up cuts the key off at the first `=`, drops a leading `DTRS`, `ETRS` or `TTRS:` tag, and searches the loaded translation
//! tables for what is left; the text after the `=` is the answer when no table has the key (so an install with no tables reads English). The tables are the
//! `*.tbl` files of `Content/SeriousSam2/Locales/` (the files of the folder named by the locale when one is chosen). A table is a text file: a header, a
//! count, then one `key=text` line per entry in which `\n` stands for a line break.
//!
//! This module is the pure part: [`StringTable`] reads table text and answers [`StringTable::translate`]. Finding the files in an install and choosing the locale
//! belong to the caller (`ss2-app`).
//!
//! **Not known** (no table ships in the retail install, `docs/re/localization.md`): the exact header of a table and whether a key repeated in two tables keeps
//! the first or the last text. Here the header is any line without `=`, and the **last** table read wins.

use std::borrow::Cow;
use std::collections::BTreeMap;

/// The tags the original strips from the head of a key before searching.
const KEY_TAGS: [&str; 3] = ["DTRS", "ETRS", "TTRS:"];

/// The key of a tagged text (`"ETRSFoo.Bar=Text"` gives `"Foo.Bar"`), and the English text after the first `=`.
/// `None` when the text has no `=` (it is then its own answer).
fn split_tagged(tagged: &str) -> Option<(&str, &str)> {
    let (head, default) = tagged.split_once('=')?;
    let mut key = head;
    for tag in KEY_TAGS {
        key = key.strip_prefix(tag).unwrap_or(key);
    }
    Some((key, default))
}

/// Our own strings (the `SS2RS*` keys) and our lines for the original's own keys in the languages this build carries: no table of an
/// install has them, and the first-run wizard shows before there is an install. `locale` is a folder name of the original's kind (`deu`,
/// `rus`). The original's keys (`orig_deu.txt`, `orig_rus.txt`, T10-195) are the labels, headings and messages the original's own
/// screens and HUD write, for which the retail install has no table; a table of the install is read over ours
/// (`ss2-app`'s `strings.rs`), so for the same key its text wins.
/// **Stand-in:** German and Russian only (T10-194): German is the one language the retail install has a folder for, Russian is
/// the one a player asked for; every other language reads English. Both were written from the English texts, and no native
/// speaker has read the Russian.
#[must_use]
pub fn own_table(locale: &str) -> StringTable {
    let mut table = StringTable::new();
    let locale = locale.to_ascii_lowercase();
    if locale.starts_with("de") {
        table.add_table(include_str!("own_deu.txt"));
        table.add_table(include_str!("orig_deu.txt"));
    } else if locale.starts_with("ru") {
        table.add_table(include_str!("own_rus.txt"));
        table.add_table(include_str!("orig_rus.txt"));
    }
    table
}

/// The translations that are loaded, by key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StringTable {
    entries: BTreeMap<String, String>,
}

impl StringTable {
    /// A table with nothing in it: every text reads as its English default.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add the entries of one table file's text. Lines without `=` (the header and the count) are skipped, as are empty keys; `\n` in a text becomes a
    /// line break. A line ends at a CR, an LF or a pair of them (a file from a Macintosh has lone CRs), as the original's reader cuts it. A key that is
    /// already there is replaced. Returns how many entries the text gave.
    pub fn add_table(&mut self, text: &str) -> usize {
        let mut added = 0;
        // An empty piece between a pair of breaks has no `=` and so gives nothing.
        for line in text.trim_start_matches('\u{feff}').split(['\r', '\n']) {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            if key.is_empty() {
                continue;
            }
            self.entries
                .insert(key.to_owned(), value.trim_end().replace("\\n", "\n"));
            added += 1;
        }
        added
    }

    /// Put the entries of `other` over these.
    pub fn extend(&mut self, other: StringTable) {
        self.entries.extend(other.entries);
    }

    /// How many entries the table holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no table gave any entry.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The text of a tagged string (`"ETRSKey=English text"`): the table's text for the key, else the English text after the `=`. A text with no `=`
    /// (or only `"="`) is returned as it is.
    #[must_use]
    pub fn translate<'a>(&'a self, tagged: &'a str) -> Cow<'a, str> {
        if tagged == "=" {
            return Cow::Borrowed(tagged);
        }
        match split_tagged(tagged) {
            Some((key, default)) => match self.entries.get(key) {
                Some(text) => Cow::Borrowed(text.as_str()),
                None => Cow::Borrowed(default),
            },
            None => Cow::Borrowed(tagged),
        }
    }

    /// [`translate`](Self::translate) with the `{plcmdUse}`-style command names of the text replaced: each `(name, value)` of `names` replaces `{name}`.
    #[must_use]
    pub fn translate_with(&self, tagged: &str, names: &[(&str, &str)]) -> String {
        let mut text = self.translate(tagged).into_owned();
        for (name, value) in names {
            text = text.replace(&format!("{{{name}}}"), value);
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_without_a_table_reads_its_english_default() {
        let table = StringTable::new();
        assert_eq!(
            table.translate("ETRSObjectActionMessage.UseButtonToTake=Press {plcmdUse} to take"),
            "Press {plcmdUse} to take"
        );
        assert_eq!(table.translate("plain"), "plain");
        assert_eq!(table.translate("="), "=");
        // Only the first "=" cuts: the default may hold more.
        assert_eq!(table.translate("ETRSA.B=x=y"), "x=y");
    }

    #[test]
    fn a_table_replaces_the_default_by_key_without_the_tag() {
        let mut table = StringTable::new();
        let given = table.add_table(
            "\u{feff}TRANSLATION TABLE\n2\nObjectActionMessage.UseButtonToTake=Nimm {plcmdUse}\r\nHealthItem.Name=Leben\\nzwei\n=empty key\n",
        );
        assert_eq!(given, 2);
        assert_eq!(
            table.translate("ETRSObjectActionMessage.UseButtonToTake=Press {plcmdUse} to take"),
            "Nimm {plcmdUse}"
        );
        assert_eq!(table.translate("ETRSHealthItem.Name=Health"), "Leben\nzwei");
        assert_eq!(table.translate("ETRSArmorItem.Name=Armor"), "Armor");
        // The other tags give the same key.
        assert_eq!(table.translate("DTRSHealthItem.Name=H"), "Leben\nzwei");
        assert_eq!(table.translate("TTRS:HealthItem.Name=H"), "Leben\nzwei");
    }

    #[test]
    fn a_table_of_lone_carriage_returns_has_its_lines() {
        let mut table = StringTable::new();
        let given = table.add_table("2\rA.B=eins\rC.D=zwei\r");
        assert_eq!(given, 2);
        assert_eq!(table.translate("ETRSC.D=two"), "zwei");
        // The two kinds of pair are one break each.
        let mut both = StringTable::new();
        assert_eq!(both.add_table("A.B=eins\n\rC.D=zwei\r\nE.F=drei"), 3);
    }

    #[test]
    fn our_own_strings_come_with_the_build_for_german() {
        let title = "SS2RSWizard.Title=Find Serious Sam 2";
        assert_ne!(own_table("deu").translate(title), "Find Serious Sam 2");
        assert_eq!(own_table("fra").translate(title), "Find Serious Sam 2");
        assert!(own_table("").is_empty());
    }

    /// T10-194: Russian comes for the folder name `rus` and for what a system calls its language (`ru`, `RU`, `ru-RU`).
    #[test]
    fn our_own_strings_come_with_the_build_for_russian() {
        let title = "SS2RSWizard.Title=Find Serious Sam 2";
        for locale in ["rus", "RUS", "ru", "ru-RU"] {
            let said = own_table(locale).translate(title).into_owned();
            assert_eq!(said, "Поиск Serious Sam 2", "{locale}");
        }
        assert_eq!(own_table("ukr").translate(title), "Find Serious Sam 2");
        assert_ne!(own_table("rus"), own_table("deu"));
    }

    /// T10-194: the Russian table has the keys of the German one and nothing else, the holes, line breaks and words that must stay
    /// (`{name}`, `\n`, `ngrok tcp`), and only letters the menus' fonts have.
    #[test]
    fn the_russian_table_is_the_german_one_in_russian() {
        let keys = |text: &'static str| -> std::collections::BTreeMap<&'static str, &'static str> {
            text.lines()
                .filter_map(|line| line.split_once('='))
                .collect()
        };
        let holes = |text: &str| -> Vec<String> {
            let mut found: Vec<String> = text
                .split('{')
                .skip(1)
                .filter_map(|part| part.split_once('}').map(|(name, _)| name.to_owned()))
                .collect();
            found.sort();
            found
        };
        let german = keys(include_str!("own_deu.txt"));
        let russian = keys(include_str!("own_rus.txt"));
        let missing: Vec<_> = german
            .keys()
            .filter(|k| !russian.contains_key(*k))
            .collect();
        let extra: Vec<_> = russian
            .keys()
            .filter(|k| !german.contains_key(*k))
            .collect();
        assert!(missing.is_empty(), "no Russian line: {missing:?}");
        assert!(extra.is_empty(), "no German line: {extra:?}");
        // The letters of the fonts the menus draw with (`docs/re/fnt.md`): the HD Zurich has no `Ё` or `ё`, the Verdana of the menus
        // no `Ё` or `Ъ`; a letter a font lacks is drawn as another one (`hud::fold`), which is not what a text of ours should need.
        // Nor are the dashes, dots and quotes of a word processor in all of them.
        let lacks = "ЁёЪ\u{2013}\u{2014}\u{2026}\u{2018}\u{2019}\u{201c}\u{201d}\u{201e}\u{2116}\u{b0}\u{ab}\u{bb}";
        for (key, text) in &russian {
            assert!(!text.trim().is_empty(), "{key} is empty");
            assert_eq!(text, &text.trim_end(), "{key} ends in a blank");
            assert_eq!(holes(text), holes(german[key]), "{key}");
            assert_eq!(
                text.matches("\\n").count(),
                german[key].matches("\\n").count(),
                "{key}"
            );
            for c in text.chars() {
                let letter = c.is_ascii() || ('\u{410}'..='\u{44f}').contains(&c);
                assert!(letter && !lacks.contains(c), "{key}: {c:?}");
            }
            // A line that is not a name, a number or a key reads in Russian: it has a Russian letter in it unless it is one of these.
            let same = [
                "SS2RSOptions.Word.FXAA",
                "SS2RSOptions.Row.key_weapon_slot_2",
                "SS2RSOptions.Row.key_weapon_slot_4",
                // What is printed on these keys of a Russian keyboard too.
                "SS2RSKey.Backspace",
                "SS2RSKey.Delete",
                "SS2RSKey.Insert",
                "SS2RSKey.Home",
                "SS2RSKey.End",
                "SS2RSKey.PageUp",
                "SS2RSKey.PageDown",
                "SS2RSKey.CapsLock",
                "SS2RSKey.ScrollLock",
            ];
            let russian_letter = text.chars().any(|c| ('\u{410}'..='\u{44f}').contains(&c));
            assert!(
                russian_letter || same.contains(key),
                "{key} is not translated"
            );
        }
        // What must reach the player as it is written.
        for (key, kept) in [
            ("SS2RSMsg.InternetNote", "ngrok tcp {port}"),
            ("SS2RSMsg.RouterFailed", "ngrok tcp {port}"),
            ("SS2RSMsg.RouterShared", "ngrok tcp {port}  (docs/COOP.md)"),
            ("SS2RSWizard.Nothing", "All_PC_01.gro"),
            (
                "SS2RSMsg.UpdateWhere",
                "github.com/Ihor-Ihorevych/SS2RS/releases",
            ),
        ] {
            assert!(russian[key].contains(kept), "{key}");
        }
    }

    /// The holes of a line: `{name}` places and the `%1`, `%2` of the original's notifications, sorted.
    fn marks(text: &str) -> Vec<String> {
        let mut found: Vec<String> = text
            .split('{')
            .skip(1)
            .filter_map(|part| part.split_once('}').map(|(name, _)| format!("{{{name}}}")))
            .collect();
        for mark in ["%1", "%2", "%s", "%d"] {
            for _ in 0..text.matches(mark).count() {
                found.push(mark.to_owned());
            }
        }
        found.sort();
        found
    }

    fn lines(text: &'static str) -> std::collections::BTreeMap<&'static str, &'static str> {
        text.lines()
            .filter_map(|line| line.split_once('='))
            .collect()
    }

    /// The lines of ours for the original's own keys (T10-195): German and Russian have the same keys, each with the holes and line breaks
    /// of the other, and only letters the fonts of the menu and the HUD have (`docs/re/fnt.md`).
    #[test]
    fn the_originals_keys_have_german_and_russian_lines_with_the_same_marks() {
        let german = lines(include_str!("orig_deu.txt"));
        let russian = lines(include_str!("orig_rus.txt"));
        assert!(german.len() > 200, "{}", german.len());
        let missing: Vec<_> = german
            .keys()
            .filter(|k| !russian.contains_key(*k))
            .collect();
        let extra: Vec<_> = russian
            .keys()
            .filter(|k| !german.contains_key(*k))
            .collect();
        assert!(missing.is_empty(), "no Russian line: {missing:?}");
        assert!(extra.is_empty(), "no German line: {extra:?}");
        let lacks = "ЁёЪ\u{2013}\u{2014}\u{2026}\u{2018}\u{2019}\u{201c}\u{201d}\u{201e}\u{2116}\u{b0}\u{ab}\u{bb}";
        // Names and words that read the same in Russian as in English.
        let same = ["HUD.Netricsa.Lite"];
        for (key, text) in &russian {
            assert!(!text.trim().is_empty() && *text == text.trim_end(), "{key}");
            assert_eq!(marks(text), marks(german[key]), "{key}");
            assert_eq!(
                text.matches("\\n").count(),
                german[key].matches("\\n").count(),
                "{key}"
            );
            for c in text.chars() {
                let letter = c.is_ascii() || ('\u{410}'..='\u{44f}').contains(&c);
                assert!(letter && !lacks.contains(c), "{key}: {c:?}");
            }
            let russian_letter = text.chars().any(|c| ('\u{410}'..='\u{44f}').contains(&c));
            assert!(
                russian_letter || same.contains(key),
                "{key} is not translated"
            );
        }
        // The German of ours has no other letter than the fonts have (T10-195: "„" has none, so a line uses plain quotes).
        let own_german = lines(include_str!("own_deu.txt"));
        for (key, text) in german.iter().chain(&own_german) {
            for c in text.chars() {
                assert!(c.is_ascii() || "ÄÖÜäöüß".contains(c), "{key}: {c:?}");
            }
        }
    }

    /// T10-195: the original's keys and ours come in one table per language, and a table of the install read over it wins for the keys it has.
    #[test]
    fn a_language_has_both_our_own_keys_and_the_original_s() {
        for locale in ["deu", "rus"] {
            let table = own_table(locale);
            let a_menu_row = "MainMenu.lnkSinglePlayer.Name=SINGLE PLAYER";
            let ours = "SS2RSWizard.Title=Find Serious Sam 2";
            assert_ne!(table.translate(a_menu_row), "SINGLE PLAYER", "{locale}");
            assert_ne!(table.translate(ours), "Find Serious Sam 2", "{locale}");
            let mut over = table.clone();
            over.add_table("1\nMainMenu.lnkSinglePlayer.Name=ONE PLAYER\n");
            assert_eq!(over.translate(a_menu_row), "ONE PLAYER");
            assert_eq!(over.translate(ours), table.translate(ours));
        }
        assert_eq!(
            own_table("fra").translate("MainMenu.lnkSinglePlayer.Name=SINGLE PLAYER"),
            "SINGLE PLAYER"
        );
    }

    #[test]
    fn a_later_table_wins_and_commands_are_named() {
        let mut table = StringTable::new();
        table.add_table("A.B=one\n");
        table.add_table("A.B=two {plcmdUse}\n");
        assert_eq!(table.len(), 1);
        assert_eq!(
            table.translate_with("ETRSA.B=en", &[("plcmdUse", "E")]),
            "two E"
        );
        assert_eq!(
            StringTable::new().translate_with("ETRSX=Press {plcmdUse}", &[("plcmdUse", "F")]),
            "Press F"
        );
    }
}

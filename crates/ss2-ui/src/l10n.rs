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

/// Our own strings (the `SS2RS*` keys) in the languages this build carries: no table of an install has them, and the
/// first-run wizard shows before there is an install. `locale` is a folder name of the original's kind (`deu`).
/// **Stand-in:** German only, the one language the retail install has a folder for.
#[must_use]
pub fn own_table(locale: &str) -> StringTable {
    let mut table = StringTable::new();
    if locale.to_ascii_lowercase().starts_with("de") {
        table.add_table(include_str!("own_deu.txt"));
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

//! The game's own strings from the install (T10-011): the translation tables the original reads at start-up and the locale it reads them for.
//!
//! The original loads the `*.tbl` files of `Content/SeriousSam2/Locales/` (the files below `Locales/<locale>/` when `str_strCurrentLocale` of `Sam2.ini` names a
//! locale) and answers every text through them, falling back to the English text written in its code (`ss2_ui::l10n`). The retail install carries no table
//! (`docs/re/localization.md`), so there the texts read English; a language pack or a mod that brings tables is picked up without a change here.
//!
//! With no locale set the original picks a locale folder that matches the system language, and so does [`locale`]; the player's choice on the options screen
//! comes before both.
//!
//! **From the original's code** (T10-169): the file is read by its first bytes (`FF FE` and `FE FF` are UTF-16 of either order, `EF BB BF` UTF-8), its
//! first number is the count of entries (a file without one is not read at all), a line breaks at CR, LF or either pair, `\n` in a line is a line break,
//! and a line with no `=` gives nothing. A file with no mark is read as ASCII, a byte beyond 0x7E coming out as a control character; ours reads it as
//! UTF-8 when it is valid and as Windows-1252 when not (`ss2_vfs::decode_text`).
//!
//! **Stand-in:** The tables' own header is skipped as any line without `=` (the format of the header text is unseen, and a table with no count is read
//! here though the original drops it), and a key met twice keeps the last text (the original's choice is unknown).

use ss2_ui::l10n::StringTable;
use ss2_vfs::{EntryKind, Vfs, VfsPath};

const INSTALL_OPTIONS: &str = "Content/SeriousSam2/Sam2.ini";
const LOCALES_DIR: &str = "Content/SeriousSam2/Locales";
/// How deep a locale folder is searched, and how many tables are read: a guard against a pack that loops or floods.
const MAX_DEPTH: usize = 4;
const MAX_TABLES: usize = 64;

/// The locale the player's install is set to (`str_strCurrentLocale` of `Sam2.ini`); empty when none.
pub(crate) fn current_locale(vfs: &dyn Vfs) -> String {
    VfsPath::new(INSTALL_OPTIONS)
        .ok()
        .and_then(|p| vfs.read(&p).ok())
        .and_then(|ini| {
            crate::controls::ini_value(&ss2_vfs::decode_text(&ini), "str_strCurrentLocale")
                .map(|v| v.trim_matches('"').trim().to_owned())
        })
        .unwrap_or_default()
}

/// A table file's text, as the original's text reader takes it (UTF-16 of either byte order or UTF-8, by the mark; `ss2_vfs::decode_text`).
/// A file with no mark that is not UTF-8 is read in the code page of its place or, failing that, of the language `language` it is
/// read for (T10-197: Windows-1251 for Russian; Windows-1252 for anything else, as before).
fn table_text(bytes: &[u8], file: &VfsPath, language: &str) -> String {
    let page = ss2_vfs::EightBitPage::for_path(file.as_str())
        .unwrap_or_else(|| ss2_vfs::EightBitPage::for_locale(language));
    ss2_vfs::decode_text_in(bytes, page)
}

/// The `.tbl` files at `dir`, and below it when `deep`, in name order.
fn find_tables(vfs: &dyn Vfs, dir: &str, deep: bool, depth: usize, out: &mut Vec<VfsPath>) {
    let Some(entries) = VfsPath::new(dir).ok().and_then(|d| vfs.list(&d).ok()) else {
        return;
    };
    for entry in entries {
        if out.len() >= MAX_TABLES {
            return;
        }
        let path = format!("{dir}/{}", entry.name);
        match entry.kind {
            EntryKind::File if entry.name.ends_with(".tbl") => {
                if let Ok(path) = VfsPath::new(&path) {
                    out.push(path);
                }
            }
            EntryKind::Dir if deep && depth < MAX_DEPTH => {
                find_tables(vfs, &path, true, depth + 1, out);
            }
            _ => {}
        }
    }
}

/// The tables of `locale` (the `Locales/` folder itself when empty) as one [`StringTable`].
#[cfg(test)]
pub(crate) fn load_tables(vfs: &dyn Vfs, locale: &str) -> StringTable {
    load_tables_for(vfs, locale, locale)
}

/// [`load_tables`] of the folder `locale`, its files with no mark read as the language `language` is written (the two differ when an
/// edition keeps its tables in `Locales/` itself and the player chose a language).
fn load_tables_for(vfs: &dyn Vfs, locale: &str, language: &str) -> StringTable {
    let locale = locale.trim_matches(['/', '\\']);
    let mut files = Vec::new();
    if locale.is_empty() {
        find_tables(vfs, LOCALES_DIR, false, 0, &mut files);
    } else {
        find_tables(vfs, &format!("{LOCALES_DIR}/{locale}"), true, 0, &mut files);
    }
    let mut table = StringTable::new();
    for file in files {
        if let Ok(bytes) = vfs.read(&file) {
            table.add_table(&table_text(&bytes, &file, language));
        }
    }
    table
}

/// A line of a level's script or an objective in the language in force: only a tagged text (`TTRS:`, `ETRS`, `DTRS`) is
/// looked up, since a lookup cuts a text at its first `=`.
pub(crate) fn script_line(table: &StringTable, text: &str) -> String {
    if ["TTRS:", "ETRS", "DTRS"]
        .iter()
        .any(|tag| text.starts_with(tag))
    {
        ss2_ui::hud::strip_key(&table.translate(text)).to_owned()
    } else {
        text.to_owned()
    }
}

/// The language folders our own strings have a table for (`ss2_ui::l10n::own_table`); offered even when the install has no such
/// folder, so that a system in one of these languages picks it on the first start and the options row lists it (T10-194).
const OWN_LANGUAGES: [&str; 2] = ["deu", "rus"];
/// The folder English is asked for by, as the original names it.
const ENGLISH: &str = "enu";

/// The language folder for the player's choice `chosen` (the options row; empty is automatic), the install's own
/// `str_strCurrentLocale` `ini` and the system's language `system`, among the folders `folders`: the choice, else the
/// install's, else the folder the system's language names, else the one that shares its first two letters. Empty when
/// none fits. **Stand-in:** how many letters the original's second pass compares is not known; two here.
fn choose_locale(chosen: &str, ini: &str, system: Option<&str>, folders: &[String]) -> String {
    match chosen {
        "english" => return ENGLISH.to_owned(),
        "" => {}
        name => return name.to_owned(),
    }
    if !ini.is_empty() {
        return ini.to_owned();
    }
    let Some(system) = system else {
        return String::new();
    };
    let head = |name: &str| name.get(..2).map(str::to_ascii_lowercase);
    folders
        .iter()
        .find(|name| name.eq_ignore_ascii_case(system))
        .or_else(|| folders.iter().find(|name| head(name) == head(system)))
        .cloned()
        .unwrap_or_default()
}

/// The languages there is something for: the install's folders and our own.
pub(crate) fn folders(vfs: Option<&dyn Vfs>) -> Vec<String> {
    let mut folders = vfs.map(ss2_vfs::locale_folders).unwrap_or_default();
    for own in OWN_LANGUAGES {
        if !folders.iter().any(|f| f.eq_ignore_ascii_case(own)) {
            folders.push(own.to_owned());
        }
    }
    folders
}

/// The language in force: [`choose_locale`] of this install and this system.
pub(crate) fn locale(vfs: Option<&dyn Vfs>, chosen: &str) -> String {
    choose_locale(
        chosen,
        &vfs.map(current_locale).unwrap_or_default(),
        ss2_platform::locale::system_language().as_deref(),
        &folders(vfs),
    )
}

/// Every string table for `locale`: our own, and over them those of the install (the tables of the `Locales/` folder
/// itself when the install has no folder of that language).
pub(crate) fn load(vfs: Option<&dyn Vfs>, locale: &str) -> StringTable {
    let mut table = ss2_ui::l10n::own_table(locale);
    if let Some(vfs) = vfs {
        let has_folder = ss2_vfs::locale_folders(vfs)
            .iter()
            .any(|f| f.eq_ignore_ascii_case(locale));
        table.extend(load_tables_for(
            vfs,
            if has_folder { locale } else { "" },
            locale,
        ));
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_vfs::MemoryVfs;

    #[test]
    fn no_tables_means_english() {
        let vfs = MemoryVfs::new();
        assert!(load(Some(&vfs), "").is_empty());
    }

    #[test]
    fn the_tables_of_the_chosen_locale_are_read() {
        let mut vfs = MemoryVfs::new();
        vfs.insert(
            INSTALL_OPTIONS,
            b"str_strCurrentLocale = \"deu\";\r\n".to_vec(),
        )
        .unwrap();
        vfs.insert(
            "Content/SeriousSam2/Locales/deu/Game.tbl",
            b"1\nHealthItem.Name=Leben\n".to_vec(),
        )
        .unwrap();
        vfs.insert(
            "Content/SeriousSam2/Locales/Other.tbl",
            b"1\nSomething.Else=Base\n".to_vec(),
        )
        .unwrap();
        assert_eq!(current_locale(&vfs), "deu");
        let table = load(Some(&vfs), &current_locale(&vfs));
        assert_eq!(table.translate("ETRSHealthItem.Name=Health"), "Leben");
        // The Locales folder's own table is not read once a locale is chosen.
        assert_eq!(table.translate("ETRSSomething.Else=Armor"), "Armor");
        let base = load_tables(&vfs, "");
        assert_eq!(base.translate("ETRSSomething.Else=Armor"), "Base");
    }

    /// T10-197: a table of a Russian edition is in Windows-1251 with no mark, which the plain reader would turn into Western letters.
    #[test]
    fn a_russian_table_with_no_mark_is_read_as_windows_1251() {
        // `Здоровье` in Windows-1251.
        let line = &b"1\nHealthItem.Name=\xC7\xE4\xEE\xF0\xEE\xE2\xFC\xE5\n"[..];
        let health = "ETRSHealthItem.Name=Health";
        let mut vfs = MemoryVfs::new();
        vfs.insert("Content/SeriousSam2/Locales/rus/Game.tbl", line.to_vec())
            .unwrap();
        assert_eq!(load(Some(&vfs), "rus").translate(health), "Здоровье");
        // The edition keeps its table in `Locales/` itself: the language the player chose says how it is written.
        let mut root = MemoryVfs::new();
        root.insert("Content/SeriousSam2/Locales/Game.tbl", line.to_vec())
            .unwrap();
        assert_eq!(load(Some(&root), "rus").translate(health), "Здоровье");
        assert_ne!(load(Some(&root), "deu").translate(health), "Здоровье");
        // Its name says it too, whatever language is chosen.
        let mut named = MemoryVfs::new();
        named
            .insert("Content/SeriousSam2/Locales/Game_RUS.tbl", line.to_vec())
            .unwrap();
        assert_eq!(load(Some(&named), "").translate(health), "Здоровье");
        // A mark and UTF-8 are read as they are.
        let mut utf8 = MemoryVfs::new();
        utf8.insert(
            "Content/SeriousSam2/Locales/rus/Game.tbl",
            "1\nHealthItem.Name=Здоровье\n".as_bytes().to_vec(),
        )
        .unwrap();
        assert_eq!(load(Some(&utf8), "rus").translate(health), "Здоровье");
        // A German table stays Windows-1252.
        let mut german = MemoryVfs::new();
        german
            .insert(
                "Content/SeriousSam2/Locales/deu/Game.tbl",
                b"1\nHealthItem.Name=Gr\xFC\xDFe\n".to_vec(),
            )
            .unwrap();
        assert_eq!(
            load(Some(&german), "deu").translate(health),
            "Gr\u{fc}\u{df}e"
        );
    }

    /// T10-195: our own lines for the original's keys fill what an install has no table for, and the install's own table wins for the keys it has.
    #[test]
    fn an_installs_own_table_wins_over_our_lines_for_the_originals_keys() {
        let menu = "ETRSMainMenu.lnkSinglePlayer.Name=SINGLE PLAYER";
        let health = "ETRSHealthItem.Name=Health";
        // No install: ours, in each of our languages.
        let none = MemoryVfs::new();
        for locale in ["deu", "rus"] {
            let ours = load(Some(&none), locale);
            assert_ne!(ours.translate(menu), "SINGLE PLAYER", "{locale}");
            assert_ne!(ours.translate(health), "Health", "{locale}");
        }
        // An install with a Russian table that has one of the two keys.
        let mut vfs = MemoryVfs::new();
        vfs.insert(
            "Content/SeriousSam2/Locales/rus/Game.tbl",
            b"1\nHealthItem.Name=ZDOROVIE\n".to_vec(),
        )
        .unwrap();
        let table = load(Some(&vfs), "rus");
        assert_eq!(table.translate(health), "ZDOROVIE", "the install wins");
        assert_eq!(
            table.translate(menu),
            load(Some(&none), "rus").translate(menu),
            "the key the install has no line for stays ours"
        );
        assert_ne!(table.translate(menu), "SINGLE PLAYER");
    }

    #[test]
    fn script_lines_are_looked_up_only_when_tagged() {
        let mut table = StringTable::new();
        table.add_table("Obj.A=Ziel\n");
        assert_eq!(script_line(&table, "TTRS:Obj.A=Goal"), "Ziel");
        assert_eq!(script_line(&table, "TTRS:Obj.B=Other"), "Other");
        assert_eq!(script_line(&table, "TTRS:nokey"), "nokey");
        assert_eq!(script_line(&table, "a = b"), "a = b");
    }

    #[test]
    fn the_choice_comes_first_then_the_install_then_the_system() {
        let folders = ["deu".to_owned(), "fra".to_owned()];
        let choose = |chosen, ini, system| choose_locale(chosen, ini, system, &folders);
        assert_eq!(choose("fra", "deu", Some("deu")), "fra");
        assert_eq!(choose("english", "deu", Some("deu")), "enu");
        assert_eq!(choose("", "fra", Some("deu")), "fra");
        assert_eq!(choose("", "", Some("deu")), "deu");
        assert_eq!(choose("", "", Some("dea")), "deu");
        assert_eq!(choose("", "", Some("de")), "deu");
        assert_eq!(choose("", "", Some("ukr")), "");
        assert_eq!(choose("", "", None), "");
    }

    /// T10-194: a Russian system ends at `rus` however it says its language (Windows `RUS`, a POSIX `ru`, an Android tag that
    /// `ss2_platform::locale` has cut to `ru`), with no folder in any install, and the options row lists it beside German.
    #[test]
    fn a_russian_system_picks_russian_and_the_language_row_offers_it_without_a_folder() {
        let own = folders(None);
        assert_eq!(own, ["deu", "rus"]);
        for system in ["rus", "RUS", "ru", "ru-RU", "ru_RU"] {
            assert_eq!(choose_locale("", "", Some(system), &own), "rus", "{system}");
        }
        // The player's choice and the install's own setting still come first.
        assert_eq!(choose_locale("deu", "", Some("ru"), &own), "deu");
        assert_eq!(choose_locale("", "fra", Some("ru"), &own), "fra");
        assert_eq!(choose_locale("english", "", Some("ru"), &own), "enu");
        // An install with no folder of either language, and one that has `rus` of its own.
        let vfs = MemoryVfs::new();
        assert_eq!(folders(Some(&vfs)), ["deu", "rus"]);
        let mut with = MemoryVfs::new();
        with.insert(
            "Content/SeriousSam2/Locales/RUS/a.tbl",
            b"1\nA.B=x\n".to_vec(),
        )
        .unwrap();
        // However the file system spells the folder, it is there once.
        let lower: Vec<String> = folders(Some(&with))
            .iter()
            .map(|f| f.to_ascii_lowercase())
            .collect();
        assert_eq!(lower, ["rus", "deu"]);
        // The row's words: automatic, English, then each language once.
        let words = ss2_game::settings::language_words(&folders(Some(&vfs)), "");
        assert_eq!(words, ["auto", "english", "deu", "rus"]);
        // What the language in force gives: our Russian lines with no table of the install at all.
        let table = load(Some(&vfs), "rus");
        assert_eq!(table.translate("SS2RSMenu.Players=PLAYERS"), "ИГРОКИ");
        assert_eq!(load(None, "rus"), ss2_ui::l10n::own_table("rus"));
    }

    /// A table of a language in its own alphabet, as a pack of that language would carry it (T10-169): UTF-16 of either byte order
    /// or UTF-8 with the mark, in one folder, one table each.
    #[test]
    fn the_tables_of_a_cyrillic_pack_are_read_whatever_their_mark() {
        let text =
            "3\r\nHealthItem.Name=Здоровье\r\nArmorItem.Name=Броня\\nщит\r\nWeapon.Name=Ёж\r\n";
        let mut little = vec![0xFF, 0xFE];
        let mut big = vec![0xFE, 0xFF];
        for unit in text.encode_utf16() {
            little.extend(unit.to_le_bytes());
            big.extend(unit.to_be_bytes());
        }
        let mut marked = vec![0xEF, 0xBB, 0xBF];
        marked.extend(text.as_bytes());
        for (file, bytes) in [("a_le", little), ("b_be", big), ("c_utf8", marked)] {
            let mut one = MemoryVfs::new();
            one.insert(
                &format!("Content/SeriousSam2/Locales/rus/{file}.tbl"),
                bytes,
            )
            .unwrap();
            let table = load_tables(&one, "rus");
            assert_eq!(table.len(), 3, "{file}");
            assert_eq!(
                table.translate("ETRSHealthItem.Name=Health"),
                "Здоровье",
                "{file}"
            );
            assert_eq!(
                table.translate("ETRSArmorItem.Name=Armor"),
                "Броня\nщит",
                "{file}"
            );
        }
    }

    #[test]
    fn utf16_tables_are_read() {
        let mut bytes = vec![0xFF, 0xFE];
        for u in "A.B=Grüße\n".encode_utf16() {
            bytes.extend(u.to_le_bytes());
        }
        let mut table = StringTable::new();
        table.add_table(&table_text(&bytes, &VfsPath::new("a.tbl").unwrap(), ""));
        assert_eq!(table.translate("A.B=x"), "Grüße");
    }
}

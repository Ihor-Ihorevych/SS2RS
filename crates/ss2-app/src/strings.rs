//! The game's own strings from the install (T10-011): the translation tables the original reads at start-up and the locale it reads them for.
//!
//! The original loads the `*.tbl` files of `Content/SeriousSam2/Locales/` (the files below `Locales/<locale>/` when `str_strCurrentLocale` of `Sam2.ini` names a
//! locale) and answers every text through them, falling back to the English text written in its code (`ss2_ui::l10n`). The retail install carries no table
//! (`docs/re/localization.md`), so there the texts read English; a language pack or a mod that brings tables is picked up without a change here.
//!
//! **Stand-in:** the original, with no locale set, picks a locale folder that matches the system language; here an empty `str_strCurrentLocale` loads the
//! tables of the `Locales/` folder itself only. The tables' own header is skipped as any line without `=` (the format is unseen).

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
            crate::controls::ini_value(&String::from_utf8_lossy(&ini), "str_strCurrentLocale")
                .map(|v| v.trim_matches('"').trim().to_owned())
        })
        .unwrap_or_default()
}

/// A table file's text: UTF-16 with a byte-order mark, else UTF-8 (lossy).
fn table_text(bytes: &[u8]) -> String {
    match bytes {
        [0xFF, 0xFE, rest @ ..] => {
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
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
pub(crate) fn load_tables(vfs: &dyn Vfs, locale: &str) -> StringTable {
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
            table.add_table(&table_text(&bytes));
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

/// The strings of the install `vfs` for the locale its `Sam2.ini` names.
pub(crate) fn load(vfs: &dyn Vfs) -> StringTable {
    load_tables(vfs, &current_locale(vfs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_vfs::MemoryVfs;

    #[test]
    fn no_tables_means_english() {
        let vfs = MemoryVfs::new();
        assert!(load(&vfs).is_empty());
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
            b"1\nArmorItem.Name=Base\n".to_vec(),
        )
        .unwrap();
        assert_eq!(current_locale(&vfs), "deu");
        let table = load(&vfs);
        assert_eq!(table.translate("ETRSHealthItem.Name=Health"), "Leben");
        // The Locales folder's own table is not read once a locale is chosen.
        assert_eq!(table.translate("ETRSArmorItem.Name=Armor"), "Armor");
        let base = load_tables(&vfs, "");
        assert_eq!(base.translate("ETRSArmorItem.Name=Armor"), "Base");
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
    fn utf16_tables_are_read() {
        let mut bytes = vec![0xFF, 0xFE];
        for u in "A.B=Grüße\n".encode_utf16() {
            bytes.extend(u.to_le_bytes());
        }
        let mut table = StringTable::new();
        table.add_table(&table_text(&bytes));
        assert_eq!(table.translate("A.B=x"), "Grüße");
    }
}

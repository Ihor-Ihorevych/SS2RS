//! Who a player looks like in co-op (T09-009): the characters are the `.nfo` files of the players' model folder, each with
//! a name, a model and, for some, a size. A player's choice travels as the file's name; a machine without that character
//! shows Sam.

use ss2_vfs::{EntryKind, Nfo, Vfs, VfsPath};

/// Where the characters are described.
const FOLDER: &str = "Content/SeriousSam2/Models/Player";
/// Sam's own file: he is the empty choice.
const SAM: &str = "serioussam";
/// The longest name of a choice, characters.
pub const MAX_LOOK_CHARS: usize = 48;

/// What a client says to the host with this in front is not chat but who its player looks like.
pub const LOOK_MARK: char = '\u{1}';

/// One character.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerLook {
    /// The choice: the name of its file without the ending, lower case; empty for Sam.
    pub id: String,
    /// The name on the menu.
    pub name: String,
    /// Its model.
    pub model: String,
    /// How large the model is drawn (`MODEL_STRETCH`).
    pub stretch: f32,
}

/// `id` as a choice that can be looked up: the name of a file, never a path; empty (Sam) for anything else.
#[must_use]
pub fn clean_id(id: &str) -> String {
    let id = id.trim().to_ascii_lowercase();
    let fine = |c: char| c.is_ascii_alphanumeric() || " _-+'".contains(c);
    if id == SAM || id.len() > MAX_LOOK_CHARS || !id.chars().all(fine) {
        return String::new();
    }
    id
}

/// The character of the choice `id`; `None` when this machine does not have it.
#[must_use]
pub fn find(vfs: &dyn Vfs, id: &str) -> Option<PlayerLook> {
    let id = clean_id(id);
    let file = if id.is_empty() { SAM } else { &id };
    let path = VfsPath::new(&format!("{FOLDER}/{file}.nfo")).ok()?;
    let nfo = Nfo::parse(&vfs.read(&path).ok()?).ok()?;
    let model = nfo.get("MODEL")?.to_owned();
    if !vfs.exists(&VfsPath::new(&model).ok()?) {
        return None;
    }
    let stretch = nfo.get("MODEL_STRETCH").and_then(|s| s.trim().parse().ok());
    Some(PlayerLook {
        name: nfo.get("NAME").unwrap_or(file).trim().to_owned(),
        model,
        stretch: stretch
            .filter(|s: &f32| (0.1..=10.0).contains(s))
            .unwrap_or(1.0),
        id,
    })
}

/// The picture of the character of the choice `id` on the original's choice page (`THUMBNAIL`), `None` when its file
/// names none.
#[must_use]
pub fn thumbnail(vfs: &dyn Vfs, id: &str) -> Option<String> {
    let id = clean_id(id);
    let file = if id.is_empty() { SAM } else { &id };
    let path = VfsPath::new(&format!("{FOLDER}/{file}.nfo")).ok()?;
    let nfo = Nfo::parse(&vfs.read(&path).ok()?).ok()?;
    let named = nfo.get("THUMBNAIL")?.trim();
    (!named.is_empty()).then(|| named.to_owned())
}

/// What is told about the character of the choice `id` (the `.dsc` file next to its `.nfo`); empty without one.
#[must_use]
pub fn story(vfs: &dyn Vfs, id: &str) -> String {
    let id = clean_id(id);
    let file = if id.is_empty() { SAM } else { &id };
    let path = VfsPath::new(&format!("{FOLDER}/{file}.dsc")).ok();
    let bytes = path.and_then(|p| vfs.read(&p).ok()).unwrap_or_default();
    let text = ss2_vfs::decode_text(&bytes)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    text.trim().to_owned()
}

/// Every character there is: Sam first, the others by name.
#[must_use]
pub fn all(vfs: &dyn Vfs) -> Vec<PlayerLook> {
    let files = VfsPath::new(FOLDER).ok().and_then(|d| vfs.list(&d).ok());
    let mut looks: Vec<PlayerLook> = files
        .unwrap_or_default()
        .iter()
        .filter(|e| e.kind == EntryKind::File)
        .filter_map(|e| e.name.strip_suffix(".nfo"))
        // A name that cannot travel would come out as Sam.
        .filter(|id| *id == SAM || !clean_id(id).is_empty())
        .filter_map(|id| find(vfs, id))
        .collect();
    looks.sort_by_key(|l| (!l.id.is_empty(), l.name.to_lowercase()));
    looks
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_vfs::MemoryVfs;

    fn game() -> MemoryVfs {
        let mut vfs = MemoryVfs::new();
        for (file, text) in [
            (
                "SeriousSam.nfo",
                "NAME=\"Serious Sam\"\nMODEL=\"m/sam.mdl\"",
            ),
            (
                "Zed.nfo",
                "NAME=\"Zed\"\nMODEL=\"m/zed.mdl\"\nMODEL_STRETCH=\"0.5\"",
            ),
            ("Bob.nfo", "NAME=\"Bob\"\nMODEL=\"m/bob.mdl\""),
            ("Gone.nfo", "NAME=\"Gone\"\nMODEL=\"m/gone.mdl\""),
            ("Bob.tex", ""),
        ] {
            vfs.insert(&format!("{FOLDER}/{file}"), text.into())
                .unwrap();
        }
        for model in ["sam", "zed", "bob"] {
            vfs.insert(&format!("m/{model}.mdl"), vec![0]).unwrap();
        }
        vfs
    }

    #[test]
    fn sam_comes_first_and_a_character_without_its_model_is_left_out() {
        let looks = all(&game());
        let ids: Vec<&str> = looks.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, ["", "bob", "zed"]);
        assert_eq!(looks[2].stretch, 0.5);
        assert_eq!(looks[1].stretch, 1.0);
        assert!(all(&MemoryVfs::new()).is_empty());
    }

    #[test]
    fn a_character_has_a_story_when_there_is_a_file() {
        let mut vfs = game();
        let text = "\u{feff}Bob's story.\r\nThe end.\r\n";
        vfs.insert(&format!("{FOLDER}/Bob.dsc"), text.into())
            .unwrap();
        assert_eq!(story(&vfs, "bob"), "Bob's story.\nThe end.");
        assert_eq!(story(&vfs, "zed"), "");
    }

    /// T10-169: a story in another language is UTF-16 (the original's text reader takes either byte order) or in an 8-bit code page.
    #[test]
    fn a_story_in_utf16_or_an_8_bit_code_page_reads_with_its_letters() {
        let mut vfs = game();
        let mut bytes = vec![0xFE, 0xFF];
        for unit in "Боб\r\nКонец\r".encode_utf16() {
            bytes.extend(unit.to_be_bytes());
        }
        vfs.insert(&format!("{FOLDER}/Bob.dsc"), bytes).unwrap();
        assert_eq!(story(&vfs, "bob"), "Боб\nКонец");
        // The retail install has files like this one: a Windows-1252 text with no mark.
        vfs.insert(
            &format!("{FOLDER}/Zed.dsc"),
            b"Caf\xE9 \x93Zed\x94".to_vec(),
        )
        .unwrap();
        assert_eq!(story(&vfs, "zed"), "Caf\u{e9} \u{201C}Zed\u{201D}");
    }

    #[test]
    fn a_choice_is_a_file_name_and_nothing_else() {
        assert_eq!(clean_id(" SeriousSam "), "");
        assert_eq!(clean_id("Duke'sSkeleton+Rocket"), "duke'sskeleton+rocket");
        for bad in ["../secret", "a/b", "a\\b", "x.nfo", "caf\u{e9}"] {
            assert_eq!(clean_id(bad), "", "{bad}");
        }
        assert_eq!(clean_id(&"x".repeat(MAX_LOOK_CHARS + 1)), "");
        assert_eq!(find(&game(), "nobody"), None);
    }

    #[test]
    fn a_character_s_picture_is_the_one_its_file_names() {
        let mut vfs = game();

        vfs.insert(
            &format!("{FOLDER}/Pic.nfo"),
            "THUMBNAIL=\"t/pic.tex\"".into(),
        )
        .unwrap();
        assert_eq!(thumbnail(&vfs, "pic").as_deref(), Some("t/pic.tex"));
        assert_eq!(thumbnail(&vfs, "Bob"), None);
    }
}

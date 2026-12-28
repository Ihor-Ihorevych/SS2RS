//! What the install's text files are written in (T10-169): a tool without a window, data-gated and doing nothing unless asked.
//!
//! `SS2_LANG_SCAN=1 SS2_DATA_DIR=<install> cargo test -p ss2-vfs --test languages -- --nocapture` reads every text-like file of
//! the install (the base tree and the language folders), says how each is stored (`ss2_vfs::sniff_text`), and prints by extension
//! and by folder how many are stored each way, which files are not UTF-8 or have a mark of another kind, which characters beyond
//! ASCII they use, and which of them the engine cannot show (above U+050F, `wchIsPrint`). The test fails only when a text turns
//! out to hold a replacement character after reading.

use std::collections::BTreeMap;

use ss2_vfs::{EntryKind, TextEncoding, Vfs, VfsPath, decode_text, mount_install, sniff_text};

const EXTENSIONS: [&str; 10] = [
    "dsc", "crt", "srt", "nfo", "ini", "txt", "tbl", "mod", "lst", "preload",
];

fn walk(vfs: &dyn Vfs, dir: &VfsPath, out: &mut Vec<VfsPath>) {
    let Ok(entries) = vfs.list(dir) else { return };
    for entry in entries {
        let Ok(path) = dir.join(&entry.name) else {
            continue;
        };
        match entry.kind {
            EntryKind::Dir => walk(vfs, &path, out),
            EntryKind::File => {
                if entry
                    .name
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| EXTENSIONS.contains(&ext))
                {
                    out.push(path);
                }
            }
        }
    }
}

#[test]
fn what_the_text_files_are_written_in() {
    let dir = ss2_testkit::require_game_data!();
    if std::env::var("SS2_LANG_SCAN").is_err() {
        eprintln!("SKIPPED: set SS2_LANG_SCAN=1 to scan the install's text files");
        return;
    }
    let vfs = mount_install(&dir).unwrap();
    let mut files = Vec::new();
    walk(&vfs, &VfsPath::root(), &mut files);
    println!("{} text-like files", files.len());

    let mut by_kind: BTreeMap<(String, String, String), usize> = BTreeMap::new();
    let mut chars: BTreeMap<String, BTreeMap<char, usize>> = BTreeMap::new();
    let mut odd = Vec::new();
    let mut replaced = Vec::new();
    for path in &files {
        let Ok(bytes) = vfs.read(path) else { continue };
        let (encoding, _) = sniff_text(&bytes);
        let text = decode_text(&bytes);
        let name = path.as_str();
        let ext = name.rsplit_once('.').map_or("", |(_, e)| e).to_owned();
        let folder = if name.starts_with("content/serioussam2/locales/")
            || name.to_ascii_lowercase().contains("/locales/")
        {
            name.to_ascii_lowercase()
                .split("/locales/")
                .nth(1)
                .and_then(|rest| rest.split('/').next())
                .map_or_else(|| "locales".to_owned(), |l| format!("locales/{l}"))
        } else {
            "base".to_owned()
        };
        *by_kind
            .entry((folder.clone(), ext.clone(), format!("{encoding:?}")))
            .or_default() += 1;
        if !matches!(encoding, TextEncoding::Utf8 | TextEncoding::Utf8Marked) {
            odd.push(format!("{name}: {encoding:?}"));
        }
        // A replacement character in a text that is not UTF-8 is ours; one that is UTF-8 was in the file (the font list has one).
        if text.contains('\u{FFFD}')
            && !matches!(encoding, TextEncoding::Utf8 | TextEncoding::Utf8Marked)
        {
            replaced.push(name.to_owned());
        }
        for c in text.chars().filter(|c| !c.is_ascii()) {
            *chars
                .entry(format!("{folder} .{ext}"))
                .or_default()
                .entry(c)
                .or_default() += 1;
        }
    }
    println!("\nhow the files are stored (folder, extension, kind: files)");
    for ((folder, ext, kind), n) in &by_kind {
        println!("  {folder:<14} .{ext:<8} {kind:<11} {n}");
    }
    println!("\nfiles that are not UTF-8:");
    for line in &odd {
        println!("  {line}");
    }
    println!(
        "\ncharacters beyond ASCII, by folder and extension (U+0510 and up the engine cannot show):"
    );
    for (place, set) in &chars {
        let line: String = set
            .iter()
            .map(|(c, n)| {
                let mark = if u32::from(*c) >= 0x510 { "!" } else { "" };
                format!("{c}{mark}x{n} ")
            })
            .collect();
        println!("  {place}: {line}");
    }
    if let Ok(wanted) = std::env::var("SS2_LANG_SHOW") {
        for path in files.iter().filter(|p| p.as_str().contains(&wanted)) {
            let text = decode_text(&vfs.read(path).unwrap());
            println!(
                "\n== {} ({} characters)\n{}",
                path.as_str(),
                text.chars().count(),
                text.chars().take(1500).collect::<String>().escape_debug()
            );
        }
    }
    assert!(
        replaced.is_empty(),
        "texts with a replacement character: {replaced:?}"
    );
}

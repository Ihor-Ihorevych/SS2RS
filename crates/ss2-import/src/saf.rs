//! The text that Android's Java helper (`crates/ss2-android/java/.../Importer.java`) answers with, and how to read it.
//!
//! The helper catches every exception and replies in plain text so that the JNI side stays thin. The format lives here, in
//! platform-independent code, so that it is unit-tested on a PC with the exact strings the Java side writes.
//!
//! - **Pick state** (`pollPick`): `idle`, `waiting`, `picked<TAB><tree uri>`, `cancelled`, `error<TAB><message>`.
//! - **Root info** (`rootInfo`): `ok<TAB><root id><TAB><name>` or `err<TAB><message>` (fields escaped).
//! - **Listing** (`list`): `ok` and a line per child `id<TAB>name<TAB>dir<TAB>size`, or `err` and a line with the message. `dir` is
//!   `1` or `0`, `size` is `-1` when unknown. In ids and names a backslash, tab, new line and carriage return are written
//!   `\\`, `\t`, `\n`, `\r`.

use crate::tree::SourceEntry;

/// What the picker answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickAnswer {
    /// Nothing was asked.
    Idle,
    /// The system's screen is open.
    Waiting,
    /// A folder (a tree URI) was chosen.
    Picked(String),
    /// The player left without choosing.
    Cancelled,
    /// It failed.
    Failed(String),
}

/// Read what `pollPick` answered. Anything unknown is a failure that says so (a newer helper must not hang the screen).
pub fn parse_pick(text: &str) -> PickAnswer {
    let (head, rest) = text.split_once('\t').unwrap_or((text, ""));
    match head {
        "idle" => PickAnswer::Idle,
        "waiting" => PickAnswer::Waiting,
        "cancelled" => PickAnswer::Cancelled,
        "picked" if !rest.is_empty() => PickAnswer::Picked(rest.to_owned()),
        "picked" => PickAnswer::Failed("the picker gave an empty folder".into()),
        "error" => PickAnswer::Failed(if rest.is_empty() {
            "unknown error".into()
        } else {
            rest.to_owned()
        }),
        other => PickAnswer::Failed(format!("unexpected picker state \"{other}\"")),
    }
}

/// Undo the helper's escaping. A backslash followed by anything else is kept as it is.
pub fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// The root of a tree: its document id and its name.
///
/// # Errors
/// The helper's message when it answered `err`, or a note that the answer was malformed.
pub fn parse_root(text: &str) -> Result<(String, String), String> {
    let mut parts = text.splitn(3, '\t');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("ok"), Some(id), Some(name)) if !id.is_empty() => Ok((unescape(id), unescape(name))),
        (Some("err"), message, _) => Err(message.unwrap_or("unknown error").to_owned()),
        _ => Err(format!(
            "unexpected answer from the folder helper: {}",
            text.chars().take(80).collect::<String>()
        )),
    }
}

/// The entries of a folder.
///
/// # Errors
/// The helper's message when it answered `err`, or a note that the answer was malformed. A single bad row does not fail the whole
/// folder: it is a gap in the list ([`SourceEntry::unread`]), as is the row without a name with which the helper says that the
/// folder has something it could not read.
pub fn parse_listing(text: &str) -> Result<Vec<SourceEntry>, String> {
    let (head, body) = text.split_once('\n').unwrap_or((text, ""));
    match head {
        "ok" => {}
        "err" => return Err(body.lines().next().unwrap_or("unknown error").to_owned()),
        other => {
            return Err(format!(
                "unexpected answer from the folder helper: {}",
                other.chars().take(80).collect::<String>()
            ));
        }
    }
    let mut out = Vec::new();
    for line in body.lines().filter(|l| !l.is_empty()) {
        let mut f = line.split('\t');
        let (Some(id), Some(name), Some(dir), Some(size)) =
            (f.next(), f.next(), f.next(), f.next())
        else {
            out.push(SourceEntry::unread());
            continue;
        };
        if id.is_empty() || name.is_empty() {
            out.push(SourceEntry::unread());
            continue;
        }
        let is_dir = dir == "1";
        out.push(SourceEntry {
            id: unescape(id),
            name: unescape(name),
            is_dir,
            size: if is_dir {
                None
            } else {
                size.parse::<i64>().ok().and_then(|s| u64::try_from(s).ok())
            },
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pick_states() {
        assert_eq!(parse_pick("idle"), PickAnswer::Idle);
        assert_eq!(parse_pick("waiting"), PickAnswer::Waiting);
        assert_eq!(parse_pick("cancelled"), PickAnswer::Cancelled);
        assert_eq!(
            parse_pick(
                "picked\tcontent://com.android.externalstorage.documents/tree/primary%3AGames"
            ),
            PickAnswer::Picked(
                "content://com.android.externalstorage.documents/tree/primary%3AGames".into()
            )
        );
        assert_eq!(
            parse_pick("error\tSecurityException: no"),
            PickAnswer::Failed("SecurityException: no".into())
        );
        assert!(matches!(parse_pick("picked"), PickAnswer::Failed(_)));
        assert!(matches!(parse_pick("error"), PickAnswer::Failed(m) if m == "unknown error"));
        assert!(matches!(parse_pick("what"), PickAnswer::Failed(m) if m.contains("what")));
        assert!(matches!(parse_pick(""), PickAnswer::Failed(_)));
    }

    #[test]
    fn escaping_round_trips_what_the_helper_writes() {
        assert_eq!(unescape("a\\tb\\nc\\\\d\\re"), "a\tb\nc\\d\re");
        assert_eq!(unescape("plain"), "plain");
        assert_eq!(unescape("odd\\x"), "odd\\x");
        assert_eq!(unescape("end\\"), "end\\");
        // A real document id has a colon and slashes and nothing to unescape.
        assert_eq!(
            unescape("primary:Games/Serious Sam 2"),
            "primary:Games/Serious Sam 2"
        );
    }

    #[test]
    fn the_root_answer() {
        assert_eq!(
            parse_root("ok\tprimary:Games/Serious Sam 2\tSerious Sam 2"),
            Ok(("primary:Games/Serious Sam 2".into(), "Serious Sam 2".into()))
        );
        assert_eq!(
            parse_root("err\tSecurityException: gone"),
            Err("SecurityException: gone".into())
        );
        assert!(parse_root("ok\t\tname").is_err());
        assert!(parse_root("garbage").is_err());
    }

    #[test]
    fn a_listing_is_read_with_sizes_folders_and_odd_names() {
        let text = "ok\nprimary:Games/All_PC_01.gro\tAll_PC_01.gro\t0\t59000000\n\
                    primary:Games/Bin\tBin\t1\t-1\n\
                    primary:Games/a\\tb\tweird\\tname.gro\t0\t-1\n\
                    primary:Games/x\tx.gro\t0\t0\n";
        let entries = parse_listing(text).unwrap();
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].size, Some(59_000_000));
        assert!(!entries[0].is_dir);
        assert!(entries[1].is_dir && entries[1].size.is_none());
        assert_eq!(entries[2].id, "primary:Games/a\tb");
        assert_eq!(entries[2].name, "weird\tname.gro");
        assert_eq!(entries[2].size, None, "an unknown size stays unknown");
        assert_eq!(entries[3].size, Some(0));
    }

    #[test]
    fn a_listing_error_and_a_damaged_row() {
        assert_eq!(
            parse_listing("err\nthe folder could not be listed"),
            Err("the folder could not be listed".into())
        );
        assert!(parse_listing("nonsense").is_err());
        // A row that cannot be read is no reason to refuse the folder, but it is told: something is there that is not known.
        for bad in ["short row", "\t\t0\t-1", "id\t\t0\t5", "\tname\t0\t5"] {
            let entries = parse_listing(&format!("ok\ngood\tg.gro\t0\t5\n{bad}\n\n")).unwrap();
            assert_eq!(entries.len(), 2, "{bad}");
            assert_eq!(entries[0].name, "g.gro");
            assert_eq!(entries[1], SourceEntry::unread(), "{bad}");
        }
        assert_eq!(parse_listing("ok\n").unwrap(), Vec::new());
        assert_eq!(parse_listing("ok").unwrap(), Vec::new());
    }
}

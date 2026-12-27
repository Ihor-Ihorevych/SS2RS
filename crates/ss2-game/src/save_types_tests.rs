//! What a save of a released game holds must stay readable (roadmap T08-129). A save is written by field and variant names
//! (`docs/SAVES.md`), and the committed saves are of the test room, which has no enemies, items or doors. So this looks at the
//! types themselves: `testdata/saves/types.txt` lists every field and variant of every type that can be saved, as the released
//! games had them. One that is renamed, removed or of another type now would refuse or misread the saves of players.
//!
//! The list is taken from the sources, so it also has a few types that never get into a save. It is all names of our own code.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::left_out::sources;

/// `(line of types.txt, why the saves that have it still load)`: what was changed on purpose.
const CHANGED: &[(&str, &str)] = &[
    (
        "RideCamera.above: &'static [(f32, f32)]",
        "T13-003d: the same list of pairs, now one that is also read from the game's file",
    ),
    (
        "RideCamera.behind: &'static [(f32, f32)]",
        "T13-003d: the same list of pairs, now one that is also read from the game's file",
    ),
];

const WHAT_TO_DO: &str = "Saves of a released game hold these, and this build does not read them any more. Read \"When you \
change a saved type\" in docs/SAVES.md: a renamed field or variant needs `#[serde(alias = \"old name\")]`; a changed type \
or a removal needs a new field beside the old one, or `FORMAT` raised. A change that old saves survive (a type that is never \
saved, one with another name and the same fields) goes into CHANGED in save_types_tests.rs with the reason.";

fn list_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/saves/types.txt")
}

/// `text` without its comments. What is inside quotes stays.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let mut quoted = false;
        let mut end = line.len();
        let bytes = line.as_bytes();
        for (i, b) in bytes.iter().enumerate() {
            match b {
                b'"' if i == 0 || (bytes[i - 1] != b'\\' && bytes[i - 1] != b'\'') => {
                    quoted = !quoted;
                }
                b'/' if !quoted && bytes.get(i + 1) == Some(&b'/') => {
                    end = i;
                    break;
                }
                _ => {}
            }
        }
        out.push_str(&line[..end]);
        out.push('\n');
    }
    out
}

/// How long the bracketed part at the start of `text` is, both brackets included.
fn bracketed(text: &str) -> usize {
    let mut depth = 0_usize;
    for (i, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    text.len()
}

/// The parts of `text` between the commas that are in no bracket.
fn parts(text: &str) -> Vec<&str> {
    let (mut depth, mut from, mut out) = (0_i32, 0, Vec::new());
    let mut before = ' ';
    for (i, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '>' if before != '-' => depth -= 1,
            ',' if depth == 0 => {
                out.push(text[from..i].trim());
                from = i + 1;
            }
            _ => {}
        }
        before = c;
    }
    out.push(text[from..].trim());
    out.retain(|part| !part.is_empty());
    out
}

/// The attributes before an item, and the item.
fn attributes(mut text: &str) -> (Vec<&str>, &str) {
    let mut found = Vec::new();
    text = text.trim_start();
    while text.starts_with("#[") {
        let end = 1 + bracketed(&text[1..]);
        found.push(&text[..end]);
        text = text[end..].trim_start();
    }
    (found, text)
}

fn without_visibility(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("pub") else {
        return text;
    };
    let rest = rest.trim_start();
    if rest.starts_with('(') {
        rest[bracketed(rest)..].trim_start()
    } else {
        rest
    }
}

/// A type as it is written, without spaces and module paths.
fn type_name(text: &str) -> String {
    let packed: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    let mut word = String::new();
    let mut chars = packed.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
        } else if c == ':' && chars.peek() == Some(&':') {
            chars.next();
            word.clear();
        } else {
            out.push_str(&word);
            word.clear();
            out.push(c);
        }
    }
    out + &word
}

/// The names a member is read by: its own (or the one it is renamed to) and its aliases; none when it is not saved.
fn names(own: &str, attributes: &[&str]) -> Vec<String> {
    let mut names = vec![own.trim_start_matches("r#").to_owned()];
    for text in attributes.iter().filter(|a| a.starts_with("#[serde(")) {
        let inner = text
            .trim_start_matches("#[serde(")
            .trim_end_matches(']')
            .trim_end_matches(')');
        for part in parts(inner) {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            let value = value.trim().trim_matches('"').to_owned();
            match key.trim() {
                "skip" | "skip_serializing" => return Vec::new(),
                "rename" => names[0] = value,
                "alias" => names.push(value),
                _ => {}
            }
        }
    }
    names
}

/// Every field and variant of the types in `text` that derive `Serialize`, one line each.
fn saved_members(text: &str, out: &mut BTreeSet<String>) {
    let text = without_comments(text);
    let mut rest = text.as_str();
    while let Some(at) = rest.find("#[derive(") {
        rest = &rest[at..];
        let (attributes_before, item) = attributes(rest);
        let encoded = attributes_before.iter().any(|a| {
            a.starts_with("#[derive(")
                && a.split(|c: char| !c.is_alphanumeric())
                    .any(|word| word == "Serialize")
        });
        rest = item;
        let item = without_visibility(item);
        let (is_enum, named) = match (item.strip_prefix("struct "), item.strip_prefix("enum ")) {
            (Some(named), _) => (false, named),
            (_, Some(named)) => (true, named),
            _ => continue,
        };
        // A type made by a macro has no name here.
        if !encoded || named.starts_with('$') {
            continue;
        }
        let end = named
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(named.len());
        let name = &named[..end];
        // How the whole type is written, where that is not the usual way.
        for how in ["transparent", "rename_all", "into", "tag", "untagged"] {
            let set = attributes_before.iter().any(|a| {
                a.starts_with("#[serde(")
                    && a.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                        .any(|word| word == how)
            });
            if set {
                out.insert(format!("{name} is {how}"));
            }
        }
        let after = &named[end..];
        let Some(open) = after.find(['{', '(', ';']) else {
            continue;
        };
        let body = &after[open..];
        if is_enum {
            for variant in parts(inside(body)) {
                let (marks, variant) = attributes(variant);
                let end = variant
                    .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .unwrap_or(variant.len());
                for own in names(&variant[..end], &marks) {
                    members(&format!("{name}::{own}"), variant[end..].trim(), out);
                }
            }
        } else {
            members(name, body, out);
        }
    }
}

fn inside(body: &str) -> &str {
    let end = bracketed(body);
    &body[1..end.max(2) - 1]
}

/// The members of the struct or variant `owner`, whose `body` begins with its bracket, if it has one.
fn members(owner: &str, body: &str, out: &mut BTreeSet<String>) {
    if body.starts_with('{') {
        out.insert(owner.to_owned());
        for field in parts(inside(body)) {
            let (marks, field) = attributes(field);
            let Some((own, kind)) = without_visibility(field).split_once(':') else {
                continue;
            };
            for own in names(own.trim(), &marks) {
                out.insert(format!("{owner}.{own}: {}", type_name(kind.trim())));
            }
        }
    } else if body.starts_with('(') {
        let kinds: Vec<_> = parts(inside(body))
            .iter()
            .map(|part| type_name(without_visibility(attributes(part).1)))
            .collect();
        out.insert(format!("{owner}({})", kinds.join(", ")));
    } else {
        out.insert(owner.to_owned());
    }
}

/// The members of every type of the crates a save is made of.
fn now() -> BTreeSet<String> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for krate in [
        "ss2-core",
        "ss2-game",
        "ss2-physics",
        "ss2-sim",
        "ss2-world",
    ] {
        sources(&crates.join(krate).join("src"), &mut files);
    }
    let mut out = BTreeSet::new();
    for file in files {
        saved_members(&std::fs::read_to_string(&file).expect("a source"), &mut out);
    }
    out
}

/// When a version is released, `SS2_BLESS_SAVE_TYPES=1 cargo test -p ss2-game --lib save_types` adds what is new to the list.
#[test]
fn everything_a_released_game_saved_can_still_be_read() {
    let now = now();
    assert!(now.len() > 1500, "only {} found", now.len());
    let text = std::fs::read_to_string(list_path()).unwrap_or_default();
    let mut lines = text.lines();
    let version = lines.next().unwrap_or("").to_owned();
    let released: BTreeSet<String> = lines.map(str::to_owned).collect();
    let meant = |line: &str| CHANGED.iter().any(|(changed, _)| *changed == line);
    let lost: Vec<_> = released
        .difference(&now)
        .filter(|line| !meant(line))
        .collect();
    assert!(lost.is_empty(), "{lost:#?}\n{WHAT_TO_DO}");
    let this = env!("CARGO_PKG_VERSION");
    if std::env::var_os("SS2_BLESS_SAVE_TYPES").is_some() {
        let all: Vec<_> = released
            .union(&now)
            .filter(|line| !meant(line))
            .cloned()
            .collect();
        std::fs::write(list_path(), format!("{this}\n{}\n", all.join("\n"))).expect("written");
        return;
    }
    assert_eq!(
        version, this,
        "a new version: put what it saves on the list with SS2_BLESS_SAVE_TYPES=1 (docs/RELEASING.md)"
    );
    assert!(
        CHANGED.iter().all(|(_, why)| why.len() > 8),
        "every one says why"
    );
}

#[test]
fn the_sources_are_read_as_they_are_meant() {
    let mut out = BTreeSet::new();
    saved_members(
        r#"
/// Not `#[derive(Serialize)]` here, { nor this bracket.
#[derive(Clone, Debug)]
struct NotSaved { a: u8 }

#[derive(Clone, serde::Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Enemy<T> where T: Copy {
    /// Its place, in metres (x, y, z).
    pub position: ss2_core::math::Vec3, // {
    #[serde(alias = "hitpoints", default = "full")]
    pub(super) health: f32,
    #[serde(skip)]
    drawn: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    held: Option<(EntityId, [f32; 3])>,
    by_seat: BTreeMap<u8, Vec<crate::play::Seat>>,
    r#type: T,
}
#[derive(Serialize)]
#[serde(transparent)]
pub struct Id(pub u32);
#[derive(Serialize)]
struct Nothing;
#[derive(Deserialize, Serialize)]
enum State {
    #[default]
    Idle,
    #[serde(rename = "Run")]
    Running { to: Vec3, since: f64 },
    Dead(u32, Cause),
}
"#,
        &mut out,
    );
    let wanted = [
        "Enemy",
        "Enemy.by_seat: BTreeMap<u8, Vec<Seat>>",
        "Enemy.health: f32",
        "Enemy.held: Option<(EntityId, [f32; 3])>",
        "Enemy.hitpoints: f32",
        "Enemy.position: Vec3",
        "Enemy.type: T",
        "Id is transparent",
        "Id(u32)",
        "Nothing",
        "State::Dead(u32, Cause)",
        "State::Idle",
        "State::Run",
        "State::Run.since: f64",
        "State::Run.to: Vec3",
    ];
    assert_eq!(out.iter().map(String::as_str).collect::<Vec<_>>(), wanted);
}

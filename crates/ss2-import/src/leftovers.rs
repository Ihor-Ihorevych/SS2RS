//! What an older copy holds that the new source does not (T03-150): taken away after a re-import that finished and was checked.
//!
//! A copy is only ever added to: the archives, language files and mods the source has are copied, and nothing of an older copy is touched. So after a
//! second import from another edition (or from the same game with a patch added, or a mod taken out), the copy holds both: the old patch beside
//! the new one, a language file of the other edition, a mod that was uninstalled. The engine loads all of it. This module finds those files and
//! takes them away, so that the copy holds what the source holds.
//!
//! **This deletes files on the player's device**, so it is strict, and every refusal below is a case where nothing at all is taken away:
//!
//! - **Only what the import manages**, by the same rules that pick what to copy: a `.gro` archive directly in the folder, a loose language file
//!   ([`ss2_vfs::is_language_path`]) and a file of a mod ([`ss2_vfs::is_mod_path`]: `Content/<id>.mod`, `Content/<id>.nfo`, and the `.gro` archives and
//!   `ReplaceHistory.txt` directly in `Content/<id>/`). Anything else in the folder, whatever it is called (saves, profiles, settings, logs, a loose
//!   picture, a file this import does not know), stays. A mod's folder goes too when it is empty after that, and a language folder likewise.
//! - **Only inside the folder** ([`DestTree::list_files`] looks in the places an import writes to and nowhere else, and neither lists nor follows
//!   a link; [`crate::fs::FsDest`] refuses a path with a link on the way).
//! - **Only after the new copy is whole and was checked**: [`clean_up`] is for the app to call once the copy passed the install check. A copy
//!   that was stopped, failed or was cancelled has no [`CopyReport`], so there is nothing to call it with; a copy that went on from an earlier
//!   try, which left an unfinished piece or the mark of one ([`CopyReport::clean_start`]), takes nothing away this time; and every file of the plan
//!   must be there at its size. A mod that failed or did not fit also stops it.
//! - **Never from a source that looks incomplete**: a folder that could not be listed, a limit of the walk reached ([`crate::plan::Judged::complete`]),
//!   a base archive of the copy (one that is no patch) that the source does not have, or a source whose newest patch is older than the copy's: that
//!   is a copy of the game that was cut short, or an older one, and the player loses nothing by it.
//! - **Only what the source can speak for**: language files go only when the source has the folder `Content/SeriousSam2`, mods only when it has
//!   `Content`. A mod the source has an entry for that was not copied (it needs program code, say) keeps the files of the older copy.
//!
//! **If the source is another folder than last time** (only a mod's folder, a trimmed one, another edition) the same rules decide, on what the source
//! holds: a source that holds a whole game and fewer mods than the copy takes the other mods away (the copy mirrors the source: an uninstalled mod is gone);
//! a source that lacks a base archive or is older than the copy takes nothing. The page shows both patch levels, and a stop before the end loses nothing.

use std::collections::BTreeSet;

use crate::copy::CopyReport;
use crate::patch;
use crate::plan::{LeftReason, Plan, is_gro, safe_path};
use crate::tree::DestTree;

/// Why nothing was taken away.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    /// An earlier try had left an unfinished copy or piece: this copy was gone on with, not made whole in one go.
    EarlierTry,
    /// A mod could not be copied (a file failed, or it did not fit): the copy is not what the source holds.
    ModNotCopied,
    /// A file of the plan is not in the folder at its size (the name).
    NotWhole(String),
    /// The source could not be listed in full, or has more than the walk looks at.
    SourceIncomplete,
    /// The copy has a base archive (one that is no patch) that the source does not have (the name).
    SourceLacks(String),
    /// The source's newest patch is older than the copy's.
    SourceOlder,
    /// The folder of the copy could not be listed in full.
    CannotList,
}

impl Kept {
    /// The reason in a few words, for the log.
    pub fn text(&self) -> String {
        match self {
            Self::EarlierTry => "an earlier try left an unfinished copy".into(),
            Self::ModNotCopied => "a mod could not be copied".into(),
            Self::NotWhole(name) => format!("{name} is not in the copy at its size"),
            Self::SourceIncomplete => "the source could not be listed in full".into(),
            Self::SourceLacks(name) => {
                format!("the source does not have {name}, which the copy has")
            }
            Self::SourceOlder => "the source has an older patch than the copy".into(),
            Self::CannotList => "the copy's folder could not be listed in full".into(),
        }
    }
}

/// What [`clean_up`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cleanup {
    /// These files (paths below the folder, in name order) were taken away; none when the copy had nothing the source lacks.
    Removed(Vec<String>),
    /// Nothing was taken away, for this reason.
    Kept(Kept),
}

/// What a file of the folder is to the import.
enum Kind {
    /// A `.gro` archive directly in the folder.
    Archive,
    /// A loose language file.
    Language,
    /// A file of the mod with this id (lower case).
    Mod(String),
}

/// What the import takes `name` (a path below the folder) for; `None` for everything it does not manage.
fn kind(name: &str) -> Option<Kind> {
    if !safe_path(name) {
        return None;
    }
    if !name.contains('/') {
        return is_gro(name).then_some(Kind::Archive);
    }
    if ss2_vfs::is_mod_path(name) {
        let lower = name.to_lowercase();
        let parts: Vec<&str> = lower.split('/').collect();
        let id = match parts[..] {
            [_, file] => file
                .strip_suffix(".mod")
                .or_else(|| file.strip_suffix(".nfo"))?,
            [_, id, _] => id,
            _ => return None,
        };
        return Some(Kind::Mod(id.to_owned()));
    }
    ss2_vfs::is_language_path(name).then_some(Kind::Language)
}

/// The names (lower case) of everything the plan copies.
fn wanted(plan: &Plan) -> BTreeSet<String> {
    plan.files
        .iter()
        .chain(plan.mods.iter().flat_map(|m| &m.files))
        .map(|f| f.name.to_lowercase())
        .collect()
}

/// The files of the copy in `dest` that the source of `plan` does not have, and that [`clean_up`] would take away if nothing else spoke against it. The
/// part of the rules that needs only the plan and the folder, so that a page can say before the copy that something will go.
///
/// # Errors
/// Why nothing would be taken away.
pub fn find(plan: &Plan, dest: &dyn DestTree) -> Result<Vec<String>, Kept> {
    let judged = &plan.judged;
    if !judged.complete || !judged.archives {
        return Err(Kept::SourceIncomplete);
    }
    let present = dest.list_files().ok_or(Kept::CannotList)?;
    let wanted = wanted(plan);
    // The archives first: a copy whose base archive the source lacks, or that is newer than the source, is not replaced by it.
    let archives: Vec<&str> = present
        .iter()
        .map(String::as_str)
        .filter(|n| matches!(kind(n), Some(Kind::Archive)))
        .collect();
    if let Some(lacking) = archives
        .iter()
        .find(|n| patch::newest([**n]).is_none() && !wanted.contains(&n.to_lowercase()))
    {
        return Err(Kept::SourceLacks((*lacking).to_owned()));
    }
    if patch::is_older(
        patch::of_plan(plan).as_ref(),
        patch::newest(archives.iter().copied()).as_ref(),
    ) {
        return Err(Kept::SourceOlder);
    }
    let planned: BTreeSet<String> = plan.mods.iter().map(|m| m.id.to_lowercase()).collect();
    let mut found: Vec<String> = present
        .into_iter()
        .filter(|name| !wanted.contains(&name.to_lowercase()))
        .filter(|name| match kind(name) {
            Some(Kind::Archive) => true,
            Some(Kind::Language) => judged.languages,
            // A mod the source does not have at all goes whole; a mod it has goes only as far as the plan, and a mod it has but did not copy
            // keeps what it had.
            Some(Kind::Mod(id)) => {
                judged.mods && (!judged.mod_ids.contains(&id) || planned.contains(&id))
            }
            None => false,
        })
        .collect();
    found.sort();
    Ok(found)
}

/// Take away what the older copy in `dest` holds that the new source does not: see the module for the rules and every case where nothing goes.
///
/// Call it **only when the copy of `plan` finished (`report` is its report) and the folder passed the install check**, and not for a folder the
/// player pointed the app at; the file system is not asked about that, the caller is.
pub fn clean_up(plan: &Plan, report: &CopyReport, dest: &dyn DestTree) -> Cleanup {
    if !report.clean_start {
        return Cleanup::Kept(Kept::EarlierTry);
    }
    if report
        .mods_left
        .iter()
        .any(|m| matches!(m.reason, LeftReason::Failed(_) | LeftReason::NotEnoughSpace))
    {
        return Cleanup::Kept(Kept::ModNotCopied);
    }
    for file in plan
        .files
        .iter()
        .chain(plan.mods.iter().flat_map(|m| &m.files))
    {
        let there = dest.len(&file.name);
        if there.is_none() || file.size.is_some_and(|size| there != Some(size)) {
            return Cleanup::Kept(Kept::NotWhole(file.name.clone()));
        }
    }
    let found = match find(plan, dest) {
        Ok(found) => found,
        Err(why) => return Cleanup::Kept(why),
    };
    for name in &found {
        dest.remove(name);
    }
    // The folders that are empty now: a mod's, and the language folders below `Content/SeriousSam2`, deepest first. A folder with anything left in it stays.
    let [content, game] = ss2_vfs::LANGUAGE_ROOT;
    let mut folders: BTreeSet<String> = BTreeSet::new();
    for name in &found {
        let mut path = name.as_str();
        while let Some((parent, _)) = path.rsplit_once('/') {
            let is_root = parent.eq_ignore_ascii_case(content)
                || parent.eq_ignore_ascii_case(&format!("{content}/{game}"));
            if is_root {
                break;
            }
            folders.insert(parent.to_owned());
            path = parent;
        }
    }
    let mut folders: Vec<String> = folders.into_iter().collect();
    folders.sort_by_key(|f| std::cmp::Reverse(f.matches('/').count()));
    for folder in folders {
        dest.remove_folder(&folder);
    }
    Cleanup::Removed(found)
}

#[cfg(test)]
#[path = "leftovers_tests.rs"]
mod tests;

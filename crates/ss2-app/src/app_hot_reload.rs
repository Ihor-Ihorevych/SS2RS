//! T02-011b: the developer mode (`--hot-reload`, off by default) in which loose files of the install's `Content`
//! folder, a mod's included, are served over the archives and read again when they change.
//!
//! Read again while the game runs: sounds the level has asked for, and the timings of the weapons already used
//! (from their `.ep`, `.mdl` and `.ans` files: recoil, reload, charge, spin and animation lengths; not damage or
//! ammunition, which are not read from the files; not in a co-op game). Anything else (textures, models as drawn,
//! levels, enemies) is as it was loaded; loading a level again reads it from the loose files.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use ss2_game::weapon_data::WeaponDataCache;
use ss2_vfs::{LayeredVfs, LooseContent, Vfs, VfsPath};

use crate::game_sound::AppAudio;

/// The argument that switches the mode on.
const FLAG: &str = "--hot-reload";
/// How often the files are looked at, seconds.
const PERIOD: f32 = 1.0;

static ON: AtomicBool = AtomicBool::new(false);

/// Take [`FLAG`] out of the command line and remember it.
pub(crate) fn take_argument(args: Vec<String>) -> Vec<String> {
    let (args, on) = split_argument(args);
    if on {
        ON.store(true, Ordering::Relaxed);
    }
    args
}

/// The command line without [`FLAG`], and whether it was there.
fn split_argument(mut args: Vec<String>) -> (Vec<String>, bool) {
    let count = args.len();
    args.retain(|a| a != FLAG);
    let on = args.len() != count;
    (args, on)
}

/// Whether the player started the program with the mode on.
pub(crate) fn enabled() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Mount the loose files of the install in `dir` over `vfs` when `on`; without it, nothing is touched.
pub(crate) fn mount(dir: &Path, vfs: &mut LayeredVfs, on: bool) -> Option<LooseContent> {
    if !on {
        return None;
    }
    match LooseContent::new(dir) {
        Ok(loose) => {
            tracing::info!("hot reload: loose files of Content are served and watched");
            vfs.mount("loose files", loose.clone());
            Some(loose)
        }
        Err(e) => {
            tracing::warn!("hot reload is off: {e}");
            None
        }
    }
}

/// Whether a changed file is one the weapons' timings are read from.
fn is_weapon_data(path: &VfsPath) -> bool {
    [".ep", ".mdl", ".ans"]
        .iter()
        .any(|e| path.as_str().ends_with(e))
}

/// The developer mode's clock: looks at the files once a second.
#[derive(Debug, Default)]
pub(crate) struct Watch {
    wait: f32,
}

impl Watch {
    /// Read again what has changed. `weapons` is the cache of the level being played and where it reads from; leave
    /// it out in a co-op game.
    pub(crate) fn tick(
        &mut self,
        dt: f32,
        loose: &LooseContent,
        sound: &AppAudio,
        weapons: Option<(&mut WeaponDataCache, &dyn Vfs)>,
    ) {
        self.wait -= dt;
        if self.wait > 0.0 {
            return;
        }
        self.wait = PERIOD;
        let changed = loose.changes();
        for path in &changed {
            let sound = sound.reload_sound(path);
            tracing::info!(file = %path, sound, "hot reload: changed");
        }
        if changed.iter().any(is_weapon_data)
            && let Some((cache, vfs)) = weapons
        {
            cache.reload(vfs);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flag_is_taken_out_and_without_it_nothing_is_mounted() {
        let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let (rest, on) = split_argument(args(&["--level", "m01"]));
        assert!(!on);
        assert_eq!(rest, ["--level", "m01"]);
        assert_eq!(
            split_argument(args(&[FLAG, "--listen"])),
            (args(&["--listen"]), true)
        );
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Content")).unwrap();
        let mut vfs = LayeredVfs::new();
        assert!(mount(dir.path(), &mut vfs, false).is_none());
        assert!(vfs.layer_names().is_empty());
        assert!(mount(dir.path(), &mut vfs, true).is_some());
        assert_eq!(vfs.layer_names(), ["loose files"]);
    }

    #[test]
    fn weapons_are_read_again_for_their_own_files_only() {
        let path = |p: &str| VfsPath::new(p).unwrap();
        assert!(is_weapon_data(&path("content/a/Colt.ep")));
        assert!(!is_weapon_data(&path("content/a/shot.wav")));
    }
}

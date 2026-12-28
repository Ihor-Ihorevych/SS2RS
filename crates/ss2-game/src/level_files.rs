//! The files many steps of a level's load ask for, read once for the load (T02-048, [`ss2_core::crew::once`]): a kind of
//! enemy is asked for its speed, its attacks, its corpse, its body, its score and more, each by a reader of its own
//! that opens the same parameter file. Outside a load every reader reads for itself, as it always did.

use std::sync::Arc;

use ss2_core::crew::once;
use ss2_format_ans::AnimSet;
use ss2_format_ep::EntityParams;
use ss2_vfs::{Vfs, VfsPath};

/// The parameter file (`.ep`) at `path`, which may name a model of a character's own beside it
/// ([`crate::model_clips::own_model_params`]).
///
/// # Errors
/// Why it cannot be read, without its name.
pub(crate) fn params(vfs: &dyn Vfs, path: &str) -> Result<Arc<EntityParams>, String> {
    let path = VfsPath::new(crate::model_clips::params_file(path)).map_err(|e| e.to_string())?;
    let read = once("parameters", path.as_str(), || {
        let bytes = vfs.read(&path).map_err(|e| e.to_string())?;
        let params = EntityParams::from_bytes(&bytes).map_err(|e| e.to_string())?;
        Ok::<_, String>(Arc::new(params))
    });
    (*read).clone()
}

/// The animation set (`.ans`) at `path`: the bipeds share two sets that take longer to read than all else of them, and
/// the level keeps them for their poses anyway.
///
/// # Errors
/// Why it cannot be read, without its name.
pub fn anim_set(vfs: &dyn Vfs, path: &str) -> Result<Arc<AnimSet>, String> {
    let path = VfsPath::new(path).map_err(|e| e.to_string())?;
    let read = once("animation set", path.as_str(), || {
        let bytes = vfs.read(&path).map_err(|e| e.to_string())?;
        let set = AnimSet::from_bytes(&bytes).map_err(|e| e.to_string())?;
        Ok::<_, String>(Arc::new(set))
    });
    (*read).clone()
}

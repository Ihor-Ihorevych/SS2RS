//! Per-enemy kill score (roadmap T09-050): a puppet's own `CMiscPupeptParams.mpp_slScore`,
//! read from its `.ep` file exactly as `GetKillScore` does
//! (`docs/re/puppet-entity-classes.md`, `docs/re/puppet-entity-methods.md`,
//! `docs/re/puppet-record-members.md`'s "Misc" section) — the score
//! [`crate::rules::SinglePlayerCampaign::add_score`] credits through
//! [`crate::play::PlaySession`] on a kill (`PlaySession::last_kills`/`FireOutcome::kills`,
//! `docs/re/puppet-damage.md` section 1 step 6's own "`GetKillScore`/`ReceiveScore` happen
//! inside `OnIKilledPuppet`, not read here" — this module is that read, for this task).
//!
//! **Spec.** `GetKillScore` (`puppet-entity-classes.md`: "the score of the parameter file
//! (`mpp_slScore`, the member `.0` of `CMiscPupeptParams`), 0 without parameters";
//! `puppet-entity-methods.md`: "0 without one") answers **0** when the puppet has no `.ep`
//! params file at all, and otherwise `mpp_slScore` itself — a named member of
//! `SPuppetParams.pp_mppMiscPuppetParams` (`ep-schema.md`), whose own class default is **100**
//! when a file does not store it explicitly (`puppet-record-members.md`'s member table: kept by
//! 34 of the 126 puppet files, overridden by the other 92 — `docs/re/puppet-stats.md`'s own
//! generated table lists every file's actual value, e.g. `kleer.ep` 100, `albino.ep` 500,
//! `scifi_grunt.ep` 10).
//!
//! **Resolved eagerly, like [`crate::enemy_attacks`].** [`resolve_one`] needs a [`Vfs`]
//! [`crate::entities::PuppetRuntime`] does not carry, so
//! [`crate::entities::GameplayWorld::resolve_kill_scores`] is a separate pass after spawn —
//! exactly the shape [`crate::entities::GameplayWorld::resolve_enemy_attacks`] already has, and
//! for the same reason (module docs there): `PlaySession::update`/`fire_weapon_shot` credit a
//! kill synchronously, with no `Vfs` of their own to read a `.ep` file at the moment of death.
//! A puppet whose score was never resolved this way (nothing called the pass) is credited `0`,
//! not a guessed number — the same "no behaviour change until asked" rule
//! [`crate::enemy_attacks`] follows for `attack`.
//!
//! **A read failure folds into the documented "0 without one" answer** rather than being
//! treated as a different, unspecified case: a missing `params_path`, a path that does not
//! parse, a file [`Vfs::read`] cannot read, or bytes [`EntityParams::from_bytes`] cannot decode
//! are all `0`, matching the one fallback the spec actually names.

use ss2_vfs::{Vfs, VfsPath};

use ss2_format_ep::{EntityParams, ParamValue};

/// `CMiscPupeptParams`'s own class default for `mpp_slScore` when a file exists but does not
/// store it explicitly (module docs; `docs/re/puppet-record-members.md`).
const DEFAULT_SCORE: i64 = 100;

/// `GetKillScore` for one puppet (module docs): its own `mpp_slScore`, the class default `100`
/// when its file exists but does not store the member, or `0` for no path/an unreadable or
/// unparsable file (the documented "no parameter file" answer, read failures folded into it).
#[must_use]
pub fn resolve_one(vfs: &dyn Vfs, params_path: Option<&str>) -> i64 {
    let Some(params_path) = params_path else {
        return 0;
    };
    let Ok(path) = VfsPath::new(params_path) else {
        return 0;
    };
    let Ok(bytes) = vfs.read(&path) else {
        return 0;
    };
    let Ok(ep) = EntityParams::from_bytes(&bytes) else {
        return 0;
    };
    let misc = ep
        .root
        .find("pp_mppMiscPuppetParams")
        .and_then(ParamValue::as_object);
    let Some(misc) = misc else {
        return 0;
    };
    match misc.find("mpp_slScore").and_then(ParamValue::as_f64) {
        Some(score) => score as i64,
        None => DEFAULT_SCORE,
    }
}

/// A puppet's `mpp_fSniperDamageMultiplier`, what a sniper bullet's damage is multiplied by (the
/// Albino's 0.75): 1.0 without a readable parameter file or the member.
#[must_use]
pub fn resolve_sniper_multiplier(vfs: &dyn Vfs, params_path: Option<&str>) -> f32 {
    params_path
        .and_then(|path| vfs.read(&VfsPath::new(path).ok()?).ok())
        .and_then(|bytes| EntityParams::from_bytes(&bytes).ok())
        .and_then(|ep| {
            ep.root
                .find("pp_mppMiscPuppetParams")
                .and_then(ParamValue::as_object)?
                .find("mpp_fSniperDamageMultiplier")
                .and_then(ParamValue::as_f64)
        })
        .map(|m| m as f32)
        .filter(|m| m.is_finite() && *m >= 0.0)
        .unwrap_or(1.0)
}

#[cfg(test)]
#[path = "kill_score_tests.rs"]
mod tests;

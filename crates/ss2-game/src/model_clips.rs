//! The clips of a model and the animation scheme that maps the names behaviours and scripts use to
//! them (T09-090).
//!
//! A `.cb` behaviour action (`SBAAnimation`) and a level script (`PlayAnim`, `PlayAnimWait`, ...)
//! never name a clip of the model directly: they name an animation **term** such as `Wound`. The
//! model's custom data carries an **animation scheme** (`ss2_format_mat::AnimationScheme`, embedded
//! or an external `.sca`, with a base scheme searched when a term is missing) that maps the term
//! to one of several weighted clips; a term the scheme chain does not have is looked up as a clip
//! name itself. The pick is random by weight, except that a single alternative needs no draw. If
//! the resulting name is not an animation of the model's animation host, the original refuses to
//! play it ("Can't find animation ... in model").
//!
//! A clip lasts `(last frame - first frame + 1)` frames at the clip's own frame rate (the engine's
//! own length function, taken with the "count both ends" flag every playing path uses).
//!
//! This module is **data only**: [`ModelClips::load`] reads the model and its animation sets once
//! (at level load, like the static sounds' lengths), and what the simulation keeps is a
//! [`ClipTable`] (the behaviour's ids resolved for one model) or plain lengths. Nothing here reads
//! a file while the simulation runs.
//!
//! Names are compared exactly first and ignoring ASCII case second ([`Resolution::case_folded`]
//! reports when the second was needed): the engine compares identifiers, whose relation to the
//! spelling is not read here.

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_format_ans::AnimSet;
use ss2_format_ep::EntityParams;
use ss2_format_mat::{AnimationScheme, SchemeRef};
use ss2_format_mdl::{AnimSetSource, Model};
use ss2_vfs::{Vfs, VfsPath};

use crate::weapon_data::nth_member;

/// Deepest chain of base schemes followed.
const MAX_BASES: usize = 8;
/// Position of `SPuppetBodyParams` among `SPuppetParams`'s own members (`ep-schema.md`).
const BODY_PARAMS_POS: usize = 1;
/// Position of `pbp_pmcModel` among `SPuppetBodyParams`'s own members (`ep-schema.md`).
const MODEL_POS: usize = 1;

/// Position of `pbp_fDefaultAnimationLerpTime` among `SPuppetBodyParams`'s own members.
const LERP_POS: usize = 3;

/// A puppet parameter file's visual model and the default blend time of its animations.
#[derive(Clone, Debug, PartialEq)]
pub struct PuppetModel {
    /// The model file.
    pub path: String,
    /// `pbp_fDefaultAnimationLerpTime`, seconds (negative: none given).
    pub lerp: f32,
}

/// The visual model a puppet parameter file (`.ep`) names and its default animation lerp time,
/// `None` when the file cannot be read or has no body model.
#[must_use]
pub fn puppet_model(vfs: &dyn Vfs, params_path: &str) -> Option<PuppetModel> {
    let bytes = vfs.read(&VfsPath::new(params_path).ok()?).ok()?;
    let params = EntityParams::from_bytes(&bytes).ok()?;
    let body = nth_member(&params.root, "SPuppetParams", BODY_PARAMS_POS)?.as_object()?;
    let path = nth_member(body, "SPuppetBodyParams", MODEL_POS)
        .and_then(ss2_format_ep::ParamValue::as_file)?
        .to_string();
    let lerp = nth_member(body, "SPuppetBodyParams", LERP_POS)
        .and_then(ss2_format_ep::ParamValue::as_f64)
        .map_or(-1.0, |v| v as f32);
    Some(PuppetModel { path, lerp })
}

/// The visual model file a puppet parameter file names ([`puppet_model`]). Shared with `ss2-app`.
#[must_use]
pub fn puppet_model_path(vfs: &dyn Vfs, params_path: &str) -> Option<String> {
    puppet_model(vfs, params_path).map(|m| m.path)
}

/// One clip a term may resolve to.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipAlternative {
    /// Relative probability (1 in every retail alternative).
    pub weight: u32,
    /// The clip's name as the model spells it.
    pub clip: String,
    /// The clip's length in seconds; `None` when the model has no such clip (the original refuses
    /// to play it).
    pub seconds: Option<f32>,
}

/// What one term resolves to ([`ModelClips::resolve`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Resolution {
    /// The alternatives to draw from (one when the scheme has no term or a single alternative).
    pub alternatives: Vec<ClipAlternative>,
    /// A scheme term was found (otherwise the term is itself the clip name).
    pub from_scheme: bool,
    /// Some name only matched ignoring case.
    pub case_folded: bool,
}

/// One clip drawn for a term.
#[derive(Clone, Debug, PartialEq)]
pub struct PickedClip {
    /// The clip's name.
    pub clip: String,
    /// Its length, seconds.
    pub seconds: f32,
}

/// A model's clips and animation scheme, read once.
#[derive(Clone, Debug, Default)]
pub struct ModelClips {
    /// Every clip of the animation host in the host's order (the first of a name wins), with its
    /// length.
    clips: Vec<(String, f32)>,
    /// The scheme chain, the model's own scheme first, then its bases.
    schemes: Vec<AnimationScheme>,
}

/// External animation sets already read, by path: each one's clip names and lengths.
#[derive(Debug, Default)]
pub struct SetCache(BTreeMap<String, Option<Vec<(String, f32)>>>);

fn set_lengths(set: &AnimSet) -> Vec<(String, f32)> {
    set.animations
        .iter()
        .map(|a| (a.name.clone(), clip_length(a)))
        .collect()
}

/// The length of an animation of the model: its frame count (both ends) at its own frame rate.
fn clip_length(a: &ss2_format_ans::Animation) -> f32 {
    let frames = (i64::from(a.last_frame) - i64::from(a.first_frame) + 1).max(0);
    frames as f32 * a.seconds_per_frame
}

impl ModelClips {
    /// Read the model at `model_path` through `vfs`: its animation sets (embedded or external
    /// `.ans`) and its animation scheme chain.
    ///
    /// # Errors
    /// The path or the file's reading problem as text; an unreadable *external* scheme or set is
    /// not an error here (it is left out, the model keeps what could be read).
    pub fn load(vfs: &dyn Vfs, model_path: &str) -> Result<Self, String> {
        Self::load_cached(vfs, model_path, &mut SetCache::default())
    }

    /// [`Self::load`], reading each external animation set once however many models share it (the
    /// bipeds share two sets of several megabytes).
    ///
    /// # Errors
    /// As [`Self::load`].
    pub fn load_cached(
        vfs: &dyn Vfs,
        model_path: &str,
        cache: &mut SetCache,
    ) -> Result<Self, String> {
        let path = VfsPath::new(model_path).map_err(|e| format!("{model_path}: {e}"))?;
        let bytes = vfs.read(&path).map_err(|e| format!("{model_path}: {e}"))?;
        let model = Model::from_bytes(&bytes).map_err(|e| format!("{model_path}: {e}"))?;
        let mut clips = Vec::new();
        for source in &model.anim_sets {
            match source {
                AnimSetSource::Embedded(set) => clips.extend(set_lengths(set)),
                AnimSetSource::External(p) => {
                    let lengths = cache.0.entry(p.clone()).or_insert_with(|| {
                        let loaded = VfsPath::new(p)
                            .map_err(|e| e.to_string())
                            .and_then(|p| vfs.read(&p).map_err(|e| e.to_string()))
                            .and_then(|b| AnimSet::from_bytes(&b).map_err(|e| e.to_string()));
                        match loaded {
                            Ok(set) => Some(set_lengths(&set)),
                            Err(why) => {
                                tracing::warn!("animation set {p}: {why}");
                                None
                            }
                        }
                    });
                    clips.extend(lengths.iter().flatten().cloned());
                }
                AnimSetSource::Unreadable(_) | AnimSetSource::None => {}
            }
        }
        let schemes = match AnimationScheme::of_model(&bytes) {
            Ok(root) => scheme_chain(vfs, root),
            Err(why) => {
                tracing::warn!("{model_path}: animation scheme: {why}");
                Vec::new()
            }
        };
        Ok(Self { clips, schemes })
    }

    /// The length of the clip called `name` (exact, else ignoring ASCII case) and the clip's own
    /// spelling.
    #[must_use]
    pub fn clip(&self, name: &str) -> Option<(&str, f32, bool)> {
        self.clips
            .iter()
            .find(|(n, _)| n == name)
            .map(|(n, s)| (n.as_str(), *s, false))
            .or_else(|| {
                self.clips
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(name))
                    .map(|(n, s)| (n.as_str(), *s, true))
            })
    }

    /// A model with these clips (name, seconds) and no scheme: for callers that know the clips
    /// already, and for tests.
    #[must_use]
    pub fn with_clips(clips: impl IntoIterator<Item = (String, f32)>) -> Self {
        Self {
            clips: clips.into_iter().collect(),
            schemes: Vec::new(),
        }
    }

    /// How many clips the model has.
    #[must_use]
    pub fn clip_count(&self) -> usize {
        self.clips.len()
    }

    /// Whether the model has an animation scheme at all.
    #[must_use]
    pub fn has_scheme(&self) -> bool {
        !self.schemes.is_empty()
    }

    /// What the term `id` resolves to: the first scheme of the chain that has the term (an empty
    /// term, or one with no weight, counts as not found: the original then keeps the term itself),
    /// else the term as a clip name.
    #[must_use]
    pub fn resolve(&self, id: &str) -> Resolution {
        let mut case_folded = false;
        let term = self
            .schemes
            .iter()
            .find_map(|s| s.term(id))
            .or_else(|| {
                let t = self.schemes.iter().find_map(|s| s.term_ignoring_case(id));
                case_folded |= t.is_some();
                t
            })
            .filter(|t| t.alternatives.iter().any(|a| a.weight > 0));
        let alternatives = match term {
            Some(t) => t
                .alternatives
                .iter()
                .map(|a| {
                    // An alternative that names no animation (Fido's `Wound`) is the invalid
                    // identifier: the original then keeps the term itself.
                    let name = if a.animation.is_empty() {
                        id
                    } else {
                        &a.animation
                    };
                    self.alternative(name, a.weight, &mut case_folded)
                })
                .collect(),
            None => vec![self.alternative(id, 1, &mut case_folded)],
        };
        Resolution {
            alternatives,
            from_scheme: term.is_some(),
            case_folded,
        }
    }

    fn alternative(&self, name: &str, weight: i64, case_folded: &mut bool) -> ClipAlternative {
        let found = self.clip(name);
        *case_folded |= found.is_some_and(|(_, _, folded)| folded);
        ClipAlternative {
            weight: u32::try_from(weight.max(0)).unwrap_or(u32::MAX),
            clip: found.map_or_else(|| name.to_string(), |(n, _, _)| n.to_string()),
            seconds: found.map(|(_, s, _)| s),
        }
    }
}

/// The scheme and its bases, nearest first.
fn scheme_chain(vfs: &dyn Vfs, root: SchemeRef<AnimationScheme>) -> Vec<AnimationScheme> {
    let mut chain = Vec::new();
    let mut next = root;
    while chain.len() < MAX_BASES {
        let scheme = match next {
            SchemeRef::None => break,
            SchemeRef::Embedded(s) => *s,
            SchemeRef::External(path) => {
                let loaded = VfsPath::new(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|p| vfs.read(&p).map_err(|e| e.to_string()))
                    .and_then(|b| AnimationScheme::from_bytes(&b).map_err(|e| e.to_string()));
                match loaded {
                    Ok(s) => s,
                    Err(why) => {
                        tracing::warn!("animation scheme {path}: {why}");
                        break;
                    }
                }
            }
        };
        next = scheme.base.clone();
        chain.push(scheme);
    }
    chain
}

/// Draw one alternative by weight: `unit` is a uniform number in `[0, 1)`, drawn only when there is
/// a real choice (more than one alternative), as the original draws only then. `None` when
/// there is nothing to draw from (no alternative, or none with weight).
pub fn pick(
    alternatives: &[ClipAlternative],
    unit: impl FnOnce() -> f32,
) -> Option<&ClipAlternative> {
    match alternatives {
        [] => None,
        [only] => Some(only),
        _ => {
            let total: u64 = alternatives.iter().map(|a| u64::from(a.weight)).sum();
            if total == 0 {
                return None;
            }
            let roll =
                ((f64::from(unit().clamp(0.0, 0.999_999)) * total as f64) as u64).min(total - 1);
            let mut sum = 0;
            alternatives.iter().find(|a| {
                sum += u64::from(a.weight);
                roll < sum
            })
        }
    }
}

/// A behaviour's animation ids resolved for one model: what the simulation keeps (module docs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipTable {
    entries: BTreeMap<String, Vec<ClipAlternative>>,
}

impl ClipTable {
    /// Resolve every id of `ids` against `model`.
    pub fn new<'a>(model: &ModelClips, ids: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            entries: ids
                .into_iter()
                .map(|id| (id.to_string(), model.resolve(id).alternatives))
                .collect(),
        }
    }

    /// A table from already resolved ids (for tests and for callers that resolve themselves).
    pub fn from_resolved(
        entries: impl IntoIterator<Item = (String, Vec<ClipAlternative>)>,
    ) -> Self {
        Self {
            entries: entries.into_iter().collect(),
        }
    }

    /// Draw the clip for `id`: `None` when the id was not resolved here or the model does not have
    /// the drawn clip (the original refuses to play it).
    pub fn pick(&self, id: &str, unit: impl FnOnce() -> f32) -> Option<PickedClip> {
        let alternative = pick(self.entries.get(id)?, unit)?;
        Some(PickedClip {
            clip: alternative.clip.clone(),
            seconds: alternative.seconds?,
        })
    }

    /// The ids this table resolved.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// The alternatives of one id.
    #[must_use]
    pub fn alternatives(&self, id: &str) -> Option<&[ClipAlternative]> {
        self.entries.get(id).map(Vec::as_slice)
    }
}

/// Every animation id the behaviour's actions name (`SBAAnimation`'s `baa_idAnimation`), once each.
#[must_use]
pub fn behavior_animation_ids(def: &crate::behavior::CompiledBehavior) -> Vec<String> {
    let mut ids = std::collections::BTreeSet::new();
    for index in 0..def.action_count() {
        if let Some(ss2_format_cb::ActionKind::Animation { id, .. }) =
            u32::try_from(index).ok().and_then(|i| def.action(i))
            && !id.is_empty()
        {
            ids.insert(id.clone());
        }
    }
    ids.into_iter().collect()
}

/// A shared [`ClipTable`], as a puppet's action runner holds it.
pub type SharedClips = Arc<ClipTable>;

#[cfg(test)]
mod tests {
    use super::*;

    fn alt(weight: u32, clip: &str, seconds: Option<f32>) -> ClipAlternative {
        ClipAlternative {
            weight,
            clip: clip.into(),
            seconds,
        }
    }

    fn model(clips: &[(&str, f32)], schemes: Vec<AnimationScheme>) -> ModelClips {
        ModelClips {
            clips: clips.iter().map(|(n, s)| ((*n).into(), *s)).collect(),
            schemes,
        }
    }

    fn scheme(
        terms: &[(&str, &[(i64, &str)])],
        base: SchemeRef<AnimationScheme>,
    ) -> AnimationScheme {
        AnimationScheme {
            terms: terms
                .iter()
                .map(|(name, alts)| ss2_format_mat::AnimationTerm {
                    name: (*name).into(),
                    alternatives: alts
                        .iter()
                        .map(|(w, a)| ss2_format_mat::AnimationAlternative {
                            weight: *w,
                            animation: (*a).into(),
                        })
                        .collect(),
                })
                .collect(),
            base,
        }
    }

    #[test]
    fn a_term_with_no_scheme_is_the_clip_name_itself() {
        let m = model(&[("Wound1", 0.5)], Vec::new());
        let r = m.resolve("Wound1");
        assert!(!r.from_scheme);
        assert_eq!(r.alternatives, [alt(1, "Wound1", Some(0.5))]);
        // A clip the model does not have is kept with no length: the action will be refused.
        assert_eq!(m.resolve("Nope").alternatives, [alt(1, "Nope", None)]);
        // A different spelling of the same name is found and reported.
        let r = m.resolve("wound1");
        assert!(r.case_folded);
        assert_eq!(r.alternatives, [alt(1, "Wound1", Some(0.5))]);
    }

    #[test]
    fn a_scheme_term_maps_to_weighted_clips_and_bases_are_searched() {
        let base = scheme(&[("Death", &[(1, "Die")])], SchemeRef::None);
        let own = scheme(
            &[("Wound", &[(1, "Wound1"), (3, "Wound2")])],
            SchemeRef::Embedded(Box::new(base.clone())),
        );
        let m = model(
            &[("Wound1", 1.0), ("Wound2", 2.0), ("Die", 3.0)],
            vec![own, base],
        );
        let wound = m.resolve("Wound");
        assert!(wound.from_scheme);
        assert_eq!(
            wound.alternatives,
            [alt(1, "Wound1", Some(1.0)), alt(3, "Wound2", Some(2.0))]
        );
        assert_eq!(m.resolve("Death").alternatives, [alt(1, "Die", Some(3.0))]);
        // Not in any scheme: itself.
        assert!(!m.resolve("Die").from_scheme);
    }

    #[test]
    fn an_alternative_without_a_name_keeps_the_term() {
        let own = scheme(&[("Wound", &[(1, "")])], SchemeRef::None);
        let m = model(&[("Wound", 1.0)], vec![own]);
        assert_eq!(
            m.resolve("Wound").alternatives,
            [alt(1, "Wound", Some(1.0))]
        );
    }

    #[test]
    fn a_term_with_no_weighted_alternative_keeps_its_own_name() {
        let own = scheme(&[("Alive", &[]), ("Idle", &[(0, "X")])], SchemeRef::None);
        let m = model(&[("Alive", 1.0), ("Idle", 2.0), ("X", 9.0)], vec![own]);
        assert_eq!(
            m.resolve("Alive").alternatives,
            [alt(1, "Alive", Some(1.0))]
        );
        assert_eq!(m.resolve("Idle").alternatives, [alt(1, "Idle", Some(2.0))]);
    }

    #[test]
    fn the_draw_follows_the_weights_and_only_happens_for_a_real_choice() {
        let one = [alt(5, "A", Some(1.0))];
        assert_eq!(
            pick(&one, || unreachable!("no draw for one alternative")).map(|a| a.clip.as_str()),
            Some("A")
        );
        let two = [alt(1, "A", Some(1.0)), alt(3, "B", Some(2.0))];
        let at = |u: f32| pick(&two, || u).map(|a| a.clip.as_str());
        assert_eq!(at(0.0), Some("A"));
        assert_eq!(at(0.24), Some("A"));
        assert_eq!(at(0.25), Some("B"));
        assert_eq!(at(0.999), Some("B"));
        assert_eq!(pick(&[], || 0.0), None);
        assert_eq!(pick(&[alt(0, "A", None), alt(0, "B", None)], || 0.0), None);
    }

    #[test]
    fn a_table_hands_out_the_length_and_refuses_a_missing_clip() {
        let m = model(&[("Wound", 0.75)], Vec::new());
        let t = ClipTable::new(&m, ["Wound", "Gone"]);
        assert_eq!(
            t.pick("Wound", || 0.0),
            Some(PickedClip {
                clip: "Wound".into(),
                seconds: 0.75
            })
        );
        assert_eq!(t.pick("Gone", || 0.0), None);
        assert_eq!(t.pick("Unknown id", || 0.0), None);
    }
}

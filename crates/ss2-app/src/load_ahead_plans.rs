//! What each kind of step of the entry has read for it ahead of time (T02-047, `load_ahead.rs`): the plans. A plan runs
//! on a worker thread, with no renderer, and does the first half of its step: the same calls, with the same arguments,
//! that the step makes before it uploads. What it sets aside is found by the step through the helpers named in
//! `load_ahead.rs` (`standalone`, `memo`), so a plan that guesses wrong costs a little work on a thread that was idle
//! anyway, and never changes what the step does.

use ss2_game::debris::{destruction_of, piece_body};
use ss2_game::third_person::{BodyAnimation, PLAYER_MODEL, PLAYER_PARAMS};
use ss2_vfs::{Vfs, VfsPath};

use crate::level_preload::PlayStep;
use crate::load_ahead::{Plan, Prepared, key_of, memo, plan_standalone};

/// The models the item or piece at `model` shows (`item_render::load_and_upload`), read and built.
fn item(vfs: &dyn Vfs, model: &str, out: &mut Prepared) {
    let props = crate::item_render::resolve_prop_models(vfs, model);
    for prop in &props {
        plan_standalone(vfs, &prop.path, out);
    }
    out.put("props", &key_of(model), props);
}

/// The body of a player whose model is `model`: the model, and the clips it walks by (`puppet_player::preload_look`).
fn body(vfs: &dyn Vfs, model: &str, out: &mut Prepared) {
    plan_standalone(vfs, model, out);
    out.put(
        "body animation",
        &key_of(model),
        BodyAnimation::load(vfs, model, PLAYER_PARAMS),
    );
}

/// The numbers of a weapon ([`crate::level_preload::NUMBERS`]).
fn numbers(vfs: &dyn Vfs, index: u16, out: &mut Prepared) {
    // One that cannot be read is not set aside: the step meets the same failure and says so.
    if let Ok(data) = ss2_game::weapon_data::load_weapon(vfs, index, false) {
        out.put(crate::level_preload::NUMBERS, &index.to_string(), data);
    }
    crate::puppet_render::plan_tools(vfs, index, out);
}

/// The model of the character tool at `ctl` (`puppet_render::load_tool`).
fn tool(vfs: &dyn Vfs, ctl: &str, out: &mut Prepared) {
    let model = VfsPath::new(ctl)
        .ok()
        .and_then(|path| vfs.read(&path).ok())
        .and_then(|bytes| ss2_format_rsc::CharacterTool::from_bytes(&bytes).ok())
        .and_then(|tool| tool.model);
    if let Some(model) = model {
        plan_standalone(vfs, &model, out);
    }
}

/// The material of the model at `model`, or what [`surface_plan`] found it to be.
pub(crate) fn surface_of(vfs: &dyn Vfs, model: &str) -> Option<String> {
    memo("surface", &key_of(model), || {
        ss2_game::combat_fx_data::model_surface(vfs, model)
    })
}

/// `Step::Surface`: the material of the model at `model`.
pub(crate) fn surface_plan(model: String) -> (String, Plan) {
    (
        format!("surface {}", key_of(&model)),
        Box::new(move |vfs, out| out.put("surface", &key_of(&model), surface_of(vfs, &model))),
    )
}

/// `Step::Item`: the models of an item, in `key`'s name.
pub(crate) fn item_plan(model: String) -> (String, Plan) {
    (
        format!("item {}", key_of(&model)),
        Box::new(move |vfs, out| item(vfs, &model, out)),
    )
}

/// `Step::Hinged`: the platform at `model` in the parts that the bone `bone` leaves and moves.
pub(crate) fn hinged_plan(model: String, bone: String) -> (String, Plan) {
    (
        format!("hinged {} {bone}", key_of(&model)),
        Box::new(move |vfs, out| crate::item_render::plan_parted(vfs, &model, &bone, out)),
    )
}

/// `Step::Piece`: the same, and the piece's body.
pub(crate) fn piece_plan(model: String) -> (String, Plan) {
    (
        format!("piece {}", key_of(&model)),
        Box::new(move |vfs, out| {
            out.put("piece body", &key_of(&model), piece_body(vfs, &model));
            item(vfs, &model, out);
        }),
    )
}

/// `Step::Projectile`: what the parameter file at `path` draws.
pub(crate) fn projectile_plan(path: String) -> (String, Plan) {
    (
        format!("projectile {}", key_of(&path)),
        Box::new(move |vfs, out| {
            let look = crate::projectile_render::look_of(vfs, &path);
            out.put("look", &key_of(&path), look);
        }),
    )
}

/// `Step::Breaking`: what the model at `model` plays as it breaks.
pub(crate) fn breaking_plan(model: String) -> (String, Plan) {
    (
        format!("breaking {}", key_of(&model)),
        Box::new(move |vfs, out| {
            out.put("destruction", &key_of(&model), destruction_of(vfs, &model));
        }),
    )
}

/// `Step::BreakingKind`: the same for the model of the kind of enemy whose parameters are at `params`.
pub(crate) fn breaking_kind_plan(params: String) -> (String, Plan) {
    (
        format!("breaking kind {}", key_of(&params)),
        Box::new(move |vfs, out| {
            if let Some(model) = ss2_game::model_clips::puppet_model_path(vfs, &params) {
                out.put("destruction", &key_of(&model), destruction_of(vfs, &model));
            }
        }),
    )
}

/// `Step::Play`: the models of a kind of enemy, a tool, a weapon in a hand, and a body.
pub(crate) fn play_plan(step: &PlayStep) -> Option<(String, Plan)> {
    let step = step.clone();
    let key = match &step {
        PlayStep::Kind(p) => format!("kind {}", key_of(p)),
        PlayStep::Tool(p) => format!("tool {}", key_of(p)),
        PlayStep::Weapon(i) => format!("weapon {i}"),
        PlayStep::Numbers(i) => format!("numbers {i}"),
        PlayStep::Body => "body".to_owned(),
        PlayStep::Held(i) => format!("held {i}"),
        PlayStep::Look(m) => format!("look {}", key_of(m)),
        PlayStep::PowerUps => crate::power_up_look::LOOKS.to_owned(),
    };
    let plan: Plan = Box::new(move |vfs, out| match &step {
        PlayStep::Kind(params) => {
            let model = VfsPath::new(params)
                .ok()
                .and_then(|path| crate::puppet_render::resolve_model_path(vfs, &path));
            if let Some(model) = model {
                plan_standalone(vfs, &model, out);
            }
        }
        PlayStep::Tool(ctl) => tool(vfs, ctl, out),
        PlayStep::Weapon(index) => {
            numbers(vfs, *index, out);
            let files = crate::viewmodel::read_weapon_files(vfs, *index);
            out.put(crate::viewmodel::WEAPON_FILES, &index.to_string(), files);
        }
        PlayStep::Numbers(index) => numbers(vfs, *index, out),
        PlayStep::Body => body(vfs, PLAYER_MODEL, out),
        PlayStep::Held(weapon) => crate::puppet_render::plan_held(vfs, *weapon, out),
        PlayStep::Look(model) => body(vfs, model, out),
        PlayStep::PowerUps => {
            let looks = crate::power_up_look::read_looks(vfs);
            out.put(crate::power_up_look::LOOKS, "", looks);
        }
    });
    Some((key, plan))
}

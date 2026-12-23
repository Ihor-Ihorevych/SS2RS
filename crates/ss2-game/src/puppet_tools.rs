//! The character tools in a character's hands (roadmap T09-215, `docs/re/puppet-tools.md`): what
//! a tool file (`.ctl`) says about holding, drawing and throwing it, what a puppet parameter file
//! says about the tools it holds (`pp_amtMountedTools`), the shields that cover its parts
//! (`pbp_asdShields`) and how it throws (`pp_atdThrowDescs`), and the state of each tool held.
//!
//! The world's side (when a tool is drawn and thrown, the shield, the tools of the dead) is
//! `crate::entities`' `entities_tools.rs`; this module is data and the small rules that need no
//! world.
//!
//! ## The state of a held tool ([`ToolState`], the original's `CTA_` numbers in brackets)
//!
//! * A tool a parameter file mounts is held at once, drawn (3), with no event.
//! * A tool a script draws (`macDrawTool`) waits to be drawn (0); its draw animation (the tool's
//!   draw term through the character's animation scheme) plays and, at the clip's draw-tool
//!   event, it starts to **grow** from nothing over the event's period (1, 2); when it is fully
//!   grown it is drawn (3) and the character gets `ToolDrawn`.
//! * A tool told to leave the hand (a script's throw, a shield that broke) waits to be thrown
//!   (12); its throw animation plays and the tool leaves the hand at the clip's detach-tool event
//!   (13), from where the clip has the tool's attachment then; the character gets `ToolThrown`
//!   (14). Without the animation or the event it leaves at once.
//! * When the character dies, its death clip's death-tools event throws every tool whose file
//!   says so (`ct_bThrownWhenOwnerDies`) off at random (`CLaunchVelocities`); the others stay on
//!   the body.
//!
//! **Stand-ins**: a tool that takes a limb another tool holds pushes that one out at once (the
//! original stores it with its store animation first); the store animation is not played. No
//! retail NPC script reaches it (the only `macStoreTool` is the crossbow turret's of
//! `5_7_bossarena`, whose arrow has no draw or store animation); the player's weapon change as
//! others see it does, and is open (T09-218). Picked items are not in these lists
//! (`entities_pick.rs`). A draw without its animation still sends `ToolDrawn` (the original
//! sends none, a script waiting for it would wait for ever).

use std::sync::Arc;

use ss2_core::math::{Quat, Vec3};
use ss2_format_ep::{EntityParams, ParamValue};
use ss2_format_rsc::{CharacterTool, LaunchVelocities, ToolEntityCreatorKind};
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};

use crate::debris::Rolls;
use crate::entities::ThrowDescription;
use crate::model_attach::Placement;
use crate::weapon_data::nth_member;

/// Position of `SPuppetBodyParams` among `SPuppetParams`'s own members (`ep-schema.md`).
const BODY_PARAMS_POS: usize = 1;

/// The life of a debris piece whose creator stores none, seconds.
const DEFAULT_DEBRIS_LIFE: f32 = 5.0;

/// What a tool becomes when it leaves the hand (its entity creator, `ct_ptecToolEntityCreator`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ToolCreator {
    /// Nothing: the tool is just gone.
    None,
    /// An item pickup (`CBaseItemToolEntityCreator`): the item's entity class and the model it
    /// shows (the tool's).
    Item {
        /// The item's entity class (`SShellsItemEntity`).
        class: String,
        /// The tool's model.
        model: Option<String>,
    },
    /// A piece of debris (`CDebrisToolEntityCreator`) that lasts `life` seconds.
    Debris {
        /// `dtec_fLifeTime`.
        life: f32,
    },
    /// A projectile (`CGenericProjectileToolEntityCreator`): thrown only at a target, by the play
    /// session.
    Projectile,
}

/// One tool file (`.ctl`), as the hands use it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ToolSpec {
    /// The file.
    pub path: String,
    /// What a shield names it by (`act_idTool`): the file's name without the extension.
    pub id: String,
    /// The limb it takes (`ct_idLimb`): two tools never share one.
    pub limb: String,
    /// `ct_slHealth`: what it soaks as a shield (-1: everything).
    pub health: i32,
    /// `ct_bThrownWhenOwnerDies`.
    pub thrown_when_owner_dies: bool,
    /// The draw animation term (`ct_idDrawAnimationTerm`; empty: none).
    pub draw: String,
    /// The throw animation term (`ct_idThrowAnimationTerm`; empty: none).
    pub throw: String,
    /// The attachment slot of the character's model the tool takes (`ct_idAttachment`).
    pub attachment: String,
    /// The bone it hangs on without that slot (`ct_idTargetBone`).
    pub bone: String,
    /// How it flies off without a target (`ct_lvLaunchVelocities`).
    pub launch: LaunchVelocities,
    /// What it becomes.
    pub creator: ToolCreator,
    /// Its model.
    pub model: Option<String>,
    /// `ct_fStretch`.
    pub stretch: f32,
    /// `ct_bStretchWithOwner`: its size follows the character's.
    pub stretch_with_owner: bool,
    /// Where the slot that holds the item's own model is from the item's origin, at rest
    /// (the first child of an item creator's model: an item holder's `ItemHolder` bone, 0.74 m up;
    /// zero for any other tool). The original makes the item so that this slot is where the tool
    /// was in the hand.
    pub holder: Vec3,
}

impl ToolSpec {
    /// Read the tool file at `path`; `None` when it cannot be read.
    #[must_use]
    pub fn read(vfs: &dyn Vfs, path: &str) -> Option<Self> {
        let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
        match CharacterTool::from_bytes(&bytes) {
            Ok(tool) => {
                let mut spec = Self::from_tool(path, &tool);
                if let ToolCreator::Item {
                    model: Some(model), ..
                } = &spec.creator
                {
                    spec.holder = item_holder(vfs, model).unwrap_or(Vec3::ZERO);
                }
                Some(spec)
            }
            Err(e) => {
                tracing::warn!(tool = path, error = %e, "character tool not read");
                None
            }
        }
    }

    /// The spec of the decoded `tool` read from `path`.
    #[must_use]
    pub fn from_tool(path: &str, tool: &CharacterTool) -> Self {
        let creator = match &tool.entity_creator {
            None => ToolCreator::None,
            Some(c) => match c.kind {
                ToolEntityCreatorKind::BaseItem => {
                    crate::entities::item_class(c).map_or(ToolCreator::None, |class| {
                        ToolCreator::Item {
                            class,
                            model: tool.model.clone(),
                        }
                    })
                }
                ToolEntityCreatorKind::Debris => ToolCreator::Debris {
                    life: c
                        .object
                        .find("dtec_fLifeTime")
                        .and_then(ParamValue::as_f64)
                        .map_or(DEFAULT_DEBRIS_LIFE, |v| v as f32),
                },
                ToolEntityCreatorKind::GenericProjectile => ToolCreator::Projectile,
            },
        };
        Self {
            path: path.to_string(),
            id: tool_id(path),
            limb: tool.limb.clone(),
            health: tool.health,
            thrown_when_owner_dies: tool.thrown_when_owner_dies,
            draw: tool.draw.name.clone(),
            throw: tool.throw.name.clone(),
            attachment: tool.attachment.clone(),
            bone: tool.target_bone.clone(),
            launch: tool.launch,
            creator,
            model: tool.model.clone(),
            stretch: tool.stretch,
            stretch_with_owner: tool.stretch_with_owner,
            holder: Vec3::ZERO,
        }
    }
}

/// [`ToolSpec::holder`] of the item model at `model`: its first child's slot at rest (the
/// original's tool child is the model's first child). `None` when the model cannot be read or has
/// no child.
fn item_holder(vfs: &dyn Vfs, model: &str) -> Option<Vec3> {
    let bytes = vfs.read(&VfsPath::new(model).ok()?).ok()?;
    let model = ss2_format_mdl::Model::from_bytes(&bytes).ok()?;
    let child = model.children.first()?;
    let slot = crate::model_attach::slot_at_rest(vfs, &model, child)?;
    Some(slot.w_axis.truncate()).filter(|v| v.is_finite())
}

/// The name of the tool file at `path` without its folder and extension (`NeanderthalShield`).
#[must_use]
pub fn tool_id(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.')
        .map_or(name, |(stem, _)| stem)
        .to_string()
}

/// A shield of a parameter file (`CShieldDescription`): the tool that covers a mechanism part.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Shield {
    /// `sd_idShieldTool`: the [`ToolSpec::id`] of the tool; empty for a part that is armour of
    /// its own (the pyramid boss).
    pub tool: String,
    /// `sd_idShieldPart`, as [`crate::hull::part_id`].
    pub part: u64,
}

/// What a puppet parameter file says about tools.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Loadout {
    /// The tools it holds from the start (`pp_amtMountedTools`, `docs/re/mounted-tools.md`).
    pub mounted: Vec<Arc<ToolSpec>>,
    /// Its shields (`pbp_asdShields`).
    pub shields: Vec<Shield>,
    /// Its throw descriptions by name (`pp_atdThrowDescs`).
    pub(crate) throws: Vec<(String, ThrowDescription)>,
}

impl Loadout {
    /// Read the parameter file at `params`; `None` when it cannot be read. The mounted tools'
    /// files are read through `tool` (so each is read once).
    #[must_use]
    pub fn read(
        vfs: &dyn Vfs,
        params: &str,
        tool: &mut dyn FnMut(&str) -> Option<Arc<ToolSpec>>,
    ) -> Option<Self> {
        let bytes = vfs.read(&VfsPath::new(params).ok()?).ok()?;
        let params = EntityParams::from_bytes(&bytes).ok()?;
        let mounted = mounted_tool_paths(&params)
            .iter()
            .filter_map(|p| tool(p))
            .collect();
        let shields = nth_member(&params.root, "SPuppetParams", BODY_PARAMS_POS)
            .and_then(ParamValue::as_object)
            .and_then(|body| body.find("pbp_asdShields"))
            .and_then(ParamValue::as_list)
            .unwrap_or_default()
            .iter()
            .filter_map(ParamValue::as_object)
            .filter_map(|s| {
                let ident = |name: &str| match s.find(name) {
                    Some(ParamValue::Ident(id)) => Some(id.clone()),
                    _ => None,
                };
                Some(Shield {
                    tool: ident("sd_idShieldTool")?,
                    part: crate::hull::part_id(&ident("sd_idShieldPart")?),
                })
            })
            .collect();
        let throws = params
            .root
            .find("pp_atdThrowDescs")
            .and_then(ParamValue::as_list)
            .unwrap_or_default()
            .iter()
            .filter_map(ParamValue::as_object)
            .filter_map(ThrowDescription::from_object)
            .collect();
        Some(Self {
            mounted,
            shields,
            throws,
        })
    }

    /// The throw description `name` (ignoring ASCII case); the default ones when the file has
    /// none of that name (`docs/re/puppet-attacks.md` section 8 step 3).
    #[must_use]
    pub(crate) fn throw(&self, name: Option<&str>) -> ThrowDescription {
        name.and_then(|name| {
            self.throws
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, d)| *d)
        })
        .unwrap_or(ThrowDescription::DEFAULT)
    }
}

/// The `.ctl` paths of the tools a parameter file mounts (`pp_amtMountedTools`,
/// `docs/re/mounted-tools.md` section 2): a record's tool file, or the tool its identifier names
/// in the `Tools` folder.
#[must_use]
pub fn mounted_tool_paths(params: &EntityParams) -> Vec<String> {
    let Some(records) = params
        .root
        .find("pp_amtMountedTools")
        .and_then(ParamValue::as_list)
    else {
        return Vec::new();
    };
    records
        .iter()
        .filter_map(ParamValue::as_object)
        .filter_map(|record| {
            if let Some(file) = record.find("mt_pctTool").and_then(ParamValue::as_file) {
                return Some(file.to_string());
            }
            match record.find("mt_idTool") {
                Some(ParamValue::Ident(id)) if !id.is_empty() => {
                    Some(format!("Content/SeriousSam2/Databases/Tools/{id}.ctl"))
                }
                _ => None,
            }
        })
        .collect()
}

/// Where a held tool is in its life (module docs).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ToolState {
    /// Waiting to be drawn (0).
    ReadyToDraw,
    /// Its draw animation plays (1, 2): nothing shows before macro tick `event`, then it grows
    /// to full size over `period` seconds.
    Drawing {
        /// The macro tick of the clip's draw-tool event.
        event: u64,
        /// The event's period, seconds.
        period: f32,
    },
    /// In the hand (3).
    Drawn,
    /// Told to leave the hand (12): at `target` (else at random) with the thrower's throw
    /// description `description`.
    ReadyToThrow {
        /// What it is thrown at.
        target: Option<EntityId>,
        /// The throw description the script named.
        description: Option<String>,
    },
    /// Its throw animation plays (13): it leaves the hand at macro tick `detach`, from `hand`
    /// (the tool's attachment in model space as the clip has it then).
    Throwing {
        /// The macro tick of the clip's detach-tool event.
        detach: u64,
        /// What it is thrown at.
        target: Option<EntityId>,
        /// The throw description.
        description: Option<String>,
        /// Where the hand is then.
        hand: Option<Placement>,
    },
    /// Its owner died: it flies off at macro tick `at`, from `hand`.
    FallingOff {
        /// The macro tick of the death clip's death-tools event.
        at: u64,
        /// Where the hand is then.
        hand: Option<Placement>,
    },
}

/// A tool in a character's hand.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HeldTool {
    /// The tool.
    pub spec: Arc<ToolSpec>,
    /// Where it is in its life.
    pub state: ToolState,
    /// What it still soaks as a shield (`act_slHealth`, the tool's own at each attach).
    pub health: i32,
}

impl HeldTool {
    /// `spec` taken into a hand in `state`.
    #[must_use]
    pub fn new(spec: Arc<ToolSpec>, state: ToolState) -> Self {
        let health = spec.health;
        Self {
            spec,
            state,
            health,
        }
    }

    /// How big it shows at macro tick `now` (`tick_hz` ticks a second), from 0 to 1: nothing
    /// before its draw event, growing over the event's period.
    #[must_use]
    pub fn size(&self, now: u64, tick_hz: u32) -> f32 {
        match self.state {
            ToolState::ReadyToDraw => 0.0,
            ToolState::Drawing { event, period } => {
                if now < event {
                    0.0
                } else if period <= 0.0 {
                    1.0
                } else {
                    let seconds = (now - event) as f32 / tick_hz as f32;
                    (seconds / period).min(1.0)
                }
            }
            _ => 1.0,
        }
    }

    /// Whether it is on its way out of the hand.
    #[must_use]
    pub fn leaving(&self) -> bool {
        matches!(
            self.state,
            ToolState::ReadyToThrow { .. }
                | ToolState::Throwing { .. }
                | ToolState::FallingOff { .. }
        )
    }
}

/// The tools a character holds and what its parameter file says about them.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct HeldTools {
    /// In the order they were taken.
    pub tools: Vec<HeldTool>,
    /// Its parameter file's tools; `None` until it is read.
    pub loadout: Option<Arc<Loadout>>,
    /// The mounted tools were put in its hands.
    pub mounted: bool,
}

impl HeldTools {
    /// Whether its parameter file lists any shield (a part covered by a tool or armoured).
    #[must_use]
    pub fn has_shields(&self) -> bool {
        self.loadout.as_ref().is_some_and(|l| !l.shields.is_empty())
    }

    /// Whether a part of it is armour of its own (a shield with no tool: the Pyramid's doors,
    /// T09-020g).
    #[must_use]
    pub fn has_armour(&self) -> bool {
        self.loadout
            .as_ref()
            .is_some_and(|l| l.shields.iter().any(|s| s.tool.is_empty()))
    }

    /// The held tool read from `path` (ignoring ASCII case), one still in the hand before one on
    /// its way out.
    #[must_use]
    pub fn get(&self, path: &str) -> Option<&HeldTool> {
        let index = self.index_of(path)?;
        self.tools.get(index)
    }

    /// [`Self::get`], to change.
    pub fn get_mut(&mut self, path: &str) -> Option<&mut HeldTool> {
        let index = self.index_of(path)?;
        self.tools.get_mut(index)
    }

    fn index_of(&self, path: &str) -> Option<usize> {
        let same = |t: &HeldTool| t.spec.path.eq_ignore_ascii_case(path);
        self.tools
            .iter()
            .position(|t| same(t) && !t.leaving())
            .or_else(|| self.tools.iter().position(same))
    }

    /// Put the parameter file's mounted tools in the hands, drawn (`MountDefaultTools`: at once,
    /// no events), the first time a loadout is known.
    pub fn mount(&mut self) {
        if self.mounted {
            return;
        }
        let Some(loadout) = self.loadout.clone() else {
            return;
        };
        self.mounted = true;
        for spec in &loadout.mounted {
            self.take(spec.clone(), ToolState::Drawn);
        }
    }

    /// Take `spec` in its limb in `state`; a tool already there that is not on its way out goes
    /// at once (module docs, stand-in). Nothing happens when the same tool is in the hand
    /// already (`AddDesiredTool`); `false` then.
    pub fn take(&mut self, spec: Arc<ToolSpec>, state: ToolState) -> bool {
        if self.get(&spec.path).is_some_and(|t| !t.leaving()) {
            return false;
        }
        self.tools
            .retain(|t| t.leaving() || !t.spec.limb.eq_ignore_ascii_case(&spec.limb));
        self.tools.push(HeldTool::new(spec, state));
        true
    }

    /// A hit of `amount` on mechanism part `part` (`OnReceiveDamage`'s shield part,
    /// `docs/re/puppet-tools.md` section 6): `true` when a shield soaks it all. A shield whose
    /// health is gone is told to leave the hand. A part that is armour of its own (an empty tool
    /// name: the Pyramid's doors, hole and body) takes nothing, ever (T09-020g; its doors swing
    /// out of the way while they are open, [`crate::entities::PuppetRuntime::moved_parts`]).
    pub fn shield_soaks(&mut self, part: u64, amount: f32) -> bool {
        if part == 0 {
            return false;
        }
        let Some(loadout) = &self.loadout else {
            return false;
        };
        let Some(shield) = loadout.shields.iter().find(|s| s.part == part) else {
            return false;
        };
        if shield.tool.is_empty() {
            return true;
        }
        let Some(tool) = self
            .tools
            .iter_mut()
            .find(|t| t.spec.id.eq_ignore_ascii_case(&shield.tool))
        else {
            return false;
        };
        if tool.health < 1 {
            return true;
        }
        tool.health = (tool.health as f32 - amount.max(0.0)) as i32;
        if tool.health < 1 && !tool.leaving() {
            tool.state = ToolState::ReadyToThrow {
                target: None,
                description: None,
            };
        }
        true
    }
}

/// How a tool flies off without a target (`CLaunchVelocities::CalculateLaunchVelocities`,
/// `docs/re/projectile-classes.md` section 8.1): a speed, a heading and a pitch drawn in that
/// order within the tool's ranges give the velocity in `frame` (the tool's attachment when its
/// launch is relative to it, else the character's placement; forward is -Z), and three turning
/// speeds (degrees a second, heading, pitch, bank) the spin, radians a second about `frame`'s
/// Y, X and Z axes.
#[must_use]
pub fn random_launch(launch: &LaunchVelocities, frame: Quat, rolls: &mut Rolls) -> (Vec3, Vec3) {
    let speed = rolls.between(launch.min_velocity, launch.max_velocity);
    let heading = rolls
        .between(launch.min_heading, launch.max_heading)
        .to_radians();
    let pitch = rolls
        .between(launch.min_pitch, launch.max_pitch)
        .to_radians();
    let local = Vec3::new(
        -pitch.cos() * heading.sin(),
        pitch.sin(),
        -pitch.cos() * heading.cos(),
    ) * speed;
    let h = rolls
        .between(launch.min_rotation_h, launch.max_rotation_h)
        .to_radians();
    let p = rolls
        .between(launch.min_rotation_p, launch.max_rotation_p)
        .to_radians();
    let b = rolls
        .between(launch.min_rotation_b, launch.max_rotation_b)
        .to_radians();
    (frame * local, frame * Vec3::new(p, h, b))
}

/// A tool that flew off a character as a piece of debris, for the presentation to throw.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FlungTool {
    /// The tool's model.
    pub model: String,
    /// Where it left the hand.
    pub position: Vec3,
    /// How it was turned then.
    pub rotation: Quat,
    /// Its size.
    pub stretch: f32,
    /// How fast it flies.
    pub velocity: Vec3,
    /// How fast it turns, radians a second about each axis.
    pub spin: Vec3,
    /// How long it lasts, seconds.
    pub life: f32,
}

/// A tool of `limb` read from `path` with no animations, no creator and no launch (tests).
#[cfg(test)]
pub(crate) fn test_spec(path: &str, limb: &str) -> ToolSpec {
    ToolSpec {
        path: path.to_string(),
        id: tool_id(path),
        limb: limb.to_string(),
        health: -1,
        thrown_when_owner_dies: false,
        draw: String::new(),
        throw: String::new(),
        attachment: String::new(),
        bone: String::new(),
        launch: LaunchVelocities {
            relative_to_attachment: false,
            min_velocity: 0.0,
            max_velocity: 0.0,
            min_heading: 0.0,
            max_heading: 0.0,
            min_pitch: 0.0,
            max_pitch: 0.0,
            min_rotation_h: 0.0,
            max_rotation_h: 0.0,
            min_rotation_p: 0.0,
            max_rotation_p: 0.0,
            min_rotation_b: 0.0,
            max_rotation_b: 0.0,
        },
        creator: ToolCreator::None,
        model: None,
        stretch: 1.0,
        stretch_with_owner: true,
        holder: Vec3::ZERO,
    }
}

#[cfg(test)]
#[path = "puppet_tools_tests.rs"]
mod tests;

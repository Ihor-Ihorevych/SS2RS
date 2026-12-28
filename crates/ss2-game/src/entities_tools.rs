//! The world's side of the character tools (roadmap T09-215, `docs/re/puppet-tools.md`; the
//! rules are in [`crate::puppet_tools`]): drawing a tool a script names with its draw animation,
//! throwing one from the hand at its throw animation's detach event, the shield that leaves the
//! hand when its health is gone, and the tools a dead character's death clip throws off.
//!
//! A tool's animation plays over what the character plays (the macro layer the app draws,
//! [`GameplayWorld::macro_animations`]); its events come from the clip's own event list
//! ([`crate::model_clips::BlastKind`]), timed on the macro clock.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_sim::EntityId;
use ss2_vfs::Vfs;

use super::replica::kind_hash;
use super::{GameplayWorld, TRIGGER_TICK_HZ, ThrowDescription, ToolThrow};
use crate::debris::Rolls;
use crate::model_attach::Placement;
use crate::model_clips::{BlastEvent, BlastKind};
use crate::puppet_tools::{FlungTool, HeldTool, ToolCreator, ToolSpec, ToolState, random_launch};
use crate::triggers::GameEvent;

/// What the tools of a dead character do (`ThrowDeathTools`).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct BodyTools {
    /// What it held when it died.
    tools: Vec<HeldTool>,
    /// The macro tick of its death clip's death-tools event; `None`: they stay on the body.
    falls_at: Option<u64>,
    /// Where the model's attachments are at that event, in model space.
    places: Vec<(String, Placement)>,
}

/// The world's tools.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct ToolsWorld {
    /// Every tool file read, by its path in lower case.
    pub(super) specs: BTreeMap<String, Arc<ToolSpec>>,
    /// What the bodies hold, by the dead character.
    bodies: BTreeMap<EntityId, BodyTools>,
    /// Tools that flew off as debris, for the presentation.
    pub(super) flung: Vec<FlungTool>,
    /// Throws at random so far (each draws its own numbers).
    launches: u64,
}

/// What [`GameplayWorld::draw_tool`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Drawn {
    /// The tool is being drawn.
    Started,
    /// It was in the hand already, or the character is gone: nothing happens.
    Held,
    /// Its file was not read.
    Unknown,
}

/// `seconds` on the macro clock.
pub(super) fn ticks(seconds: f32) -> u64 {
    (f64::from(seconds.max(0.0)) * f64::from(TRIGGER_TICK_HZ)).round() as u64
}

/// The rotation of a model-to-world matrix that may carry a stretch.
fn rotation_of(m: &Mat4) -> Quat {
    m.to_scale_rotation_translation().1
}

/// The placement called `name` (ignoring ASCII case) among `places`.
fn place_in(places: &[(String, Placement)], name: &str) -> Option<Placement> {
    places
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, p)| *p)
}

impl GameplayWorld {
    /// Read the tool file at `path` once (the level's scripts' tools).
    pub(super) fn load_tool_spec(&mut self, vfs: &dyn Vfs, path: &str) {
        let key = path.to_ascii_lowercase();
        if !self.tools.specs.contains_key(&key)
            && let Some(spec) = ToolSpec::read(vfs, path)
        {
            self.tools.specs.insert(key, Arc::new(spec));
        }
    }

    /// Know the tools `specs` (the parameter files' mounted tools; tests).
    pub(super) fn add_tool_specs(&mut self, specs: impl IntoIterator<Item = Arc<ToolSpec>>) {
        for spec in specs {
            self.tools
                .specs
                .entry(spec.path.to_ascii_lowercase())
                .or_insert(spec);
        }
    }

    /// Know the tool `spec` (tests and callers that read the file themselves).
    pub fn set_tool_spec(&mut self, spec: ToolSpec) {
        self.add_tool_specs([Arc::new(spec)]);
    }

    /// Every tool file read (`.ctl` paths): what the presentation may have to draw in a hand.
    #[must_use]
    pub fn tool_paths(&self) -> Vec<String> {
        self.tools.specs.values().map(|s| s.path.clone()).collect()
    }

    /// The tools in the hands of character `id`, living or dead, with how big each shows from 0
    /// to 1 (a tool being drawn grows; one not grown yet is left out).
    #[must_use]
    pub fn held_tools(&self, id: EntityId) -> Vec<(String, f32)> {
        if let Some(p) = self.puppets.get(&id).filter(|p| p.alive) {
            let now = self.anims.clock;
            return p
                .tools
                .tools
                .iter()
                .map(|t| (t.spec.path.clone(), t.size(now, TRIGGER_TICK_HZ)))
                .filter(|(_, size)| *size > 0.0)
                .collect();
        }
        self.tools.bodies.get(&id).map_or_else(Vec::new, |b| {
            b.tools.iter().map(|t| (t.spec.path.clone(), 1.0)).collect()
        })
    }

    /// The tools that show in the hands of character `p`, for the co-op players (T08-089): the [`kind_hash`] of
    /// each file.
    pub(super) fn tools_net(&self, p: &super::PuppetRuntime) -> Vec<u32> {
        let now = self.anims.clock;
        p.tools
            .tools
            .iter()
            .filter(|t| p.alive && t.size(now, TRIGGER_TICK_HZ) > 0.0)
            .map(|t| kind_hash(&t.spec.path))
            .collect()
    }

    /// The same for the bodies of the dead that still hold something, by the dead character.
    pub(super) fn body_tools_net(&self) -> Vec<(EntityId, Vec<u32>)> {
        let hashes = |b: &BodyTools| b.tools.iter().map(|t| kind_hash(&t.spec.path)).collect();
        self.tools
            .bodies
            .iter()
            .map(|(&id, b)| (id, hashes(b)))
            .collect()
    }

    /// The tools `net` names, in the hand; one this world has no file of is left out.
    fn tools_of_net(&self, net: &[u32]) -> Vec<HeldTool> {
        net.iter()
            .filter_map(|hash| {
                let spec = self
                    .tools
                    .specs
                    .values()
                    .find(|s| kind_hash(&s.path) == *hash)?;
                Some(HeldTool::new(spec.clone(), ToolState::Drawn))
            })
            .collect()
    }

    /// Character `id` of a co-op client holds what the host says, `net` ([`Self::tools_net`]).
    ///
    /// **Stand-in:** a tool being drawn is there at once at its full size, where the host's grows.
    pub(super) fn tools_follow(&mut self, id: EntityId, net: &[u32]) {
        let same = self
            .puppets
            .get(&id)
            .is_none_or(|p| self.tools_net(p) == net && p.tools.tools.len() == net.len());
        if same {
            return;
        }
        let tools = self.tools_of_net(net);
        if let Some(p) = self.puppets.get_mut(&id) {
            p.tools.tools = tools;
            // What it holds is the host's from now on.
            p.tools.mounted = true;
        }
    }

    /// The bodies of a co-op client hold what the host's do, `net` ([`Self::body_tools_net`]).
    pub(super) fn body_tools_follow(&mut self, net: &[(EntityId, Vec<u32>)]) {
        if self.body_tools_net() == net {
            return;
        }
        self.tools.bodies = net
            .iter()
            .map(|(id, tools)| {
                let body = BodyTools {
                    tools: self.tools_of_net(tools),
                    falls_at: None,
                    places: Vec::new(),
                };
                (*id, body)
            })
            .collect();
    }

    /// The tools that flew off as debris since the last call.
    pub(crate) fn take_flung_tools(&mut self) -> Vec<FlungTool> {
        std::mem::take(&mut self.tools.flung)
    }

    /// The throw description `name` of character `from`: its parameter file's, else the shared
    /// stand-in table when the file was not read ([`ThrowDescription::named`]).
    pub(crate) fn throw_description(&self, from: EntityId, name: Option<&str>) -> ThrowDescription {
        match self
            .puppets
            .get(&from)
            .and_then(|p| p.tools.loadout.as_ref())
        {
            Some(loadout) => loadout.throw(name),
            None => ThrowDescription::named(name),
        }
    }

    /// `macDrawTool(tool)`: character `id` takes the tool at `path` in its hand and draws it.
    pub(super) fn draw_tool(&mut self, id: EntityId, path: &str) -> Drawn {
        let Some(spec) = self.tools.specs.get(&path.to_ascii_lowercase()).cloned() else {
            return Drawn::Unknown;
        };
        let Some(p) = self.puppets.get_mut(&id).filter(|p| p.alive) else {
            return Drawn::Held;
        };
        if !p.tools.take(spec, ToolState::ReadyToDraw) {
            return Drawn::Held;
        }
        self.step_tools(id);
        Drawn::Started
    }

    /// `macStoreTool(tool)`: character `id` puts the tool at `path` away, so that it shows no
    /// more and a later `macDrawTool` draws it again. One on its way out of the hand goes on.
    pub(super) fn store_tool(&mut self, id: EntityId, path: &str) {
        if let Some(p) = self.puppets.get_mut(&id) {
            p.tools
                .tools
                .retain(|t| t.leaving() || !t.spec.path.eq_ignore_ascii_case(path));
        }
    }

    /// `ThrowTool`: character `id` throws the tool at `path` it holds, at `target` with its throw
    /// description `description`. `false` when it holds no such tool.
    pub(super) fn throw_held_tool(
        &mut self,
        id: EntityId,
        path: &str,
        target: Option<EntityId>,
        description: Option<String>,
    ) -> bool {
        let Some(tool) = self
            .puppets
            .get_mut(&id)
            .filter(|p| p.alive)
            .and_then(|p| p.tools.get_mut(path))
        else {
            return false;
        };
        if !tool.leaving() {
            tool.state = ToolState::ReadyToThrow {
                target,
                description,
            };
            self.step_tools(id);
        }
        true
    }

    /// The macro clock moved on: every tool that is being drawn or thrown goes on, and the death
    /// clips' events throw the bodies' tools off.
    pub(super) fn tools_advance(&mut self) {
        let busy: Vec<EntityId> = self
            .puppets
            .values()
            .filter(|p| p.alive && p.tools.tools.iter().any(|t| t.state != ToolState::Drawn))
            .map(|p| p.entity)
            .collect();
        for id in busy {
            self.step_tools(id);
        }
        let now = self.anims.clock;
        let due: Vec<EntityId> = self
            .tools
            .bodies
            .iter()
            .filter(|(_, b)| b.falls_at.is_some_and(|at| at <= now))
            .map(|(&id, _)| id)
            .collect();
        for id in due {
            self.throw_death_tools(id);
        }
        if !self.tools.bodies.is_empty() {
            let corpses: BTreeSet<EntityId> = self.corpses.iter().map(|c| c.entity).collect();
            self.tools.bodies.retain(|id, _| corpses.contains(id));
        }
    }

    /// Character `id` died and leaves a body that plays `clip`: its tools stay on the body, and
    /// the clip's death-tools event throws off those whose file says so.
    pub(super) fn tools_on_death(&mut self, id: EntityId, clip: Option<&str>) {
        let Some(p) = self.puppets.get_mut(&id) else {
            return;
        };
        // A tool still being drawn or thrown is held as it is (the death clip replaces those).
        let tools: Vec<HeldTool> = std::mem::take(&mut p.tools.tools)
            .into_iter()
            .map(|mut t| {
                t.state = ToolState::Drawn;
                t
            })
            .collect();
        if tools.is_empty() {
            return;
        }
        let params = p.model_params().map(str::to_owned);
        let event = clip.and_then(|clip| {
            let (clips, _) = self.anims.puppet_clips.get(params.as_deref()?)?;
            let (found, _) = clips.clip_info(clip)?;
            found
                .blasts
                .iter()
                .find(|e| e.kind == BlastKind::DeathTools)
                .cloned()
        });
        let now = self.anims.clock;
        self.tools.bodies.insert(
            id,
            BodyTools {
                tools,
                falls_at: event.as_ref().map(|e| now + ticks(e.seconds)),
                places: event.map(|e| e.places).unwrap_or_default(),
            },
        );
    }

    /// Character `id` burst apart (`DoExplode`): every tool whose file says so flies off.
    pub(super) fn tools_on_explode(&mut self, id: EntityId) {
        let Some(p) = self.puppets.get_mut(&id) else {
            return;
        };
        let tools = std::mem::take(&mut p.tools.tools);
        let owner = (
            p.world_from_model(),
            p.model_params().map(str::to_owned),
            p.puppet_stretch(),
        );
        for tool in tools {
            if tool.spec.thrown_when_owner_dies {
                self.launch_tool(id, owner.clone(), &tool.spec, None, None, None);
            }
        }
    }

    /// The body of character `id` burst apart by a hit (T09-309): the tools it still holds, those
    /// whose file says so, fly off as they do from a character that bursts as it dies.
    pub(super) fn tools_on_corpse_burst(
        &mut self,
        id: EntityId,
        owner: (Mat4, Option<String>, f32),
    ) {
        let Some(body) = self.tools.bodies.remove(&id) else {
            return;
        };
        for tool in body.tools {
            if tool.spec.thrown_when_owner_dies {
                self.launch_tool(id, owner.clone(), &tool.spec, None, None, None);
            }
        }
    }

    /// Move the tools of character `id` on (module docs of [`crate::puppet_tools`]).
    fn step_tools(&mut self, id: EntityId) {
        let now = self.anims.clock;
        let Some(p) = self.puppets.get_mut(&id) else {
            return;
        };
        let tools = std::mem::take(&mut p.tools.tools);
        let params = p.model_params().map(str::to_owned);
        let mut kept = Vec::with_capacity(tools.len());
        let mut events = Vec::new();
        for mut tool in tools {
            match tool.state.clone() {
                ToolState::ReadyToDraw => {
                    match self.tool_clip(params.as_deref(), &tool.spec.draw, BlastKind::DrawTool) {
                        Some((clip, seconds, event)) => {
                            self.play_tool_clip(id, &clip, seconds);
                            tool.state = ToolState::Drawing {
                                event: now + ticks(event.seconds),
                                period: event.period,
                            };
                        }
                        None => {
                            tool.state = ToolState::Drawn;
                            events.push("ToolDrawn");
                        }
                    }
                }
                ToolState::Drawing { event, period } => {
                    if now > event + ticks(period) {
                        tool.state = ToolState::Drawn;
                        events.push("ToolDrawn");
                    }
                }
                ToolState::ReadyToThrow {
                    target,
                    description,
                } => {
                    match self.tool_clip(params.as_deref(), &tool.spec.throw, BlastKind::DetachTool)
                    {
                        Some((clip, seconds, event)) => {
                            self.play_tool_clip(id, &clip, seconds);
                            tool.state = ToolState::Throwing {
                                detach: now + ticks(event.seconds),
                                target,
                                description,
                                hand: event.place(&tool.spec.attachment),
                            };
                        }
                        None => {
                            self.launch_held(id, &tool.spec, target, description, None);
                            events.push("ToolThrown");
                            continue;
                        }
                    }
                }
                ToolState::Throwing {
                    detach,
                    target,
                    description,
                    hand,
                } if now >= detach => {
                    self.launch_held(id, &tool.spec, target, description, hand);
                    events.push("ToolThrown");
                    continue;
                }
                _ => {}
            }
            kept.push(tool);
        }
        if let Some(p) = self.puppets.get_mut(&id) {
            p.tools.tools = kept;
        }
        for name in events {
            self.triggers.send_after(
                GameEvent::Named {
                    name: name.to_string(),
                    object: Some(id),
                },
                0.0,
                TRIGGER_TICK_HZ,
            );
        }
    }

    /// The clip a tool animation term of the character with parameter file `params` plays, its
    /// length and its first event of `kind`; `None` when the model's clips are not known, the
    /// term is empty or names no clip of the model, or the clip has no such event (the tool's
    /// step then happens at once).
    pub(super) fn tool_clip(
        &self,
        params: Option<&str>,
        term: &str,
        kind: BlastKind,
    ) -> Option<(String, f32, BlastEvent)> {
        if term.is_empty() {
            return None;
        }
        let (clips, _) = self.anims.puppet_clips.get(params?)?;
        // Every tool term of the data resolves to one clip; the first that exists is played.
        let resolution = clips.resolve(term);
        let alternative = resolution
            .alternatives
            .iter()
            .find(|a| a.seconds.is_some())?;
        let event = alternative.blasts.iter().find(|e| e.kind == kind)?.clone();
        Some((alternative.clip.clone(), alternative.seconds?, event))
    }

    /// The tool `spec` leaves the hand of living character `id` from `hand` (model space; `None`:
    /// where the tool's slot is at rest).
    fn launch_held(
        &mut self,
        id: EntityId,
        spec: &ToolSpec,
        target: Option<EntityId>,
        description: Option<String>,
        hand: Option<Placement>,
    ) {
        let Some(p) = self.puppets.get(&id) else {
            return;
        };
        let (m, params, stretch) = (
            p.world_from_model(),
            p.model_params().map(str::to_owned),
            p.puppet_stretch(),
        );
        self.launch_tool(id, (m, params, stretch), spec, target, description, hand);
    }

    /// `LaunchTool`: the tool `spec` of character `id` (its model-to-world matrix, parameter file
    /// and stretch) leaves its hand at `hand`: at `target` as the play session throws it, else at
    /// random, becoming what its creator makes.
    fn launch_tool(
        &mut self,
        id: EntityId,
        (m, params, stretch): (Mat4, Option<String>, f32),
        spec: &ToolSpec,
        target: Option<EntityId>,
        description: Option<String>,
        hand: Option<Placement>,
    ) {
        let hand = hand.or_else(|| {
            let (clips, _) = self.anims.puppet_clips.get(params.as_deref()?)?;
            clips.rest_attachment(&spec.attachment)
        });
        let turned = rotation_of(&m);
        let (mut origin, rotation) = match hand {
            Some(h) => (m.transform_point3(h.position), turned * h.rotation),
            None => (m.transform_point3(Vec3::Y), turned),
        };
        // The tool's size, and its owner's too when the tool says so.
        let size = spec.stretch
            * if spec.stretch_with_owner {
                stretch
            } else {
                1.0
            };
        if matches!(spec.creator, ToolCreator::Item { .. }) {
            // The item is made so that the slot holding its model is where the tool was: its
            // origin that far below the hand (the tool is straightened up when thrown, and the
            // item is made unturned).
            origin -= spec.holder * size;
        }
        if let Some(target) = target {
            if let Some(what) = self.thrown_tool_of(&spec.path) {
                self.push_tool_throw(ToolThrow {
                    from: id,
                    target,
                    tool: spec.path.clone(),
                    what,
                    description,
                    origin: Some(origin),
                    stretch: size,
                });
            }
            return;
        }
        self.tools.launches += 1;
        let mut rolls = Rolls::seeded(
            id.to_u64()
                .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                .wrapping_add(self.tools.launches),
        );
        let frame = if spec.launch.relative_to_attachment {
            rotation
        } else {
            turned
        };
        let (velocity, spin) = random_launch(&spec.launch, frame, &mut rolls);
        match &spec.creator {
            ToolCreator::Item { class, model } => {
                match self.throw_item(class, model.as_deref(), origin, velocity) {
                    Some(item) => self.set_item_stretch(item, size),
                    None => tracing::warn!(class, "a dropped tool's item class is unknown"),
                }
            }
            ToolCreator::Debris { life } => {
                if let Some(model) = &spec.model {
                    self.tools.flung.push(FlungTool {
                        model: model.clone(),
                        position: origin,
                        rotation,
                        stretch: size,
                        velocity,
                        spin,
                        life: *life,
                    });
                }
            }
            ToolCreator::Projectile | ToolCreator::None => {}
        }
    }

    /// `ThrowDeathTools`: the body of `id` throws off every tool whose file says so, at random.
    /// The walk skips the tool moved into the place of one thrown (the original's walk does: of
    /// a neanderthal's shield and club, the club stays on the body).
    fn throw_death_tools(&mut self, id: EntityId) {
        let Some(mut body) = self.tools.bodies.remove(&id) else {
            return;
        };
        body.falls_at = None;
        let Some(corpse) = self.corpses.iter().find(|c| c.entity == id) else {
            return;
        };
        let owner = (
            corpse.world_from_model(),
            corpse.params_path.clone(),
            corpse.stretch,
        );
        let mut i = 0;
        while i < body.tools.len() {
            if body.tools[i].spec.thrown_when_owner_dies {
                let spec = body.tools[i].spec.clone();
                let hand = place_in(&body.places, &spec.attachment);
                self.launch_tool(id, owner.clone(), &spec, None, None, hand);
                body.tools.swap_remove(i);
            }
            i += 1;
        }
        self.tools.bodies.insert(id, body);
    }
}

#[cfg(test)]
#[path = "entities_tools_tests.rs"]
mod tests;

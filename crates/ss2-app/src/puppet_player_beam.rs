//! The beam gun's beam as every view but the player's own sees it (T09-730): the model of [`crate::beam_view`] in the
//! world, while another player or Sam before the camera fires.
//!
//! The original places a second model of the beam where the damage ray is. **Stand-ins:** the beam starts at the
//! front of the gun in the hand, not at the ray's start between the eyes (the gun's model has no slot for its barrel:
//! the front is the end of its shape farthest from the grip), and it ends where the player looks at the static level: what stops the ray otherwise is
//! known only where the shot is made. Another player's beam goes on for as long as the replicated shots keep coming.

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_game::beam_gun::BEAM_GUN;
use ss2_game::play::PlayerInfo;
use ss2_physics::query::SpatialQuery;

use super::*;
use crate::beam_view::BeamModel;
use crate::load_ahead::memo;

/// The longest beam, metres (`bwp_fMaxRange` in single player and co-op).
const RANGE: f32 = 100.0;
/// How long another player's beam stays after the last word of a shot, seconds: a held trigger is told of every
/// [`ss2_game::play::coop_replication::FIRE_REPEAT`].
const HOLD: f32 = 0.35;
/// The eyes over the feet, standing and crouched, metres.
const EYES: (f32, f32) = (1.6, 1.0);

/// A beam that is on, on the animation clock.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BeamOn {
    /// Its first moment.
    since: f32,
    /// Its last, unless there is word of another shot.
    until: f32,
}

/// The beams of one body: of the gun in the right hand and of that in the left (T09-936).
#[derive(Default)]
pub(super) struct BodyBeam {
    on: [Option<BeamOn>; 2],
}

/// What the beams of all the bodies are made of, read with the gun ([`super::preload_held`]).
#[derive(Default)]
pub(super) struct BeamParts {
    /// `Some(None)` when it cannot be read.
    model: Option<Option<Arc<BeamModel>>>,
    /// The front of each gun in its own space, by the tool's path.
    fronts: BTreeMap<String, Vec3>,
}

/// The names they are set aside under by a plan; the front of a gun with the tool's path.
const MODEL: &str = "beam model";
const FRONT: &str = "gun front";

/// Read them for the step that needs them.
pub(super) fn plan_beam(vfs: &dyn Vfs, tools: &[String], out: &mut Prepared) {
    out.put(MODEL, "", crate::viewmodel::beam_model(vfs));
    for tool in tools {
        let front = gun_front(vfs, tool).unwrap_or_default();
        out.put(FRONT, &crate::load_ahead::key_of(tool), front);
    }
}

impl PlayerParts {
    fn beam_model(&mut self, vfs: &dyn Vfs) -> Option<Arc<BeamModel>> {
        let read = || memo(MODEL, "", || crate::viewmodel::beam_model(vfs));
        let model = &mut self.beam.model;
        model.get_or_insert_with(|| read().map(Arc::new)).clone()
    }

    fn front_of(&mut self, vfs: &dyn Vfs, tool: &str) -> Vec3 {
        *self.beam.fronts.entry(tool.to_owned()).or_insert_with(|| {
            memo(FRONT, &crate::load_ahead::key_of(tool), || {
                gun_front(vfs, tool).unwrap_or_default()
            })
        })
    }

    /// Picture `i` of the beam's model on the GPU, for one world generation.
    fn beam_picture(
        &mut self,
        renderer: &mut Renderer,
        model: &BeamModel,
        i: u32,
    ) -> Option<TextureHandle> {
        let data = model.textures.get(i as usize)?;
        *self
            .pictures(renderer)
            .entry(format!("<beam {i}>"))
            .or_insert_with(|| {
                renderer
                    .supports(data.format)
                    .then(|| renderer.create_texture_whole(data).ok())
                    .flatten()
            })
    }

    /// Have the beam of a gun held by `tools`: read and on the GPU.
    pub(super) fn preload_beam(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        tools: &[String],
    ) {
        for tool in tools {
            self.front_of(vfs, tool);
        }
        if let Some(model) = self.beam_model(vfs) {
            for i in 0..model.textures.len() as u32 {
                self.beam_picture(renderer, &model, i);
            }
        }
    }
}

/// The middle of what is farthest from the origin (the grip) among `points`; the origin for none.
fn far_end(points: &[Vec3]) -> Vec3 {
    let far = points.iter().map(|p| p.length()).fold(0.0, f32::max);
    let end: Vec<Vec3> = points
        .iter()
        .copied()
        .filter(|p| p.length() >= far * 0.9)
        .collect();
    end.iter().sum::<Vec3>() / end.len().max(1) as f32
}

/// The front of the gun whose tool is at `ctl_path`.
fn gun_front(vfs: &dyn Vfs, ctl_path: &str) -> Option<Vec3> {
    let bytes = vfs.read(&VfsPath::new(ctl_path).ok()?).ok()?;
    let model = ss2_format_rsc::CharacterTool::from_bytes(&bytes)
        .ok()?
        .model?;
    let path = VfsPath::new(&model).ok()?;
    let built = load_standalone_model(vfs, &path, &LoadOptions::default()).ok()?;
    let vertices = built.model.parts.iter().flat_map(|p| &p.mesh.vertices);
    let points: Vec<Vec3> = vertices.map(|v| Vec3::from(v.position)).collect();
    Some(far_end(&points))
}

/// Where a beam from `gun` ends when the player of `info` looks along his view: at the static level, or at the
/// end of its range.
fn beam_end(world: &dyn SpatialQuery, info: &PlayerInfo) -> Vec3 {
    let eyes = if info.crouched { EYES.1 } else { EYES.0 };
    let eye = info.feet + Vec3::Y * eyes;
    let look = Quat::from_rotation_y(info.yaw) * Quat::from_rotation_x(info.pitch) * Vec3::NEG_Z;
    let far = crate::blob_shadow::ground_in(world)(eye, look, RANGE).map_or(RANGE, |hit| hit.0);
    eye + look * far
}

/// The model's place and length for a beam between two points; the model runs along its own -Z.
fn between(from: Vec3, to: Vec3) -> Option<(Mat4, f32)> {
    let way = to - from;
    let length = way.length();
    let forward = way.try_normalize()?;
    let turn = Quat::from_rotation_arc(Vec3::NEG_Z, forward);
    Some((Mat4::from_rotation_translation(turn, from), length))
}

impl PlayerBody {
    /// The beam of the gun in the local player's right or `left` hand came on at `time`, or went off.
    pub(crate) fn beam_switched(&mut self, left: bool, on: bool, time: f32) {
        self.beam.on[usize::from(left)] = on.then_some(BeamOn {
            since: time,
            until: f32::INFINITY,
        });
    }

    /// Word at `time` that another player fires `weapon`: a beam gun's beam is on `delay` seconds after the first (the
    /// gun turns up to speed), and stays with every further one. The word does not say which hand fired: a shot of the gun in
    /// his other hand leaves the beam alone (T09-936: it went out with every one), and with two beam guns both are on.
    pub(crate) fn remote_beam(&mut self, weapon: u16, time: f32, delay: f32) {
        if weapon != BEAM_GUN {
            let holds = |(right, left, _)| [right, left].contains(&Some(BEAM_GUN));
            if !self.tools_for.is_some_and(holds) {
                self.beam.on = [None; 2];
            }
            return;
        }
        let running = self.beam.on[0].filter(|b| (b.since - delay..=b.until).contains(&time));
        self.beam.on = [Some(BeamOn {
            since: running.map_or(time + delay, |b| b.since),
            until: time + HOLD,
        }); 2];
    }

    /// The beam from each beam gun in his hands this frame, as world-space blended triangles; none while he is not
    /// drawn or does not fire. `world` is what stops it.
    pub(crate) fn beam_glow(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        cache: &mut PuppetModelCache,
        world: &dyn SpatialQuery,
        info: &PlayerInfo,
        time: f32,
    ) -> Vec<GlowRun> {
        let mut runs = Vec::new();
        let now = |on: Option<BeamOn>| on.filter(|b| (b.since..=b.until).contains(&time));
        let beams = self.beam.on.map(now);
        if beams == [None; 2] {
            return runs;
        }
        let Some((right, left, false)) = self.tools_for.filter(|_| self.shown && info.alive) else {
            return runs;
        };
        let end = beam_end(world, info);
        let mut guns = Vec::new();
        for ((weapon, tool), on) in [right, left].iter().zip(self.hands.clone()).zip(beams) {
            let (Some(tool), Some(on)) = (tool.filter(|_| *weapon == Some(BEAM_GUN)), on) else {
                continue;
            };
            let front = cache.players.front_of(vfs, &tool);
            if let Some((gun, _)) = self.tool_world(cache, &tool) {
                let way = between(gun.transform_point3(front), end);
                guns.extend(way.map(|(place, length)| (place, length, on.since)));
            }
        }
        if let Some(model) = &cache.players.beam_model(vfs) {
            for (place, length, since) in guns {
                for draw in model.draws(place, length, time - since) {
                    let texture = draw
                        .texture
                        .and_then(|i| cache.players.beam_picture(renderer, model, i));
                    runs.push(GlowRun {
                        tiled: true,
                        texture,
                        blend: draw.blend,
                        vertices: draw.vertices,
                    });
                }
            }
        }
        runs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_players_beam_starts_late_and_lasts_while_the_shots_come() {
        let mut body = PlayerBody::for_other_player();
        body.remote_beam(BEAM_GUN, 10.0, 0.5);
        body.remote_beam(BEAM_GUN, 10.2, 0.5);
        body.remote_beam(BEAM_GUN, 10.4, 0.5);
        let on = body.beam.on[0].unwrap();
        assert_eq!(on.since, 10.5);
        assert!((on.until - (10.4 + HOLD)).abs() < 1e-5);
        // The trigger was let go: the next press turns the gun up again.
        body.remote_beam(BEAM_GUN, 12.0, 0.5);
        assert_eq!(body.beam.on[0].unwrap().since, 12.5);
        // Another weapon.
        body.remote_beam(6, 12.1, 0.5);
        assert_eq!(body.beam.on, [None; 2]);
    }

    /// T09-936: a teammate with the beam gun in one hand and another in the other had his beam put out by every shot of
    /// the other.
    #[test]
    fn a_shot_of_the_gun_in_the_other_hand_leaves_the_beam_on() {
        let mut body = PlayerBody::for_other_player();
        for hands in [(Some(BEAM_GUN), Some(6)), (Some(6), Some(BEAM_GUN))] {
            body.tools_for = Some((hands.0, hands.1, false));
            body.remote_beam(BEAM_GUN, 10.0, 0.0);
            body.remote_beam(6, 10.1, 0.0);
            let on = body.beam.on[0].expect("still on");
            assert!((on.since..=on.until).contains(&10.2));
        }
        // With the beam gun put away it goes out.
        body.tools_for = Some((Some(6), Some(6), false));
        body.remote_beam(6, 10.2, 0.0);
        assert_eq!(body.beam.on, [None; 2]);
    }

    /// T09-936: the two hands fire on their own.
    #[test]
    fn each_hand_has_a_beam_of_its_own() {
        let mut body = PlayerBody::default();
        body.beam_switched(true, true, 1.0);
        assert!(body.beam.on[0].is_none() && body.beam.on[1].is_some());
        body.beam_switched(false, true, 2.0);
        body.beam_switched(false, false, 3.0);
        assert!(body.beam.on[0].is_none() && body.beam.on[1].is_some());
    }

    #[test]
    fn the_front_of_a_gun_is_its_end_away_from_the_grip() {
        let gun = [
            Vec3::new(0.0, 0.1, 0.2),
            Vec3::ZERO,
            Vec3::new(0.1, 0.0, -1.0),
            Vec3::new(-0.1, 0.0, -1.0),
        ];
        assert!(far_end(&gun).abs_diff_eq(Vec3::NEG_Z, 1e-5));
        assert_eq!(far_end(&[]), Vec3::ZERO);
    }

    #[test]
    fn the_beam_runs_from_the_gun_to_the_end() {
        let (from, to) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 5.0, 7.0));
        let (place, length) = between(from, to).unwrap();
        assert!((length - 5.0).abs() < 1e-5);
        assert!(
            place
                .transform_point3(Vec3::NEG_Z * length)
                .abs_diff_eq(to, 1e-4)
        );
        assert_eq!(between(from, from), None);
    }
}

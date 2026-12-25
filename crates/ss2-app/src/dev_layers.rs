//! The developer's layers over the world (roadmap T10-134, T11-005): `r_debug physics` (the
//! collision triangles and moving colliders), `navigation` (the navigation mesh), `render` (the
//! level's lights) and `misc` (every entity, with its class and name), as lines and labels round
//! the camera; `culling` (the level's view boxes and what each hides now) and `audio` (the sounding
//! voices at their places); and the console's `inspect` (the entity looked at). Only with
//! `sv_cheats 1` in the single-player game. `net` (the other players and their links) is for a
//! co-op game.

use ss2_audio::Sounding;
use ss2_core::math::Vec3;
use ss2_game::physics_debug;
use ss2_game::play::PlaySession;
use ss2_physics::geometry::Aabb;
use ss2_physics::spatial::Layers;
use ss2_render_api::scene_data::{SceneLight, SceneLightKind};
use ss2_render_api::{Camera, DebugCategory, DebugColor, DebugDraw, Sphere};
use ss2_ui::{Color, DrawList, TextAlign, TextRun};
use ss2_world::scene::LevelScene;

/// How far round the camera a layer is drawn, metres.
const REACH: f32 = 25.0;
/// How far `inspect` looks, metres.
const INSPECT_REACH: f32 = 100.0;
/// The most entities marked at once, nearest first: more labels cannot be read.
const MARKED: usize = 40;
/// The colour of the sounding voices.
const VOICE: DebugColor = DebugColor([0, 220, 220, 255]);

/// What `inspect` says: the entity the view rests on.
pub(crate) fn inspect(session: &PlaySession) -> String {
    let camera = session.camera();
    session
        .gameplay()
        .inspect_looked_at(
            camera.position,
            camera.rotation * Vec3::NEG_Z,
            INSPECT_REACH,
        )
        .map_or_else(
            || "nothing is looked at".to_owned(),
            |e| {
                let p = e.position;
                format!(
                    "{} \"{}\" id {} at {:.1} {:.1} {:.1}",
                    e.class,
                    e.name,
                    e.id.index(),
                    p.x,
                    p.y,
                    p.z
                )
            },
        )
}

/// The labels of `debug` as `camera` sees them in a window of `width` by `height` pixels.
pub(crate) fn labels(debug: &DebugDraw, camera: &Camera, width: f32, height: f32) -> DrawList {
    let mut list = DrawList::default();
    let Some(canvas) = crate::window_canvas(width as u32, height as u32) else {
        return list;
    };
    let view_projection = camera.view_projection(width / height.max(1.0));
    for label in debug.project_labels(view_projection, ss2_core::math::Vec2::new(width, height)) {
        list.texts.push(TextRun {
            pos: canvas.to_canvas(ss2_ui::Vec2 {
                x: label.position.x,
                y: label.position.y,
            }),
            text: label.text.into(),
            size: 16.0,
            color: Color([1.0, 1.0, 0.6, 1.0]),
            align: TextAlign::Center,
            wrap: None,
            spans: Vec::new(),
        });
    }
    list
}

/// A light: a cross where it stands, a line the way it shines and, for a point light, the sphere
/// it reaches.
fn draw_light(debug: &mut DebugDraw, light: &SceneLight) {
    let colour = if light.dark {
        DebugColor::MAGENTA
    } else {
        DebugColor::YELLOW
    };
    let at = light.position;
    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
        debug.line_on_top(
            DebugCategory::Render,
            at - axis * 0.25,
            at + axis * 0.25,
            colour,
        );
    }
    match light.kind {
        SceneLightKind::Point { fall_off, .. } => {
            debug.sphere(DebugCategory::Render, Sphere::new(at, fall_off), colour);
        }
        SceneLightKind::Directional { .. } => {
            let to = at + light.rotation * Vec3::NEG_Z * 2.0;
            debug.line(DebugCategory::Render, at, to, colour);
        }
    }
}

/// What a view box holds, by what can be hidden with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Holds {
    models: usize,
    effects: usize,
    flares: usize,
    crumbs: usize,
}

/// `culling`: every view box of `scene` with what it holds, red while `drawn` says its group is
/// hidden.
pub(crate) fn draw_vis_boxes(debug: &mut DebugDraw, scene: &LevelScene, drawn: &[bool]) {
    if !debug.overlays().is_enabled(DebugCategory::Culling) {
        return;
    }
    let mut holds = vec![Holds::default(); scene.vis_boxes.len()];
    let mut count = |group: usize, field: fn(&mut Holds) -> &mut usize| {
        if let Some(h) = holds.get_mut(group) {
            *field(h) += 1;
        }
    };
    for &g in scene.vis_members.values().chain(scene.vis_things.values()) {
        count(g, |h| &mut h.models);
    }
    for &g in scene.vis_effects.values() {
        count(g, |h| &mut h.effects);
    }
    for &(_, g) in &scene.vis_flares {
        count(g, |h| &mut h.flares);
    }
    for g in scene.crumbs.iter().filter_map(|c| c.vis_box) {
        count(g, |h| &mut h.crumbs);
    }
    for (i, (b, h)) in scene.vis_boxes.iter().zip(holds).enumerate() {
        let shown = drawn.get(i).copied().unwrap_or(true);
        let colour = if shown {
            DebugColor::GREEN
        } else {
            DebugColor::RED
        };
        let corner = |n: usize| {
            let sign = |bit: usize| if n & bit == 0 { -1.0 } else { 1.0 };
            b.center + b.rotation * (b.half * Vec3::new(sign(1), sign(2), sign(4)))
        };
        // The twelve edges: from each corner along each axis it is at the low end of.
        for n in 0..8 {
            for bit in [1, 2, 4] {
                if n & bit == 0 {
                    debug.line_on_top(DebugCategory::Culling, corner(n), corner(n | bit), colour);
                }
            }
        }
        let state = if shown { "drawn" } else { "hidden" };
        let limit = b
            .cull
            .map_or_else(|| "no limit".to_owned(), |c| format!("{c:.0} m"));
        let text = format!(
            "box {i} {state} ({limit}): {} models, {} fx, {} flares, {} crumbs",
            h.models, h.effects, h.flares, h.crumbs
        );
        debug.label(DebugCategory::Culling, b.center, &text, colour);
    }
}

/// A cross of `half` metres each way about `at`, never hidden.
fn cross(debug: &mut DebugDraw, category: DebugCategory, at: Vec3, half: f32, colour: DebugColor) {
    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
        debug.line_on_top(category, at - axis * half, at + axis * half, colour);
    }
}

/// `audio`: a cross and the file's name where each sounding voice is. Voices without a place are
/// not drawn.
pub(crate) fn draw_voices(debug: &mut DebugDraw, voices: &[Sounding]) {
    if !debug.overlays().is_enabled(DebugCategory::Audio) {
        return;
    }
    for v in voices {
        let Some(at) = v.position else {
            continue;
        };
        cross(debug, DebugCategory::Audio, at, 0.25, VOICE);
        let name = v.path.rsplit('/').next().unwrap_or_default();
        debug.label(DebugCategory::Audio, at, name, VOICE);
    }
}

/// Another player of a co-op game, as this machine knows them.
pub(crate) struct Peer {
    pub(crate) name: String,
    pub(crate) feet: Vec3,
    /// Round trip in microseconds and loss in tenths of a percent, where known.
    pub(crate) link: (Option<u64>, Option<u32>),
}

/// `net`: a post where each other player is, with what is known of their link.
pub(crate) fn draw_peers(debug: &mut DebugDraw, peers: &[Peer]) {
    if !debug.overlays().is_enabled(DebugCategory::Net) {
        return;
    }
    for peer in peers {
        let top = peer.feet + Vec3::Y * 2.2;
        debug.line_on_top(DebugCategory::Net, peer.feet, top, DebugColor::MAGENTA);
        let mut text = peer.name.clone();
        if let Some(us) = peer.link.0 {
            text += &format!(", ping {:.0} ms", us as f64 / 1000.0);
        }
        if let Some(loss) = peer.link.1 {
            text += &format!(", loss {:.1} %", f64::from(loss) / 10.0);
        }
        debug.label(DebugCategory::Net, top, &text, DebugColor::MAGENTA);
    }
}

/// Draw the layers that are on in `debug` round the camera of `session`.
pub(crate) fn draw(debug: &mut DebugDraw, session: &PlaySession) {
    let centre = session.camera().position;
    let on = |debug: &DebugDraw, c| debug.overlays().is_enabled(c);
    if on(debug, DebugCategory::Physics) {
        physics_debug::draw_colliders(debug, &session.gameplay().colliders());
        let region = Aabb::from_center_half(centre, Vec3::splat(REACH));
        session
            .physics()
            .static_triangles(&region, Layers::ALL, &mut |[a, b, c]| {
                for (from, to) in [(a, b), (b, c), (c, a)] {
                    debug.line(DebugCategory::Physics, from, to, DebugColor::GREEN);
                }
            });
    }
    if on(debug, DebugCategory::Navigation)
        && let Some(mesh) = session.gameplay().nav_mesh()
    {
        for node in &mesh.nodes {
            let (x, z) = (node.x as f32, node.z as f32);
            let (far_x, far_z) = (x + f32::from(node.width), z + f32::from(node.depth));
            // The nearest point of the node's rectangle to the camera.
            let near = Vec3::new(
                centre.x.clamp(x, far_x),
                node.height_at(centre.x.clamp(x, far_x), centre.z.clamp(z, far_z)),
                centre.z.clamp(z, far_z),
            );
            if near.distance(centre) > REACH {
                continue;
            }
            let corner = |x: f32, z: f32| Vec3::new(x, node.height_at(x, z) + 0.05, z);
            let corners = [
                corner(x, z),
                corner(far_x, z),
                corner(far_x, far_z),
                corner(x, far_z),
            ];
            for i in 0..4 {
                debug.line(
                    DebugCategory::Navigation,
                    corners[i],
                    corners[(i + 1) % 4],
                    DebugColor::BLUE,
                );
            }
        }
    }
    if on(debug, DebugCategory::Render) {
        for light in &session.scene().lights {
            if light.position.distance(centre) <= REACH {
                draw_light(debug, light);
            }
        }
    }
    if on(debug, DebugCategory::Misc) {
        // T07-057: a mover has no model of its own; what it carries is drawn (T07-059).
        let gameplay = session.gameplay();
        let movers = gameplay.movers();
        ss2_game::debug_viz::draw_movers(
            debug,
            movers.filter_map(|(id, _)| gameplay.mover_position(id)),
            DebugColor::MAGENTA,
        );
        let near = session.gameplay().inspect_near(centre, REACH);
        for e in near.into_iter().take(MARKED) {
            let top = e.position + Vec3::Y * 0.6;
            debug.line(DebugCategory::Misc, e.position, top, DebugColor::WHITE);
            let text = format!("{} {}", e.class, e.name);
            debug.label(DebugCategory::Misc, top, text.trim_end(), DebugColor::WHITE);
        }
    }
}

#[cfg(test)]
mod tests {
    use ss2_audio::Sounding;
    use ss2_audio_api::VoiceId;
    use ss2_core::math::{Quat, Vec3};
    use ss2_render_api::model_cull::VisBox;
    use ss2_render_api::scene_data::{SceneLight, SceneLightKind};
    use ss2_render_api::{DebugCategory, DebugColor, DebugDraw};

    #[test]
    fn a_view_box_is_drawn_red_with_what_it_holds_while_its_group_is_hidden() {
        let mut scene = ss2_world::scene::LevelScene::test_room();
        scene.vis_boxes = vec![VisBox {
            rotation: Quat::IDENTITY,
            center: Vec3::ZERO,
            half: Vec3::ONE,
            cull: Some(50.0),
            parent: None,
        }];
        scene.vis_effects = [(7, 0), (9, 0)].into();
        let mut debug = DebugDraw::new(64, 4);
        super::draw_vis_boxes(&mut debug, &scene, &[false]);
        assert_eq!(debug.line_count(), 0);
        debug.overlays_mut().set(DebugCategory::Culling, true);
        super::draw_vis_boxes(&mut debug, &scene, &[false]);
        assert_eq!(debug.line_count(), 12);
        assert!(debug.lines().iter().all(|l| l.color == DebugColor::RED));
        assert_eq!(
            debug.labels()[0].text,
            "box 0 hidden (50 m): 0 models, 2 fx, 0 flares, 0 crumbs"
        );
    }

    #[test]
    fn a_placed_voice_and_another_player_are_marked_on_their_layers() {
        let voice = |n: u64, position| Sounding {
            voice: VoiceId(n),
            path: "Content/Sounds/Fire.wav".to_owned(),
            position,
        };
        let voices = [voice(1, Some(Vec3::X)), voice(2, None)];
        let peers = [super::Peer {
            name: "Sam".to_owned(),
            feet: Vec3::ZERO,
            link: (Some(42_000), Some(15)),
        }];
        let mut debug = DebugDraw::new(64, 4);
        super::draw_voices(&mut debug, &voices);
        super::draw_peers(&mut debug, &peers);
        assert_eq!((debug.line_count(), debug.label_count()), (0, 0));
        debug.overlays_mut().set(DebugCategory::Audio, true);
        super::draw_voices(&mut debug, &voices);
        assert_eq!(
            (debug.line_count(), debug.labels()[0].text.as_str()),
            (3, "Fire.wav")
        );
        debug.overlays_mut().set(DebugCategory::Net, true);
        super::draw_peers(&mut debug, &peers);
        assert_eq!(debug.line_count(), 4);
        assert_eq!(debug.labels()[1].text, "Sam, ping 42 ms, loss 1.5 %");
    }

    #[test]
    fn a_light_is_drawn_only_while_the_render_layer_is_on() {
        let light = SceneLight {
            colour: 0,
            ambient: 0,
            dark: false,
            intensity: 1.0,
            rotation: Quat::IDENTITY,
            position: Vec3::ZERO,
            kind: SceneLightKind::Point {
                hot_spot: 1.0,
                fall_off: 2.0,
                cone: 0.0,
                soft: 0.0,
            },
        };
        let mut debug = DebugDraw::new(1024, 4);
        super::draw_light(&mut debug, &light);
        assert_eq!(debug.line_count(), 0);
        debug.overlays_mut().set(DebugCategory::Render, true);
        super::draw_light(&mut debug, &light);
        assert!(debug.line_count() > 3, "the cross and the sphere");
    }
}

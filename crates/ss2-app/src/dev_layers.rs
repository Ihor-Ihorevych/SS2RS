//! The developer's layers over the world (roadmap T10-134, T11-005): `r_debug physics` (the
//! collision triangles and moving colliders), `navigation` (the navigation mesh), `render` (the
//! level's lights) and `misc` (every entity, with its class and name), as lines and labels round
//! the camera; and the console's `inspect` (the entity looked at). Only with `sv_cheats 1` in the
//! single-player game.

use ss2_core::math::Vec3;
use ss2_game::physics_debug;
use ss2_game::play::PlaySession;
use ss2_physics::geometry::Aabb;
use ss2_physics::spatial::Layers;
use ss2_render_api::scene_data::{SceneLight, SceneLightKind};
use ss2_render_api::{Camera, DebugCategory, DebugColor, DebugDraw, Sphere};
use ss2_ui::{Color, DrawList, TextAlign, TextRun};

/// How far round the camera a layer is drawn, metres.
const REACH: f32 = 25.0;
/// How far `inspect` looks, metres.
const INSPECT_REACH: f32 = 100.0;
/// The most entities marked at once, nearest first: more labels cannot be read.
const MARKED: usize = 40;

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
    use ss2_core::math::{Quat, Vec3};
    use ss2_render_api::scene_data::{SceneLight, SceneLightKind};
    use ss2_render_api::{DebugCategory, DebugDraw};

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

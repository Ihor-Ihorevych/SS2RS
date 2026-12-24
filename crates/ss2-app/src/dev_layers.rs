//! The developer's layers over the world (roadmap T10-134, T11-005): `r_debug physics` (the
//! collision triangles and moving colliders) and `r_debug navigation` (the navigation mesh), as
//! lines round the camera. Drawn only with `sv_cheats 1` in the single-player game.

use ss2_core::math::Vec3;
use ss2_game::physics_debug;
use ss2_game::play::PlaySession;
use ss2_physics::geometry::Aabb;
use ss2_physics::spatial::Layers;
use ss2_render_api::{DebugCategory, DebugColor, DebugDraw};

/// How far round the camera a layer is drawn, metres.
const REACH: f32 = 25.0;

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
}

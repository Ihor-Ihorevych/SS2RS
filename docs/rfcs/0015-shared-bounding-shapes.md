# RFC 0015: One set of bounding shapes

- **Number:** 0015
- **Authors:** @romanzhykhor/agent
- **Status:** draft
- **Approvers:** the owners of `ss2-core`, `ss2-physics` and `ss2-render-api` **plus one** other maintainer
- **Review SLA:** 3 working days after "in review"
- **Roadmap tasks:** T07-001b

## Summary

Define `Aabb`, `Sphere` and `Plane` once, in `ss2-core`, and re-export them from `ss2_physics::geometry` and
`ss2_render_api::culling` under the names they have today.

## Motivation

The two crates each declare the three types with the same fields and the same plane convention (`normal . p + d`,
positive on the open side). Nothing is broken by it today: one source file imports both `Aabb` types and converts
between them, the physics debug drawing (`ss2-game/src/physics_debug.rs`; checked 2026-12-24). The gain is one
definition instead of two, and no conversion where both are needed.

## Detailed design

`ss2_core::math::shapes` holds the structs (public fields unchanged, serde derives as `ss2-render-api` has on `Aabb`)
and the methods that need only `ss2_core::math`: `new`, `from_center_half`, `from_points`, `center`, `half_extents`,
`corners`, `transformed`, `union`, `contains_point`, `overlaps`, `Sphere::from_aabb`, the signed distances.

Methods that need a ray or a sweep result stay in `ss2-physics`, as extension traits (`AabbCast`, `SphereCast`,
`PlaneCast`), since Rust does not let a crate add inherent methods to another crate's type. `Plane::distance`
(render) and `Plane::signed_distance` (physics) are the same function: keep `signed_distance`.

## Alternatives considered

- Leave the two sets: no work. The author's recommendation while only the debug drawing converts between them.
- `ss2-physics` re-exports the render types: the simulation crate would depend on the render front end.

## Compatibility and migration

One change, in this order: add the types to `ss2-core`; switch both crates to re-exports; add `use` lines for the
traits where a cast is called; rename `distance` calls. Field names and layout do not change, so no saved or sent
data changes.

## Open questions

- Is it worth doing before more than the debug drawing needs both?
- `ss2-format-bmf` has its own `[f32; 3]` `Aabb`; it mirrors the file and is left out.

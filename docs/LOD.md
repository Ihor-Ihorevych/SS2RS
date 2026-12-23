# Level of detail and distance culling

`ss2_render_api::lod` (T04-024) decides **which version of a model to draw, or none**. It is pure logic over a `Camera` and a bounding `Sphere`: no GPU, no model data. A renderer asks it once per thing per frame; what the levels *are* (the meshes in a `.bmf`, the impostor texture) comes from the mesh path (T04-005, T04-023).

## The measure: screen coverage

*Coverage* is the sphere's radius as a share of **half the screen height** at its distance: `radius / (distance x tan(fov_y / 2))` for a perspective camera, `radius / (height / 2)` for an orthographic one. 1.0 means the sphere is as tall as the screen; 0.05 means one twentieth.

It does not depend on the window size, so one set of thresholds serves every resolution. What makes a phone or a weak PC draw coarser is the **quality tier**, not its pixel count. It does depend on the field of view (a wider view makes things smaller, as it should).

## A model's `LodSet`

- `switch`: a strictly descending list: level `k + 1` takes over from level `k` when the coverage drops below `switch[k]` (n thresholds give n + 1 levels, at most 255);
- an optional `impostor_below`: below it a flat stand-in is drawn (for far enemies in a horde);
- `cull_below`: below it nothing is drawn (0 never culls by size);
- an optional `max_distance`: nothing beyond it.

`LodSet::new` refuses anything that is not strictly descending in that order (a level that could never be chosen is a mistake in the data), non-finite or non-positive values, and a bad distance. `LodSet::single(cull)` is a model with one level.

A value **exactly on** a threshold is the finer side (tested to the bit with an orthographic view, where coverage is exactly the radius).

## The policy: quality and hysteresis

`LodPolicy { lod_bias, view_distance, hysteresis }`:

- `lod_bias` (-1 to 3, from `QualitySettings`): each +1 judges the thing at **half** its coverage, which is the same as being twice as far away; -1 is finer. `LodPolicy::from_quality(&settings)` takes `lod_bias` and `view_distance` from the quality settings (T04-020).
- `view_distance` (0.5 to 2): multiplies every set's `max_distance`.
- `hysteresis` (0 to 0.5, default 0.1): a thing that was drawn as one level **keeps it until the coverage is 10 % past the threshold**, so a thing standing on a threshold does not flicker as the camera shakes. Implementation: the finest and coarsest choice allowed are computed with every threshold scaled by 1 - h and 1 + h, and last frame's choice is clamped between them; a thing that moved a lot jumps straight to the right choice rather than one step per frame. A thing culled by distance comes back inside the limit minus the band.

`policy.select(&set, &camera, sphere, previous)` returns `Level(n)`, `Impostor` or `Culled`. `LodTracker` keeps the previous choice per `RenderId` (a `BTreeMap`, so iteration is ordered), counts the choices per frame (`LodStats`) and **forgets things not selected in a frame**, so the memory follows the world instead of growing.

## What the tests establish

Nineteen unit tests and a doctest: the coverage formula against hand-computed values (the distance at which a radius-1 sphere is exactly screen-high, twice that), orthographic views ignoring distance, the order of levels, impostor and culling on both sets with and without an impostor, **monotonic in distance** (a sweep of about 9,000 distances: the choice never gets finer as the thing moves away, and every choice is reached), bigger things keeping detail farther, the bias in both directions, the view distance at three scales, **a lower tier never choosing a finer level than ultra at any distance**, the hysteresis (the same 4 % wobble around a threshold produces **no** changes with it and more than ten without it; a 15 % move switches in both directions; 5 % holds), a jump skipping levels, a remembered choice that the (changed) set does not have, the tracker (counts, memory, forgetting) and 22 bad inputs refused.

**Twenty-four deliberate breakages: sixteen failed a test at once; eight survived my first tests.** Five were real gaps (three exact-threshold comparisons: the impostor edge, the cull edge, the maximum distance; the rank of a remembered "culled"; the 255-level bound) and now each fails a test. Three were equivalent and I **removed the code** instead (a branch for non-finite coverage that every comparison already handled, a clamp of a remembered level, and a special case for a remembered impostor that the set lacks: the final clamp covers them).

## What the models actually do (T04-024b): `ss2_render_api::model_lod`

The install's meshes carry **distance** levels, not coverage ones (`docs/re/bmf.md`): one to four levels per `.bmf`, each with a switch distance in metres (the Kleer: 10, 30, 70, 150; the tank: 30, 60, 100, 200). The original draws the first level whose switch distance is above the eye's distance to the model's origin, **divided by the model's largest stretch**, times the view's `tan(horizontal fov / 2)` and its `ren_fLODBias` (1 by default); beyond the last switch distance it draws the last level. It has **no impostors, no blending between two levels and no hysteresis**, so none are built. The coverage policy above is a different design, written before the data was read, and **no model path uses it**; `model_lod::DistanceLods` is the rule that is used:

- `DistanceLods::select(distance)` is the level; `model_lod::lod_distance(distance, zoom, bias, stretch)` is the number it is given; `model_lod::distance_factor(bias)` is 2 to the bias, which is how `QualitySettings::lod_bias` is read (the Low preset's 2 gives the finest level a quarter of the reach, High's 0 is the original's own, Ultra's -0.5 keeps it 41 % farther).
- The loader (`ss2_world::scene::Lods`) keeps every PC level of a model's mesh; the app uploads each level's parts as meshes of their own and gives each to the renderer as a level (`Renderer::set_mesh_lod`, `Renderer::set_skinned_mesh_lod`); the renderer picks per placement and per frame (`Renderer::set_lod_bias` is the quality setting).
- A static batch whose mesh is a level draws the **runs** of consecutive instances that choose it, so a level costs no per-frame upload; a skinned draw is skipped (its palette is kept back until it is drawn) when its level is not the chosen one. A dynamic shadow's outline of a puppet is made from the level the camera sees.
- Cost: choosing is a distance, a multiplication and up to three comparisons per instance (`choosing_for_ten_thousand_things_is_cheap` times ten thousand of them).
- **Not done**: the engine also draws nothing past a mesh's cull distance and fades it out over its last metres (the Kleer: gone at 150 m); that is not built here. Animated placements of the level itself, doors, movers, items and held tools are drawn at their finest level.

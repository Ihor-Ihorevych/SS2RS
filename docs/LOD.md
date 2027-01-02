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

The install's meshes carry **distance** levels, not coverage ones (`docs/re/bmf.md`): one to four levels per `.bmf`, each with a switch distance in metres (the Kleer: 10, 30, 70, 150; the tank: 30, 60, 100, 200). The original draws the first level whose switch distance is above the eye's distance to the model (its box, see below), **divided by the model's largest stretch**, times the view's `tan(horizontal fov / 2)` and its `ren_fLODBias` (1 by default); beyond the last switch distance it draws the last level. It has **no impostors, no blending between two levels and no hysteresis**, so none are built. The coverage policy above is a different design, written before the data was read, and **no model path uses it**; `model_lod::DistanceLods` is the rule that is used:

- `DistanceLods::select(distance)` is the level; `model_lod::lod_distance(distance, zoom, bias, stretch)` is the number it is given; `model_lod::distance_factor(bias)` is 2 to the bias, which is how `QualitySettings::lod_bias` is read (the Low preset's 2 gives the finest level a quarter of the reach, High's 0 is the original's own, Ultra's -0.5 keeps it 41 % farther).
- The loader (`ss2_world::scene::Lods`) keeps every PC level of a model's mesh; the app uploads each level's parts as meshes of their own and gives each to the renderer as a level (`Renderer::set_mesh_lod`, `Renderer::set_skinned_mesh_lod`); the renderer picks per placement and per frame (`Renderer::set_lod_bias` is the quality setting). The app adds to it the base-2 logarithm of the `ren_fLODBias` of the install's `Sam2.ini` (the original's quality box writes 1.5 to 0.25 there; missing: 1; not followed on Android).
- **Crowds (ours, not the original's):** where the bias is below 0, only the 64 animated models nearest to the eye take it for their level of detail; the rest are judged at 0, the original's distances at `ren_fLODBias` 1. A model that has the finer levels keeps them up to 10 % past the 64th's distance, so that two models changing places there do not change level every frame. The cull distance keeps the bias. Measured offscreen (640x360) on a laptop with 207 characters on the start of `1_1`: at bias 0 the animated models drew 327 thousand triangles, at -2 for all of them 410 thousand, with this limit 358 thousand. The finer levels cost roughly 1 to 2 ms of encode, submit and GPU wait without the limit and about half of that with it, near the spread between runs; the finer levels of static models, which this does not limit, cost about as much again. Posing and uploading did not change, because bone palettes are computed for each character whatever its level.
- A static batch whose mesh is a level draws the **runs** of consecutive instances that choose it, so a level costs no per-frame upload; a skinned draw is skipped (its palette is kept back until it is drawn) when its level is not the chosen one. A dynamic shadow's outline of a puppet is made from the level the camera sees.
- Cost: choosing is a distance, a multiplication and up to three comparisons per instance (`choosing_for_ten_thousand_things_is_cheap` times ten thousand of them).
- Animated placements of the level itself, doors, movers, items and held tools are drawn at their finest level.

## Cull distance and fade-out (T04-024c): `ss2_render_api::model_cull`

Besides choosing a level, the engine draws **nothing** of a model past its cull distance and fades it out over the last metres before it (RFC 0013 amendment 53). What the data and the engine say:

- the **mesh** has a cull distance (`CRenderMesh.9`: the Kleer 150 m, the tank 200 m, the most common 1000 m) and a fade length (`.11`, 10 m in every file), both in the model's own space: a model stretched to twice its size is culled twice as far;
- the **model** (`.mdl`) has its own cull distance (`CModelConfiguration.12`: 1000 m for most, 200 m for a few, a huge number for none) that cuts it off at once, without a fade;
- a **placement in a level** can carry its own cull distance and fade length (`CStaticModelProperties.5`, `.6`): the swamp's props and trees are gone at 30 to 250 m, the jungle's at 75 to 500 m. They can only shorten the mesh's distance and replace its fade length (0: no fade);
- all of it is compared with the distance from the eye to the **box** of the model (inside the box: 0), not its origin, times the view's `tan(horizontal fov / 2)` and the square root of `ren_fLODBias`. This distance is also the one the level of detail is chosen at (amendment 51 took the origin by mistake);
- between `cull - fade` and `cull` the model is drawn with an alpha that goes linearly from 1 to 0.

`MeshCull::opacity` is that rule over plain numbers (1 whole, 0 gone); the quality option `view_distance` multiplies the cull distances, and `lod_bias` is read as the original's `ren_fLODBias` (2 to the bias): the square root of it moves the cull, so Low (bias 2) would halve every distance and Ultra (-0.5) keeps things 19 % farther, never nearer than High. **A lower level shortens only small things (T04-183).** The authored distances are the level's: a building cut at 57 % of its distance (Medium) or 30 % (Low) leaves a hole to the sky. The original has the same exemption for the bias (`ren_fCullBiasSizeTreshold`, 10: a box of more than 10 m x 10 m x 10 m is judged at the bias of 1), but no `view_distance`; so the shortening from both (`cull_factor` above 1 and `view_distance` below 1) is weighed by the world size of the placement, the diagonal of its box times its stretch: all of it below 4 m (`SHORTEN_FULL_BELOW`), none above 12 m (`SHORTEN_NONE_ABOVE`), a smooth step between (`shortening_share`). A big placement keeps its authored distance and fade at every level; the vis boxes' groups (`vis_groups_drawn`) are weighed the same by the diagonal of the box; and **a skinned model is never cut nearer by a quality level at all (T04-184)**: enemies shoot and are shot at, so a player on Low sees them as far as one on High (`LodState::judged_skinned`; the former stand-in limit of 200 m times the option is gone). Raising (a bias below 0, an option above 1) is not weighed, and at the default (bias 0, option 1) nothing is shortened, so the picture is the same bit for bit. Sizes chosen from the pictures: with 8 m to 24 m holes remained in the city's building ring and the palace; 2 m to 6 m keeps everything but draws the most (see the roadmap line T04-183 for the numbers). The renderer judges every placement of a mesh that was given a `MeshCull` once a frame; the static batches draw the runs of instances that are drawn, and a placement in its fade carries the share that is faded away in an unused float of its lighting coefficients, which the fragment shader dithers away (screen-door): the original blends instead, so this is a stand-in that costs no sorting and keeps the opaque pass opaque.

**The passes of their own** (T04-195): layered ground, water (also the cloth of flags) and glass are judged by the same rule as the rest of their model, with its box, its placement's own distance and its vis group, and a surface a mover carries where it stands now. They have no fade: they are drawn whole until they are gone.

Not done: the exemption the original makes for large models is a stand-in (T04-183: by the diagonal of the box, a ramp from 4 m to 12 m, and for the `view_distance` option too, rather than a box volume of 1000 m^3 for the bias alone), a placement's own distance where its model has none (with it the frames of the swings in `3_4` go and the swings, which are no scenery, stay in the air, T04-195), the level's animated placements (they are not given a cull), doors, items and held tools, and the dither is not alpha blending.

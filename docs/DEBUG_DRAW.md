# Debug draw

`ss2_render_api::DebugDraw` (T04-018) is the recorder for shapes that help a developer see what the game is doing: colliders,
paths, culling volumes, network positions. It is GPU-free like the rest of `ss2-render-api`, so physics, gameplay and net code can
call it, and a headless server can compile it.

## Use

```rust
let mut debug = DebugDraw::new(10_000, 256);       // at most 10,000 lines and 256 labels at a time
debug.overlays_mut().set(DebugCategory::Physics, true);   // from the console: `r_debug physics`

debug.aabb(DebugCategory::Physics, bounds, DebugColor::GREEN);
debug.sphere(DebugCategory::Audio, Sphere::new(position, range), DebugColor::YELLOW);
debug.arrow(DebugCategory::Net, predicted, authoritative, DebugColor::RED);
debug.label(DebugCategory::Gameplay, spawn_point, "spawn 3", DebugColor::WHITE);
debug.line_for(DebugCategory::Physics, from, to, DebugColor::RED, 30);   // a raycast, kept for 30 ticks
debug.line_on_top(DebugCategory::Gameplay, hit_point, hit_point + normal, DebugColor::YELLOW); // never hidden

// per tick: the renderer reads debug.lines() and debug.project_labels(view_projection, viewport); then
debug.advance_tick();
```

| Shape | Call | Lines |
|---|---|---|
| line (depth-tested) | `line`, `line_for(.., ticks)` | 1 |
| line (always on top) | `line_on_top`, `line_on_top_for(.., ticks)` | 1 |
| box (axis-aligned, oriented) | `aabb`, `obb(.., matrix)` | 12 |
| circle | `circle(centre, normal, radius)` | 24 |
| sphere | `sphere` | 72 (three circles) |
| axes of a transform | `axes(matrix, length)` | 3 (x red, y green, z blue) |
| arrow | `arrow(from, to)` | 5 |
| text | `label(position, text)`, `project_labels(view_projection, viewport)` for the 2D renderer | |

## Rules

- **A category that is off records nothing** (the call returns at once), so debug calls can stay in the code. Everything is off by
  default; `DebugCategory::from_name` and `DebugOverlays::toggle` serve the console command. Categories: physics, navigation,
  culling, net, audio, gameplay, render, misc.
- **Bounded:** at most the configured number of lines and labels. A shape that does not fit is **not recorded in part**; it is counted
  in `dropped_lines()` / `dropped_labels()` (reset each tick) so an overlay can say "debug draw is full".
- **Lifetime:** a shape lasts one tick unless `line_for`/`line_on_top_for` asks for more; `advance_tick` ends the tick.
- **Bad input is dropped:** a NaN or infinite position, a negative radius or a zero normal records nothing instead of poisoning the
  vertex buffer. Labels are cut to 64 characters at a character boundary.
- **Depth test, per line** (`DebugLine::depth_test`): every shape but `line_on_top`/`line_on_top_for` is depth-tested — the GPU pass
  hides it behind nearer world or skinned geometry from the same frame; the on-top lines never are, for a mark that must stay
  visible however it is occluded (a hitscan impact, an explosion, a homing target).
- `project_labels` places labels on a viewport of the given pixel size and leaves out those behind the camera or outside the view.

## The GPU pass (`ss2_render::debug_lines`, T04-018b)

`ss2_render::Renderer::set_debug_lines(lines)` uploads `DebugDraw::lines()` and draws them as a line list in the world's own render
pass, right after its static and skinned geometry (so the depth-tested draw call sees everything the frame put in the depth
buffer) and before the 2D pass: one draw call for the depth-tested lines (`wgpu::CompareFunction::GreaterEqual` against the
world's reverse-Z depth buffer, depth write off) and one for the always-on-top ones (`CompareFunction::Always`). Call it every
frame, even with an empty slice to clear the previous one; it does nothing unless a world camera is drawn
(`Renderer::render_world`/`render_world_to_image`).

Labels go through the existing 2D text path instead of a pipeline of their own: `ss2_render::push_debug_labels(frame, labels,
canvas, size)` adds each `project_labels` result to a `UiFrame` as left-aligned text, converting its window-pixel position back to
the UI's virtual canvas with `ss2_ui::Canvas::to_canvas` (`canvas` must be `Canvas::fit` of the same window size `project_labels`
was given).

The `r_debug` console command (`ss2_render_api::DebugConsole`) follows `ss2_game::cheats::Cheats`'s own pattern: a handle sharing
state with the closure registered on a `ss2_core::console::Console`, applied to a `DebugDraw` once a tick with
`DebugConsole::apply`. **Not wired into `ss2-app` itself**: nothing in `ss2-app` owns a `Console` yet (`Cheats` is in the same
position), so hooking either into the running game, and the dev-console UI widget (`ss2_ui::devconsole`) that would show its
replies, is split off to whichever task gives `ss2-app` its console loop.

## Tests

Unit tests and doctests, by crate:
- `ss2-render-api` (`debug_draw.rs`, `debug_console.rs`): the category gate, console names (all round-trip), the edges, corners
  and radius of each shape, an oriented box following its matrix, closed flat circles, zero-length arrows, non-finite input,
  lifetimes (including that a shape keeps its **own** lifetime across ticks), the caps and the all-or-nothing rule, label cutting,
  label projection (centre, behind, outside, y downwards), `line_on_top` recording `depth_test = false` while every other shape
  stays depth-tested, and `r_debug` toggling a category, `all`/`none`, an unknown name refusing without side effects.
- `ss2-render` (`debug_lines.rs`, GPU): a line is drawn near its projected pixels and nowhere else, clearing the lines draws
  nothing, a depth-tested line is hidden behind nearer world geometry while an always-on-top one at the same depth is not, and
  `push_debug_labels` converts a window-pixel label into a left-aligned canvas text run (and pushes nothing for an empty slice).

Deliberate breakages (a lost category gate, a lifetime vector that drifted from its shapes, an ignored cap, an unflipped y, a
byte-wise label cut, a depth compare swapped between the two pipelines) each fail a test.

## Not covered

A frustum shape (`Frustum` keeps planes, not corners); wiring `r_debug`/`Cheats` into `ss2-app`'s own console loop (above).
`RenderWorld` is unchanged (the recorder is separate, so the render contract of RFC 0002 did not change).

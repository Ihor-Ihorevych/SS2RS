//! What `--demo-view` puts on the GPU and draws each frame (T11-019): the demo's level, both sides' puppets with
//! their real models (ours tinted blue, the original's as they are), boxes and labels for what has no model, the
//! text overlay and the scrub bar.
//!
//! Every puppet of either side that ever existed is added to the renderer's skinned pool **once**, hidden
//! ([`crate::puppet_render::add_ghost`]); a frame then only moves the draws of the entities that exist at the
//! viewed moment, so scrubbing back and forth costs matrices and palettes, never an upload.

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::math::{Mat4, Quat, Vec2, Vec3};
use ss2_game::combat_fx::{ProjectileSource, ProjectileView};
use ss2_game::freefly::{FreeFlyCamera, FreeFlyConfig, FreeFlyInput};
use ss2_game::play::PlayInput;
use ss2_game::player_view::PlayerView;
use ss2_game::projectile::ProjectileId;
use ss2_game::puppet_anim::AnimIntent;
use ss2_physics::controller::WalkConfig;
use ss2_render::{ImageHandle, RefractionBatch, Renderer, TextureHandle, UiFrame, WorldBatch};
use ss2_render_api::particles::{ParticleBatch, ParticleFrame};
use ss2_render_api::{Aabb, Camera, DebugCategory, DebugColor, DebugDraw};
use ss2_sim::EntityId;
use ss2_ui::{CANVAS_H, Color, DrawList, Quad, Rect, TextAlign, TextRun, theme};
use ss2_vfs::Vfs;
use ss2_world::scene::LevelScene;

use crate::demo_view_model::{
    BAR_H, BAR_W, BAR_X, BAR_Y, CameraMode, Controls, DemoModel, Ghost, GhostState, RUN_SPEED,
    Side, WALK_SPEED, flight_direction, links, step_value,
};
use crate::demo_view_sim::Loaded;
use crate::door_render::{self, DoorDraws, DoorModelCache};
use crate::item_render::{self, ItemModelCache};
use crate::level_session::{
    SKY, WorldUpload, pose_attachments, pose_skinned, send_static_world, upload,
};
use crate::projectile_render::ProjectileModels;
use crate::puppet_render::{self, GhostSlot, PuppetModelCache};
use crate::viewmodel::{self, ViewModelCache};

/// The colours our puppets' models are multiplied by: blue, so the two sets differ at a glance.
const OUR_TINT: [f32; 4] = [0.55, 0.85, 1.5, 1.0];

/// Labels farther than this from the camera are left out (a level full of labels says nothing).
const LABEL_RANGE: f32 = 160.0;

const RED: DebugColor = DebugColor([255, 70, 60, 255]);
const DEAD_RED: DebugColor = DebugColor([150, 70, 70, 255]);
const CYAN: DebugColor = DebugColor([70, 220, 255, 255]);
const DEAD_CYAN: DebugColor = DebugColor([70, 120, 140, 255]);
const PROJECTILE_YELLOW: DebugColor = DebugColor([255, 220, 60, 255]);
const ITEM_GREEN: DebugColor = DebugColor([90, 255, 110, 255]);
const LINK_WHITE: DebugColor = DebugColor([235, 235, 235, 255]);

/// The label over each half of the split view, above the line of help.
const HALF_NAMES: [&str; 2] = ["ORIGINAL", "OURS"];

/// The size of each half of a picture of `size` in the split view; both the same, so an odd width leaves a column
/// between them. `None` where there is no room for two (a minimised window).
fn split_half(size: (u32, u32)) -> Option<(u32, u32)> {
    (size.0 >= 2 && size.1 >= 1).then_some((size.0 / 2, size.1))
}

/// Where the left (0) or right (1) half starts, in pixels.
fn half_left(size: (u32, u32), half: (u32, u32), side: usize) -> u32 {
    if side == 0 { 0 } else { size.0 - half.0 }
}

/// What [`Stage::frame`] made ready to draw.
pub(crate) enum Shot {
    /// The world through this camera with [`Stage`]'s overlay on top.
    World(Camera),
    /// The split view: both halves are drawn already, and this 2D frame places them with the overlay.
    Split(UiFrame),
}

/// What goes behind the halves: opaque black, so their premultiplied colours come out as drawn.
const BEHIND: Color = Color([0.0, 0.0, 0.0, 1.0]);

/// The box drawn for an entity: feet at the origin, a person's size.
fn body_box() -> Aabb {
    Aabb::new(Vec3::new(-0.5, 0.0, -0.5), Vec3::new(0.5, 2.0, 0.5))
}

/// The loaded demo on the GPU, and the per-frame state of the view.
pub(crate) struct Stage {
    scene: Arc<LevelScene>,
    world: WorldUpload,
    vfs: Box<dyn Vfs + Send + Sync>,
    doors: DoorDraws,
    door_cache: DoorModelCache,
    /// Each drawn door's level id.
    door_ids: BTreeMap<EntityId, u32>,
    items: ItemModelCache,
    projectiles: ProjectileModels,
    weapons: ViewModelCache,
    /// Whether the last frame added batches of its own to the world.
    added: bool,
    /// Door and item batches, sent with the world each frame (the attachments of the level's animated placements
    /// are re-posed each frame too, so the world is resent anyway).
    extra: Vec<WorldBatch>,
    cache: PuppetModelCache,
    /// One slot per ghost of the model, in the same order; `None` where the entity has no model to draw.
    slots: Vec<Option<GhostSlot>>,
    debug: DebugDraw,
    /// The overlay of the last [`Stage::frame`].
    draw_list: DrawList,
    /// The two render targets of the split view and their size, once it has been shown.
    halves: Option<((u32, u32), [ImageHandle; 2])>,
    free: FreeFlyCamera,
    last_mode: CameraMode,
    /// Chase distance of the follow camera (0: the original player's own eyes).
    pub(crate) chase: f32,
}

impl Stage {
    /// Put the level and every puppet's model on the GPU.
    ///
    /// # Errors
    /// When the level cannot be uploaded.
    pub(crate) fn build(renderer: &mut Renderer, loaded: &mut Loaded) -> Result<Stage, String> {
        let scene = loaded.session.scene().clone();
        crate::level_session::apply_anti_aliasing(renderer, loaded.vfs.as_ref(), None);
        let world = upload(renderer, &scene)?;
        let vfs: &dyn Vfs = loaded.vfs.as_ref();
        renderer.set_bloom_bias(crate::level_session::bloom_bias(vfs));
        let mut door_cache = DoorModelCache::new();
        let (mut draws, door_batches, doors, _report) = door_render::rebuild(
            renderer,
            vfs,
            loaded.session.gameplay_mut(),
            &mut door_cache,
            &world.base_skinned,
        );
        let door_ids = loaded
            .session
            .gameplay()
            .doors()
            .filter_map(
                |(id, _)| match loaded.session.gameplay().model().get(id, "serial") {
                    Ok(ss2_sim::PropertyValue::U32(serial)) => Some((id, serial)),
                    _ => None,
                },
            )
            .collect();
        let mut item_cache = ItemModelCache::new();
        let (item_batches, items, _report) = item_render::rebuild_with(
            renderer,
            vfs,
            loaded.session.gameplay(),
            &mut item_cache,
            false,
        );
        let mut extra = door_batches;
        extra.extend(item_batches);
        // T09-273: the turning items, as they stand when made.
        let mut glass = items.glass.clone();
        extra.extend(item_cache.turning(&items, 0.0, &mut glass));
        renderer
            .set_moving_refraction(&glass)
            .map_err(|e| e.to_string())?;
        let mut cache = PuppetModelCache::new();
        let mut slots = Vec::with_capacity(loaded.model.ghosts.len());
        let mut with_model = 0;
        for g in &loaded.model.ghosts {
            let tint = if g.side == Side::Ours {
                OUR_TINT
            } else {
                [1.0; 4]
            };
            let slot = g
                .params
                .as_deref()
                .filter(|_| g.role != ss2_format_dem::timeline::Role::Player)
                .and_then(|ep| {
                    puppet_render::add_ghost(renderer, vfs, &mut cache, ep, &mut draws, tint)
                });
            with_model += usize::from(slot.is_some());
            slots.push(slot);
        }
        renderer.set_skinned(draws).map_err(|e| e.to_string())?;
        tracing::info!(
            entities = slots.len(),
            with_model,
            "demo viewer: puppets on the GPU"
        );
        let mut debug = DebugDraw::new(16_384, 512);
        debug.overlays_mut().set(DebugCategory::Gameplay, true);
        // The stage keeps the install for the models it first meets while playing.
        let vfs = std::mem::replace(&mut loaded.vfs, Box::new(ss2_vfs::MemoryVfs::new()));
        Ok(Stage {
            scene,
            world,
            vfs,
            doors,
            door_cache,
            door_ids,
            items: item_cache,
            projectiles: ProjectileModels::default(),
            weapons: ViewModelCache::default(),
            added: false,
            extra,
            cache,
            slots,
            debug,
            draw_list: DrawList::default(),
            halves: None,
            free: FreeFlyCamera::new(Vec3::ZERO, FreeFlyConfig::default()),
            last_mode: CameraMode::Follow,
            chase: 0.0,
        })
    }

    /// The camera that sees through the original player's eyes (or from behind them, [`Stage::chase`]) at the state
    /// `player`, looking `pitch` radians up.
    fn follow_camera(&self, player: &GhostState, pitch: f32) -> Camera {
        let yaw = Quat::from_rotation_y(player.yaw);
        let look = view_rotation(player.yaw, pitch);
        let eye = player.pos + Vec3::Y * WalkConfig::PROVISIONAL.eye_height;
        if self.chase <= 0.0 {
            return Camera {
                position: eye,
                rotation: look,
                ..Camera::default()
            };
        }
        let forward = yaw * Vec3::NEG_Z;
        Camera {
            position: eye - forward * self.chase + Vec3::Y * (self.chase * 0.4),
            rotation: yaw * Quat::from_rotation_x(-0.38),
            ..Camera::default()
        }
    }

    /// Set everything up for the moment `controls` is at and build the overlay; [`Stage::present`] or
    /// [`Stage::capture`] draws it. `input` and `dt` move the free camera. The split view draws its two halves
    /// here, one after the other.
    ///
    /// # Errors
    /// When the renderer refuses a matrix, palette or world, or a half cannot be drawn.
    pub(crate) fn frame(
        &mut self,
        renderer: &mut Renderer,
        model: &DemoModel,
        controls: &Controls,
        input: &PlayInput,
        dt: f32,
        size: (u32, u32),
    ) -> Result<Shot, String> {
        let camera = self.camera(model, controls, input, dt);
        self.draw_list.clear();
        let Some(half) = split_half(size).filter(|_| controls.split) else {
            self.place(renderer, model, controls, &camera)?;
            self.add_labels(&camera, (0, size.0, size.1), size);
            self.build_overlay(model, controls);
            return Ok(Shot::World(camera));
        };
        let targets = self.targets(renderer, half)?;
        let mut picture = UiFrame::new();
        let canvas = crate::window_canvas(size.0, size.1);
        for (side, shown) in controls.halves().iter().enumerate() {
            // Submitted before the other side is placed: the two share the renderer's world.
            self.place(renderer, model, shown, &camera)?;
            renderer
                .render_world_to_target(targets[side], &camera, SKY)
                .map_err(|e| format!("rendering failed: {e}"))?;
            let Some(canvas) = canvas else {
                continue;
            };
            let left = half_left(size, half, side);
            let at = canvas.to_canvas(ss2_ui::Vec2 {
                x: left as f32,
                y: 0.0,
            });
            let end = canvas.to_canvas(ss2_ui::Vec2 {
                x: (left + half.0) as f32,
                y: half.1 as f32,
            });
            let rect = Rect {
                x: at.x,
                y: at.y,
                w: end.x - at.x,
                h: end.y - at.y,
            };
            picture.image(targets[side], rect);
            self.add_labels(&camera, (left, half.0, half.1), size);
            self.draw_list.texts.push(TextRun {
                pos: ss2_ui::Vec2 {
                    x: rect.x + rect.w / 2.0,
                    y: CANVAS_H - 120.0,
                },
                text: HALF_NAMES[side].into(),
                size: 28.0,
                color: theme::TEXT,
                align: TextAlign::Center,
                wrap: None,
                spans: Vec::new(),
            });
            // Each half's labels stay in it.
            picture
                .push_clip(rect)
                .push_draw_list(&self.draw_list)
                .pop_clip();
            self.draw_list.clear();
        }
        self.build_overlay(model, controls);
        picture.push_draw_list(&self.draw_list);
        Ok(Shot::Split(picture))
    }

    /// The split view's two targets at `size`, made again when the window's size changed.
    fn targets(
        &mut self,
        renderer: &mut Renderer,
        size: (u32, u32),
    ) -> Result<[ImageHandle; 2], String> {
        if let Some((made, targets)) = self.halves
            && made == size
        {
            return Ok(targets);
        }
        self.release(renderer);
        let mut new = || {
            renderer
                .create_render_target(size.0, size.1)
                .map_err(|e| format!("cannot make the split view: {e}"))
        };
        let targets = [new()?, new()?];
        self.halves = Some((size, targets));
        Ok(targets)
    }

    /// Give back the renderer's images; for a renderer that outlives the stage.
    pub(crate) fn release(&mut self, renderer: &mut Renderer) {
        for target in self.halves.take().into_iter().flat_map(|(_, t)| t) {
            renderer.destroy_image(target);
        }
    }

    /// The camera for this moment (the free one moved by `input` over `dt`).
    fn camera(
        &mut self,
        model: &DemoModel,
        controls: &Controls,
        input: &PlayInput,
        dt: f32,
    ) -> Camera {
        let t = controls.playback.time;
        // The camera.
        let player = model
            .player()
            .and_then(|p| p.at(t).or_else(|| held_state(p, t)));
        let pitch = step_value(&model.player_pitch, t).unwrap_or(0.0);
        let follow = player.as_ref().map(|p| self.follow_camera(p, pitch));
        let camera = match (controls.camera, follow) {
            (CameraMode::Free, follow) => {
                if self.last_mode != CameraMode::Free
                    && let Some(f) = &follow
                {
                    self.free.set_position(f.position);
                    self.free.look_at(f.position + f.forward() * 10.0);
                }
                let rise = if controls.rise { 1.0 } else { 0.0 };
                self.free.update(
                    dt,
                    &FreeFlyInput {
                        movement: input.movement + Vec3::Y * rise,
                        look: input.look,
                        boost: input.boost,
                        slow: false,
                    },
                );
                self.free.camera()
            }
            (CameraMode::Follow, Some(f)) => f,
            (CameraMode::Follow, None) => self.free.camera(),
        };
        self.last_mode = controls.camera;
        camera
    }

    /// Put the entities `controls` shows, the doors, the hands and the lines of the moment into the renderer.
    fn place(
        &mut self,
        renderer: &mut Renderer,
        model: &DemoModel,
        controls: &Controls,
        camera: &Camera,
    ) -> Result<(), String> {
        let t = controls.playback.time;
        let anim_clock = t as f32;
        pose_skinned(renderer, &self.scene, anim_clock)?;

        // The entities.
        self.debug.clear();
        for (ghost, slot) in model.ghosts.iter().zip(&mut self.slots) {
            let wanted = match ghost.side {
                Side::Original => controls.show_original,
                Side::Ours => controls.show_ours,
            };
            let state = ghost.at(t).filter(|_| wanted);
            let Some(state) = state else {
                if let Some(slot) = slot {
                    puppet_render::hide_ghost(renderer, slot)?;
                }
                continue;
            };
            let rotation = Quat::from_rotation_y(state.yaw);
            // The model at the puppet's stretch (T09-147).
            let transform = Mat4::from_scale_rotation_translation(
                Vec3::splat(ghost.stretch),
                rotation,
                state.pos,
            );
            if let Some(slot) = slot {
                let (intent, time) = pose_of(&state, anim_clock);
                puppet_render::place_ghost(renderer, &self.cache, slot, transform, intent, time)?;
            }
            let is_player = ghost.role == ss2_format_dem::timeline::Role::Player;
            let colour = ghost_colour(ghost, &state, is_player);
            // The player's own box is only seen from outside its eyes.
            let hide_player =
                is_player && controls.camera == CameraMode::Follow && self.chase <= 0.0;
            if !hide_player && (slot.is_none() || controls.boxes) {
                self.debug
                    .obb(DebugCategory::Gameplay, body_box(), transform, colour);
                let front = state.pos + Vec3::Y * 1.0;
                self.debug.line(
                    DebugCategory::Gameplay,
                    front,
                    front + rotation * Vec3::NEG_Z * 1.5,
                    colour,
                );
            }
            let near = (state.pos - camera.position).length() <= LABEL_RANGE;
            if controls.labels && near && !hide_player {
                self.debug.label(
                    DebugCategory::Gameplay,
                    state.pos + Vec3::Y * (2.4 * ghost.stretch),
                    &label_text(ghost, &state, is_player, model, t),
                    colour,
                );
            }
        }
        // Our nearest enemy of the same kind beside each of the original's.
        if controls.links && controls.show_original && controls.show_ours {
            for (i, j) in links(&model.ghosts, t) {
                if let (Some(a), Some(b)) = (model.ghosts[i].at(t), model.ghosts[j].at(t)) {
                    let up = Vec3::Y;
                    self.debug
                        .line(DebugCategory::Gameplay, a.pos + up, b.pos + up, LINK_WHITE);
                }
            }
        }
        // The pickups and shots with their models; a box where none can be drawn.
        let mut moving = Vec::new();
        let mut glass: Vec<RefractionBatch> = Vec::new();
        let mut glow = ParticleFrame::<TextureHandle>::default();
        if controls.show_original {
            for item in &model.level_items {
                if item.gone.is_none_or(|g| t < g) {
                    self.items.push(
                        renderer,
                        self.vfs.as_ref(),
                        &item.model,
                        &[item.transform],
                        &mut moving,
                        &mut glass,
                    );
                }
            }
        }
        for (n, (projectile, thing)) in model.things.iter().enumerate() {
            let Some(state) = thing.at(t).filter(|_| controls.show_original) else {
                continue;
            };
            let before = (moving.len(), glass.len(), glow.batches.len());
            if let Some(file) = &thing.params {
                if *projectile {
                    // The shot looks the way it flies. Its power is not read: it is drawn full.
                    let facing = flight_direction(&thing.track, t);
                    let bodies = self.projectiles.draw(
                        renderer,
                        self.vfs.as_ref(),
                        [ProjectileView {
                            id: ProjectileId(n as u64),
                            source: ProjectileSource::of(file),
                            position: state.pos,
                            velocity: facing,
                            fire_power: 1.0,
                            facing,
                            age: (t - thing.appears) as f32,
                            homing: false,
                            turned: Quat::IDENTITY,
                            touched_at: None,
                        }],
                    );
                    moving.extend(bodies.batches);
                    glass.extend(bodies.glass);
                    for run in bodies.glow {
                        let start = glow.vertices.len() as u32;
                        glow.vertices.extend_from_slice(&run.vertices);
                        glow.batches.push(ParticleBatch {
                            tiled: run.tiled,
                            texture: run.texture,
                            blend: run.blend,
                            vertices: start..glow.vertices.len() as u32,
                        });
                    }
                } else {
                    self.items.push(
                        renderer,
                        self.vfs.as_ref(),
                        file,
                        &[Mat4::from_translation(state.pos)],
                        &mut moving,
                        &mut glass,
                    );
                }
            }
            let drawn = (moving.len(), glass.len(), glow.batches.len()) != before;
            let (half, colour) = if *projectile {
                (0.15, PROJECTILE_YELLOW)
            } else {
                (0.35, ITEM_GREEN)
            };
            if !drawn || controls.boxes {
                self.debug.obb(
                    DebugCategory::Gameplay,
                    Aabb::new(Vec3::splat(-half), Vec3::splat(half)),
                    Mat4::from_translation(state.pos),
                    colour,
                );
            }
            if controls.labels && (state.pos - camera.position).length() <= LABEL_RANGE {
                self.debug.label(
                    DebugCategory::Gameplay,
                    state.pos + Vec3::Y * 0.6,
                    &thing.name,
                    colour,
                );
            }
        }
        renderer.set_debug_lines(self.debug.lines());
        renderer
            .set_moving_refraction(&glass)
            .map_err(|e| e.to_string())?;
        renderer.set_particles(&glow).map_err(|e| e.to_string())?;

        // The doors as the original had them.
        door_render::pose_with(renderer, &self.doors, &self.door_cache, |id, duration| {
            let level_id = self.door_ids.get(&id)?;
            Some(model.door_at(*level_id, t, duration))
        })?;

        // The original player's weapons, seen through his own eyes only (idle: the demo holds no
        // fire input).
        let own_eyes =
            controls.show_original && controls.camera == CameraMode::Follow && self.chase <= 0.0;
        let [right, left] = model.held_weapons(t).map(|w| w.filter(|_| own_eyes));
        let mut right = right.and_then(|w| self.weapons.get(renderer, self.vfs.as_ref(), w, false));
        let mut left = left.and_then(|w| self.weapons.get(renderer, self.vfs.as_ref(), w, true));
        let two = right.is_some() && left.is_some();
        for hand in [&mut right, &mut left].into_iter().flatten() {
            hand.set_hands(two, None);
        }
        let in_hand = viewmodel::pose_hands(
            right.as_ref(),
            left.as_ref(),
            anim_clock,
            &PlayerView::new(),
        );
        renderer.set_viewmodel(in_hand).map_err(|e| e.to_string())?;

        // Fog, bloom and the level's own animated attachments (as the game's frame does).
        let fog = self.scene.fog_at(camera.position);
        renderer.set_fog(fog).map_err(|e| e.to_string())?;
        let blooms = self.scene.blooms_at(camera.position);
        renderer.set_blooms(&blooms).map_err(|e| e.to_string())?;
        if self.added && moving.is_empty() && self.extra.is_empty() {
            // nothing added this frame: the last one's shots must not stay
            send_static_world(renderer, &self.world)?;
        }
        self.added = !moving.is_empty();
        moving.extend(self.extra.iter().cloned());
        pose_attachments(renderer, &self.scene, &self.world, &moving, anim_clock)?;
        Ok(())
    }

    /// The labels of what was just placed, projected into the column `(left, width, height)` of a picture of
    /// `size` pixels, then onto the canvas the text is laid out in.
    fn add_labels(&mut self, camera: &Camera, column: (u32, u32, u32), size: (u32, u32)) {
        let Some(canvas) = crate::window_canvas(size.0, size.1) else {
            return;
        };
        let (left, width, height) = column;
        let aspect = width as f32 / height.max(1) as f32;
        let vp = camera.view_projection(aspect);
        for label in self
            .debug
            .project_labels(vp, Vec2::new(width as f32, height as f32))
        {
            let at = canvas.to_canvas(ss2_ui::Vec2 {
                x: left as f32 + label.position.x,
                y: label.position.y,
            });
            let [r, g, b, a] = label.color.0;
            self.draw_list.texts.push(TextRun {
                pos: at,
                text: label.text.into(),
                size: 22.0,
                color: Color([
                    f32::from(r) / 255.0,
                    f32::from(g) / 255.0,
                    f32::from(b) / 255.0,
                    f32::from(a) / 255.0,
                ]),
                align: TextAlign::Left,
                wrap: None,
                spans: Vec::new(),
            });
        }
    }

    /// The text and scrub bar over the picture.
    fn build_overlay(&mut self, model: &DemoModel, controls: &Controls) {
        let list = &mut self.draw_list;
        let text = |list: &mut DrawList, x: f32, y: f32, s: String, size: f32, color: Color| {
            list.texts.push(TextRun {
                pos: ss2_ui::Vec2 { x, y },
                text: s.into(),
                size,
                color,
                align: TextAlign::Left,
                wrap: None,
                spans: Vec::new(),
            });
        };
        // The panel behind the text keeps it legible over any level.
        list.quads.push(Quad {
            rect: Rect {
                x: 12.0,
                y: 12.0,
                w: 1100.0,
                h: 208.0,
            },
            color: Color([0.0, 0.0, 0.0, 0.55]),
        });
        for (i, line) in model.overlay_lines(controls).into_iter().enumerate() {
            text(list, 24.0, 18.0 + 38.0 * i as f32, line, 30.0, theme::TEXT);
        }
        let camera_name = match controls.camera {
            CameraMode::Follow => "camera: original player's eyes (F: free)",
            CameraMode::Free => "camera: free (F: back to the player)",
        };
        text(
            list,
            24.0,
            18.0 + 38.0 * 4.0,
            camera_name.to_string(),
            24.0,
            theme::TEXT,
        );
        text(
            list,
            24.0,
            CANVAS_H - 78.0,
            controls.help(),
            22.0,
            Color([0.85, 0.85, 0.85, 1.0]),
        );
        // The scrub bar: the whole demo, the original's enemy deaths as red ticks, and where we are.
        let (x0, w, y) = (BAR_X, BAR_W, BAR_Y);
        list.quads.push(Quad {
            rect: Rect {
                x: x0,
                y,
                w,
                h: BAR_H,
            },
            color: Color([0.15, 0.15, 0.2, 0.9]),
        });
        let fraction = if model.duration > 0.0 {
            (controls.playback.time / model.duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        list.quads.push(Quad {
            rect: Rect {
                x: x0,
                y,
                w: w * fraction,
                h: BAR_H,
            },
            color: Color([0.3, 0.6, 0.9, 0.9]),
        });
        for &death in &model.original_deaths {
            let tick = x0 + w * (death / model.duration.max(1e-9)).clamp(0.0, 1.0) as f32;
            list.quads.push(Quad {
                rect: Rect {
                    x: tick - 1.0,
                    y: y - 6.0,
                    w: 3.0,
                    h: 26.0,
                },
                color: Color([1.0, 0.3, 0.25, 0.95]),
            });
        }
        list.quads.push(Quad {
            rect: Rect {
                x: x0 + w * fraction - 3.0,
                y: y - 8.0,
                w: 6.0,
                h: 30.0,
            },
            color: Color([1.0, 1.0, 1.0, 1.0]),
        });
    }

    /// Draw `shot` into the window.
    ///
    /// # Errors
    /// When the renderer cannot draw.
    pub(crate) fn present(&self, renderer: &mut Renderer, shot: &Shot) -> Result<(), String> {
        match shot {
            Shot::World(camera) => renderer.render_world(camera, &self.draw_list, SKY),
            Shot::Split(picture) => renderer.render_frame(picture, BEHIND),
        }
        .map_err(|e| format!("rendering failed: {e}"))
    }

    /// Draw `shot` aside and read the picture back.
    ///
    /// # Errors
    /// When the renderer cannot draw or read back.
    pub(crate) fn capture(
        &self,
        renderer: &mut Renderer,
        shot: &Shot,
    ) -> Result<ss2_render::ImageRgba8, String> {
        match shot {
            Shot::World(camera) => {
                renderer.render_world_to_image(camera, Some(&self.draw_list), SKY)
            }
            Shot::Split(picture) => renderer.capture_ui_frame(Some(picture), BEHIND),
        }
        .map_err(|e| e.to_string())
    }
}

/// The rotation of a view with heading `yaw`, looking `pitch` radians up.
fn view_rotation(yaw: f32, pitch: f32) -> Quat {
    Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch)
}

/// The state of an entity outside its lifetime, for the camera: where it was first or last seen.
fn held_state(g: &Ghost, t: f64) -> Option<GhostState> {
    let s = if t < g.appears {
        g.track.first()?
    } else {
        g.track.last()?
    };
    Some(GhostState {
        pos: s.pos,
        yaw: s.yaw,
        speed: 0.0,
        alive: true,
        since_death: None,
        health: None,
    })
}

/// The clip and the time into it for an entity in `state` at the view's `clock`.
pub(crate) fn pose_of(state: &GhostState, clock: f32) -> (AnimIntent, f32) {
    if let Some(since) = state.since_death {
        (AnimIntent::Death, since)
    } else if state.speed > RUN_SPEED {
        (AnimIntent::Run, clock)
    } else if state.speed > WALK_SPEED {
        (AnimIntent::Walk, clock)
    } else {
        (AnimIntent::Idle, clock)
    }
}

fn ghost_colour(ghost: &Ghost, state: &GhostState, is_player: bool) -> DebugColor {
    match (ghost.side, state.alive, is_player) {
        (_, _, true) => DebugColor::MAGENTA,
        (Side::Original, true, _) => RED,
        (Side::Original, false, _) => DEAD_RED,
        (Side::Ours, true, _) => CYAN,
        (Side::Ours, false, _) => DEAD_CYAN,
    }
}

fn label_text(
    ghost: &Ghost,
    state: &GhostState,
    is_player: bool,
    model: &DemoModel,
    t: f64,
) -> String {
    if is_player {
        let health = crate::demo_view_model::step_value(&model.player_health, t)
            .map_or("?".to_string(), |h| h.to_string());
        let armor = crate::demo_view_model::step_value(&model.player_armor, t).unwrap_or(0);
        return format!("ORIGINAL PLAYER {health} / {armor}");
    }
    let side = match ghost.side {
        Side::Original => "O",
        Side::Ours => "U",
    };
    match (state.alive, state.health) {
        (false, _) => format!("{side} {} (dead)", ghost.name),
        (true, Some(h)) => format!("{side} {} {h}hp", ghost.name),
        (true, None) => format!("{side} {}", ghost.name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(speed: f32, since_death: Option<f32>) -> GhostState {
        GhostState {
            pos: Vec3::ZERO,
            yaw: 0.0,
            speed,
            alive: since_death.is_none(),
            since_death,
            health: None,
        }
    }

    #[test]
    fn the_split_view_has_two_equal_halves_at_the_two_edges() {
        assert_eq!(split_half((1280, 720)), Some((640, 720)));
        let odd = (1281, 720);
        let half = split_half(odd).unwrap();
        assert_eq!(half, (640, 720));
        assert_eq!([half_left(odd, half, 0), half_left(odd, half, 1)], [0, 641]);
        assert_eq!(split_half((0, 0)), None);
        assert_eq!(split_half((1, 720)), None);
        assert_eq!(split_half((640, 0)), None);
    }

    #[test]
    fn a_positive_pitch_looks_up_whatever_the_heading() {
        for yaw in [0.0, 2.5] {
            let ahead = view_rotation(yaw, 0.3) * Vec3::NEG_Z;
            assert!((ahead.y - 0.3_f32.sin()).abs() < 1e-5, "{ahead}");
            assert!(view_rotation(yaw, -0.3).mul_vec3(Vec3::NEG_Z).y < 0.0);
        }
    }

    #[test]
    fn the_pose_follows_speed_and_death() {
        assert_eq!(pose_of(&state(0.0, None), 3.0), (AnimIntent::Idle, 3.0));
        assert_eq!(pose_of(&state(2.0, None), 3.0), (AnimIntent::Walk, 3.0));
        assert_eq!(pose_of(&state(9.0, None), 3.0), (AnimIntent::Run, 3.0));
        assert_eq!(
            pose_of(&state(9.0, Some(0.4)), 3.0),
            (AnimIntent::Death, 0.4),
            "a dead one plays its death clip from its death, not the view's clock"
        );
    }
}

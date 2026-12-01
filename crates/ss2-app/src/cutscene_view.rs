//! The view of an in-engine cutscene (roadmap T09-107): while a camera entity plays its animation
//! the picture is its shot, not the player's.
//!
//! Read from the game module's `CPlayerBrainEntity::RenderView`, `CCameraEntity::RenderView`,
//! `CWorldInfoEntity::SetCurrentCamera` and `CPlayerPuppetEntity::RenderOverlay` (the decompiled
//! tree was consulted, nothing copied); the camera's own rules are in `ss2_game::camera_shot`.
//!
//! * **Whose view.** The world has one *current camera*, set when a camera starts to play and
//!   cleared when it stops (`GameplayWorld::current_camera`). Every player's view renders through
//!   it instead of the player's own while it exists; the player's own view render (and so the
//!   weapon in hand) does not run.
//! * **Letterbox.** The camera renders into the largest rectangle of its aspect ratio
//!   (`ForceAspectRatio`: 16:9 in all 76 cameras) centred in the window, black elsewhere
//!   ([`fit_aspect`]): bars at the sides of a wider window, above and below a narrower one, none
//!   at 16:9.
//! * **Field of view.** The camera's is the horizontal one of its picture ([`fov_y_for`] turns it
//!   into the vertical one of a render that fills the window's height or width, whichever the
//!   picture rectangle does).
//! * **Fade.** The shot's fade is an overlay over the picture only: black below 1 and white above
//!   it, its alpha the distance from 1 up to 1 ([`fade_overlay`]).
//! * **Players meanwhile** are invulnerable and take no impulses (`PlaySession`), their fire
//!   buttons are released when a camera starts (`OnCameraStarted`, not modelled: the app's fire key
//!   is read from the held state), and nothing takes their movement away.
//! * **Skip.** `UserBreak1`/`UserBreak2` stop the camera when user break is enabled
//!   (`GameplayWorld::camera_user_break`); what raises them in the original was not found, so the
//!   app takes Enter, Space, a left click or the pad's south button (a stand-in).
//! * **Stand-in:** the original's HUD gets a "camera active" flag whose effect was not followed;
//!   the app draws no HUD while a camera plays (script messages included until T09-092 draws
//!   them).

use ss2_core::math::Quat;
use ss2_game::entities::GameplayWorld;
use ss2_platform_api::{GamepadButton, InputEvent, KeyCode, MouseButton};
use ss2_render_api::{Camera, Projection};
use ss2_sim::EntityId;
use ss2_ui::{Color, DrawList, Quad, Rect};

/// Whether `input` asks to skip a cutscene: Enter, Space, a left click or the pad's south button,
/// pressed (a stand-in, module docs).
pub(crate) fn is_skip_input(input: &InputEvent) -> bool {
    matches!(
        input,
        InputEvent::Key {
            key: KeyCode::Enter | KeyCode::Space,
            pressed: true,
            ..
        } | InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed: true,
        } | InputEvent::GamepadButton {
            button: GamepadButton::South,
            pressed: true,
            ..
        }
    )
}

/// A rectangle in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PxRect {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
}

/// The largest rectangle of `aspect` (width over height) centred in a `width` x `height` window and
/// the bars around it (0 to 2 rectangles, side bars or top and bottom bars).
pub(crate) fn fit_aspect(width: f32, height: f32, aspect: f32) -> (PxRect, Vec<PxRect>) {
    let full = PxRect {
        x: 0.0,
        y: 0.0,
        w: width,
        h: height,
    };
    if !(width > 0.0 && height > 0.0 && aspect.is_finite() && aspect > 0.0) {
        return (full, Vec::new());
    }
    let window = width / height;
    if (window - aspect).abs() < 1.0e-3 {
        return (full, Vec::new());
    }
    if window > aspect {
        // Wider than the picture: bars left and right.
        let w = height * aspect;
        let side = (width - w) * 0.5;
        (
            PxRect {
                x: side,
                y: 0.0,
                w,
                h: height,
            },
            vec![
                PxRect {
                    x: 0.0,
                    y: 0.0,
                    w: side,
                    h: height,
                },
                PxRect {
                    x: side + w,
                    y: 0.0,
                    w: side,
                    h: height,
                },
            ],
        )
    } else {
        let h = width / aspect;
        let band = (height - h) * 0.5;
        (
            PxRect {
                x: 0.0,
                y: band,
                w: width,
                h,
            },
            vec![
                PxRect {
                    x: 0.0,
                    y: 0.0,
                    w: width,
                    h: band,
                },
                PxRect {
                    x: 0.0,
                    y: band + h,
                    w: width,
                    h: band,
                },
            ],
        )
    }
}

/// The vertical field of view (radians) of a render that fills a window of `window_aspect`, such
/// that the picture rectangle of `picture_aspect` inside it shows the camera's horizontal field of
/// view `fov_x_degrees`: the render's height is the picture's when the window is wider, its width
/// is when it is narrower.
pub(crate) fn fov_y_for(fov_x_degrees: f32, picture_aspect: f32, window_aspect: f32) -> f32 {
    let half = (fov_x_degrees.to_radians() * 0.5).tan();
    2.0 * (half / picture_aspect.min(window_aspect).max(0.01)).atan()
}

/// The fade overlay's colour (linear RGBA) for a shot's fade value, `None` for 1 (no fade).
pub(crate) fn fade_overlay(fade: f32) -> Option<[f32; 4]> {
    if !fade.is_finite() || (fade - 1.0).abs() < 1.0e-4 {
        return None;
    }
    let alpha = (fade - 1.0).abs().min(1.0);
    let value = if fade > 1.0 { 1.0 } else { 0.0 };
    Some([value, value, value, alpha])
}

/// One frame of a cutscene: where to render from and what to draw over it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CutsceneFrame {
    /// The camera for the world render.
    pub(crate) camera: Camera,
    /// The picture's rectangle in window pixels.
    pub(crate) picture: PxRect,
    /// The black bars around it.
    pub(crate) bars: Vec<PxRect>,
    /// The fade overlay colour over the picture, when there is one.
    pub(crate) fade: Option<[f32; 4]>,
    /// The camera entity.
    pub(crate) entity: EntityId,
}

impl CutsceneFrame {
    /// Draw the bars and the fade over the world, in canvas units (`canvas` maps them to the
    /// window). `out` is cleared first: nothing of the game's HUD shows during a cutscene.
    pub(crate) fn draw_into(&self, canvas: &ss2_ui::Canvas, out: &mut DrawList) {
        out.clear();
        let to_quad = |r: &PxRect, color: [f32; 4]| {
            let a = canvas.to_canvas(ss2_ui::Vec2 { x: r.x, y: r.y });
            let b = canvas.to_canvas(ss2_ui::Vec2 {
                x: r.x + r.w,
                y: r.y + r.h,
            });
            Quad {
                rect: Rect {
                    x: a.x,
                    y: a.y,
                    w: b.x - a.x,
                    h: b.y - a.y,
                },
                color: Color(color),
            }
        };
        if let Some(color) = self.fade {
            out.quads.push(to_quad(&self.picture, color));
        }
        for bar in &self.bars {
            out.quads.push(to_quad(bar, [0.0, 0.0, 0.0, 1.0]));
        }
    }
}

/// Which play of which camera the clock was tied to, and the app time its clip started at.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Anchor {
    entity: EntityId,
    started_tick: u64,
    app_start: f32,
}

/// Follows the world's current camera (module docs).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CutsceneView {
    anchor: Option<Anchor>,
}

impl CutsceneView {
    /// The frame to show now, or `None` while no camera plays (the player's own view shows).
    /// `now` is the app's animation clock, `window` its size in pixels, `near` the near plane the
    /// player's own camera uses. A new play is tied to the app clock the first time it is seen, at
    /// the clip time the macro clock gives it, so the shot moves smoothly between simulation ticks.
    pub(crate) fn frame(
        &mut self,
        world: &GameplayWorld,
        now: f32,
        window: (f32, f32),
        near: f32,
    ) -> Option<CutsceneFrame> {
        let Some(current) = world.current_camera() else {
            self.anchor = None;
            return None;
        };
        let anchor = match self.anchor {
            Some(a) if a.entity == current.entity && a.started_tick == current.started_tick => a,
            _ => {
                let age = world.macro_clock_seconds()
                    - GameplayWorld::macro_tick_seconds(current.started_tick);
                let a = Anchor {
                    entity: current.entity,
                    started_tick: current.started_tick,
                    app_start: now - age.max(0.0),
                };
                self.anchor = Some(a);
                a
            }
        };
        let shot = world.camera_shot(current.entity, now - anchor.app_start)?;
        let (picture, bars) = fit_aspect(window.0, window.1, shot.aspect);
        let window_aspect = window.0 / window.1.max(1.0);
        let rotation = Quat::from_array(shot.rotation);
        let rotation = if rotation.is_finite() && rotation.length_squared() > 1.0e-12 {
            rotation.normalize()
        } else {
            Quat::IDENTITY
        };
        Some(CutsceneFrame {
            camera: Camera {
                position: shot.position.into(),
                rotation,
                projection: Projection::Perspective {
                    fov_y: fov_y_for(shot.fov_degrees, shot.aspect, window_aspect),
                    near,
                },
            },
            picture,
            bars,
            fade: fade_overlay(shot.fade),
            entity: current.entity,
        })
    }
}

#[cfg(test)]
#[path = "cutscene_view_tests.rs"]
mod tests;

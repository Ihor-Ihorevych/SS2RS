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
//! * **Players meanwhile** are invulnerable and take no impulses (`PlaySession`), and they stand
//!   still (T09-580): while a camera is current the player brain reads its two fire commands for
//!   the skip and nothing else, and hands the puppet empty actions ([`CutsceneLock`]).
//! * **Skip.** The primary fire command raises `UserBreak1` and the secondary one `UserBreak2`
//!   (T09-581), which stop the camera when user break is enabled
//!   (`GameplayWorld::camera_user_break`). On the pad those are the triggers (the south button is
//!   jump and does not skip). The press that skipped does not fire the weapon, and a fire key
//!   held when a camera starts is let go (`OnCameraStarted`): it fires again after a new press. Esc and Start open
//!   the pause menu as in play: the original's menu key is read apart from the camera.
//! * **Skip prompt** (ours; the original says nothing, T10-021): a press of any other key or button of the
//!   controls shows which one skips, for [`SKIP_HINT_SECONDS`]; a scene watched in peace stays clean.
//! * **Ears.** The sound listener sits at the camera while one plays ([`CutsceneView::listener`]).
//! * **A camera's own text** (`SetText`): no retail script writes one (the calls of
//!   `3_2_chifang_city` are on a camera variable bound to nothing, T09-540); not drawn here.
//! * **HUD.** Over a shot only the elements flagged "render on camera" show: the conversation
//!   line, the Netricsa icon (T09-582), the save message and the Invisibility power-up (T10-160); the
//!   flag's two other elements are of online play.

use ss2_core::math::Quat;
use ss2_game::entities::GameplayWorld;
use ss2_game::play::PlayInput;
use ss2_platform::touch::Point;
use ss2_platform_api::{Binding, InputEvent, TouchPhase};
use ss2_render_api::{Camera, Projection};
use ss2_sim::EntityId;
use ss2_ui::{Color, DrawList, Quad, Rect};

use crate::controls::{ALT_FIRE, FIRE, InHand, KeyMap};

/// Whether `input` asks to skip a cutscene (T09-581): the press of a key or button that `keys`
/// binds to primary or secondary fire. A pulled pad trigger is not an event of its own; the app
/// asks [`is_skip_binding`] when a trigger goes down.
pub(crate) fn is_skip_input(input: &InputEvent, keys: &KeyMap) -> bool {
    let Some((binding, true, false)) = crate::play_input::binding_of(input) else {
        return false;
    };
    is_skip_binding(binding, keys)
}

/// Whether pressing `binding` is a press of primary or secondary fire. The pad's south button is
/// jump, not fire, so it does not skip (T10-121): on the pad the fire commands are the triggers.
pub(crate) fn is_skip_binding(binding: Binding, keys: &KeyMap) -> bool {
    keys.has(FIRE, binding) || keys.has(ALT_FIRE, binding)
}

/// How long the skip prompt stays after the press that asked for it, seconds.
pub(crate) const SKIP_HINT_SECONDS: f32 = 3.0;

/// The longest a finger stays down in a tap, seconds.
const TAP_SECONDS: f32 = 0.35;

/// The skip prompt (T10-021): shown for a while after a press that did not skip.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SkipHint {
    left: f32,
    hand: InHand,
    /// The finger that may be tapping: its id, when it landed and where (T03-112).
    finger: Option<(u64, f32, Point)>,
}

impl SkipHint {
    /// A key or button of the controls went down during a cutscene and did not skip it.
    pub(crate) fn ask(&mut self, binding: Binding) {
        self.left = SKIP_HINT_SECONDS;
        let pad = matches!(
            binding,
            Binding::GamepadButton(_) | Binding::GamepadAxis { .. }
        );
        self.hand = InHand::of(false, pad);
    }

    /// A report about a finger during a scene (T03-112). The buttons are not drawn then, so nobody can aim at FIRE: the first
    /// tap, anywhere, asks for the prompt and the next one, while it shows, skips (`true`). A thumb that rests on the
    /// screen or slides over it, as in play, is no tap. `slop` is how far a tap may slide.
    pub(crate) fn finger(
        &mut self,
        id: u64,
        phase: TouchPhase,
        at: Point,
        now: f32,
        slop: f32,
    ) -> bool {
        match phase {
            TouchPhase::Started => self.finger = Some((id, now, at)),
            TouchPhase::Moved => {}
            TouchPhase::Cancelled => self.finger = None,
            TouchPhase::Ended => {
                let tap = self
                    .finger
                    .take_if(|(finger, ..)| *finger == id)
                    .is_some_and(|(_, since, from)| {
                        now - since <= TAP_SECONDS && (at.x - from.x).hypot(at.y - from.y) <= slop
                    });
                if tap {
                    let asked = self.left > 0.0 && self.hand == InHand::Finger;
                    self.left = if asked { 0.0 } else { SKIP_HINT_SECONDS };
                    self.hand = InHand::Finger;
                    return asked;
                }
            }
        }
        false
    }

    /// `dt` seconds later: whether the prompt shows, and for whom.
    /// `skippable` is whether a camera that may be skipped is the view; without one the prompt is over.
    pub(crate) fn step(&mut self, dt: f32, skippable: bool) -> Option<InHand> {
        if !skippable {
            self.left = 0.0;
        }
        let shown = self.left > 0.0;
        self.left = (self.left - dt).max(0.0);
        shown.then_some(self.hand)
    }
}

/// What a cutscene leaves of the player's controls (T09-580, T09-581): nothing while a camera is
/// the view, and after a skip no fire until the fire buttons have been let go.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CutsceneLock {
    camera: bool,
    wait_for_release: bool,
}

impl CutsceneLock {
    /// A fire press has just stopped the camera.
    pub(crate) fn skipped(&mut self) {
        self.wait_for_release = true;
    }

    /// Take this frame's state: whether a camera is the view, and whether primary or secondary
    /// fire is held.
    pub(crate) fn step(&mut self, camera: bool, fire_held: bool) {
        // `OnCameraStarted` lets go of the fire buttons (T09-129): a key held when a camera starts
        // does not fire when the shot ends, only a new press does.
        if camera && !self.camera {
            self.wait_for_release = true;
        }
        self.camera = camera;
        if !camera && !fire_held {
            self.wait_for_release = false;
        }
    }

    /// Whether the weapon's triggers reach the weapon.
    pub(crate) fn fire_allowed(self) -> bool {
        !self.camera && !self.wait_for_release
    }

    /// The part of `input` that reaches the player.
    pub(crate) fn filter(self, input: PlayInput) -> PlayInput {
        if self.camera {
            return PlayInput::default();
        }
        PlayInput {
            fire: input.fire && !self.wait_for_release,
            alt_fire: input.alt_fire && !self.wait_for_release,
            ..input
        }
    }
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
    /// The frame with a fade to white at `strength` of its opacity (the reduce-flashing option, T10-010b). A fade to
    /// black stays as it is: it hides what a cut would show.
    pub(crate) fn soften_flash(mut self, strength: f32) -> Self {
        if let Some([r, _, _, alpha]) = &mut self.fade
            && *r > 0.0
        {
            *alpha *= strength;
        }
        self
    }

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
    /// Where the ears are while a camera plays (T09-129): the shot's own position and rotation as a
    /// camera, `None` while none plays. It ties the play to the app clock like [`Self::frame`], so
    /// the ears and the picture agree.
    pub(crate) fn listener(&mut self, world: &GameplayWorld, now: f32) -> Option<Camera> {
        self.frame(world, now, (1280.0, 720.0), 0.1)
            .map(|f| f.camera)
    }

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
pub(crate) mod tests;

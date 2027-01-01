//! The on-screen controls of a touch screen (T03-009): a move stick under the left thumb, a look pad under the right one
//! and the buttons around it, turned into what the game understands.
//!
//! Fingers come in through [`TouchControls::event`] (one report at a time, as [`crate::touch::TouchTracker`] takes them) and
//! go out as [`TouchOutput`]s: the stick's push, a look delta, a button going down or up. Nothing here knows the
//! game's keys: the app turns a [`TouchButton`] into whatever the player has bound to that action, and the look delta
//! into mouse counts (so the look-sensitivity option applies to it as it does to a mouse). The overlay to draw is
//! [`TouchControls::overlay`], plain shapes in window pixels.
//!
//! **Layout.** Everything is laid out in the *safe rectangle* (the window less the notch and the system bars) from its
//! height, so that a phone and a tablet get the same hand-sized controls: a left half for the stick, a right half for
//! looking, the buttons in the lower-right corner (the thumb's reach) and along the top. [`TouchSettings::left_handed`]
//! mirrors it all, and a control the player has put somewhere else ([`TouchLayout`], [`crate::touch_edit`]) stays there.
//! Fingers are owned by what they landed on: a finger that lands on a button is that button's until it
//! lifts (and the fire buttons look as they move, so one thumb can fire and aim); one that lands in the stick's half is
//! the stick's (floating: the stick is centred where the finger landed); one anywhere else is the look pad's.

use std::collections::{BTreeMap, BTreeSet};

use ss2_platform_api::TouchPhase;

use crate::touch::{FingerEvent, GestureConfig, Point, TouchTracker};

/// The buttons on the screen, each standing for an action of the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TouchButton {
    /// Primary fire (held).
    Fire,
    /// Secondary fire (held).
    AltFire,
    /// Jump.
    Jump,
    /// Crouch.
    Crouch,
    /// Use what is looked at.
    Use,
    /// Throw a hand grenade.
    Grenade,
    /// Sprint (a switch: a tap turns it on, the next one off).
    Sprint,
    /// The weapon before this one.
    PreviousWeapon,
    /// The weapon after this one.
    NextWeapon,
    /// Netricsa.
    Netricsa,
    /// The pause menu.
    Pause,
    /// Mark a place for the team (only in a co-op game, [`TouchControls::set_team`]).
    Mark,
    /// Write to the team (only in a co-op game, T10-153).
    Chat,
    /// Show the players' scores (a switch; only in a co-op game, [`TouchControls::set_scores`], T03-161).
    Scores,
    /// Hold a weapon of one's own choice in each hand, or go back to one (a switch; only where the game allows combo
    /// weapons, [`TouchControls::set_combo`]).
    Combo,
    /// The weapon buttons choose the left hand's weapon (a switch; only while [`TouchButton::Combo`] is on).
    LeftHand,
}

impl TouchButton {
    /// Every button.
    pub const ALL: [TouchButton; 16] = [
        TouchButton::Fire,
        TouchButton::AltFire,
        TouchButton::Jump,
        TouchButton::Crouch,
        TouchButton::Use,
        TouchButton::Grenade,
        TouchButton::Sprint,
        TouchButton::PreviousWeapon,
        TouchButton::NextWeapon,
        TouchButton::Netricsa,
        TouchButton::Pause,
        TouchButton::Mark,
        TouchButton::Chat,
        TouchButton::Scores,
        TouchButton::Combo,
        TouchButton::LeftHand,
    ];

    /// The button's name in a file ([`TouchPart::name`]).
    fn name(self) -> &'static str {
        match self {
            TouchButton::Fire => "fire",
            TouchButton::AltFire => "alt_fire",
            TouchButton::Jump => "jump",
            TouchButton::Crouch => "crouch",
            TouchButton::Use => "use",
            TouchButton::Grenade => "grenade",
            TouchButton::Sprint => "sprint",
            TouchButton::PreviousWeapon => "previous_weapon",
            TouchButton::NextWeapon => "next_weapon",
            TouchButton::Netricsa => "netricsa",
            TouchButton::Pause => "pause",
            TouchButton::Mark => "mark",
            TouchButton::Chat => "chat",
            TouchButton::Scores => "scores",
            TouchButton::Combo => "combo",
            TouchButton::LeftHand => "left_hand",
        }
    }

    /// The short word on the button.
    pub fn label(self) -> &'static str {
        match self {
            TouchButton::Fire => "FIRE",
            TouchButton::AltFire => "ALT",
            TouchButton::Jump => "JUMP",
            TouchButton::Crouch => "DUCK",
            TouchButton::Use => "USE",
            TouchButton::Grenade => "NADE",
            TouchButton::Sprint => "RUN",
            TouchButton::PreviousWeapon => "<",
            TouchButton::NextWeapon => ">",
            TouchButton::Netricsa => "NET",
            TouchButton::Pause => "II",
            TouchButton::Mark => "MARK",
            TouchButton::Chat => "CHAT",
            TouchButton::Scores => "SCORE",
            TouchButton::Combo => "DUAL",
            TouchButton::LeftHand => "LEFT",
        }
    }

    /// Whether moving the finger that holds this button turns the view (the buttons the thumb stays on while aiming).
    fn looks(self) -> bool {
        matches!(self, TouchButton::Fire | TouchButton::AltFire)
    }

    /// Whether the button is pressed by a tap alone: a finger that lands on it and lifts again without moving (T03-144). A
    /// finger that lands on it and then drags is the stick's or the look pad's, as if it had landed beside it. These
    /// sit in the stick's half, where a thumb that is about to steer lands near them.
    fn taps(self) -> bool {
        matches!(
            self,
            TouchButton::Mark | TouchButton::Chat | TouchButton::Scores
        )
    }
}

/// A control the player can put somewhere else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TouchPart {
    /// The move stick: the place it rests at, and with it the half of the screen that is its own.
    Stick,
    /// A button.
    Button(TouchButton),
}

impl TouchPart {
    /// Every one of them.
    pub fn all() -> impl Iterator<Item = TouchPart> {
        std::iter::once(TouchPart::Stick).chain(TouchButton::ALL.map(TouchPart::Button))
    }

    /// Its name in a file.
    pub fn name(self) -> &'static str {
        match self {
            TouchPart::Stick => "stick",
            TouchPart::Button(button) => button.name(),
        }
    }
}

/// Where the player has put the controls that are not at their usual place, and how big the player has made any of them.
///
/// A place is the centre of the control, as shares (0 to 1) of the width and the height of the safe rectangle, of the
/// right-handed layout ([`TouchSettings::left_handed`] mirrors them with the rest). A size (T03-151) is a factor on top of
/// [`TouchSettings::scale`], [`MIN_PART_SIZE`] to [`MAX_PART_SIZE`]; 1 is the usual one and is not kept. A control may have a
/// size and no place, or the other way round.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TouchLayout {
    places: BTreeMap<TouchPart, (f32, f32)>,
    sizes: BTreeMap<TouchPart, f32>,
}

/// The smallest size a control can be given ([`TouchLayout::put_size`]).
pub const MIN_PART_SIZE: f32 = 0.5;
/// The largest size a control can be given.
pub const MAX_PART_SIZE: f32 = 2.0;

impl TouchLayout {
    /// Whether every control is at its usual place and of its usual size.
    pub fn is_empty(&self) -> bool {
        self.places.is_empty() && self.sizes.is_empty()
    }

    /// Put `part` at `at`; a place that is not a number is refused, one off the screen is brought to its edge.
    pub fn put(&mut self, part: TouchPart, at: (f32, f32)) {
        if at.0.is_finite() && at.1.is_finite() {
            self.places
                .insert(part, (at.0.clamp(0.0, 1.0), at.1.clamp(0.0, 1.0)));
        }
    }

    /// Where the player has put `part`, if anywhere.
    pub fn get(&self, part: TouchPart) -> Option<(f32, f32)> {
        self.places.get(&part).copied()
    }

    /// Every control that was put somewhere, and where.
    pub fn iter(&self) -> impl Iterator<Item = (TouchPart, (f32, f32))> + '_ {
        self.places.iter().map(|(part, at)| (*part, *at))
    }

    /// Make `part` `factor` times as big as usual: a size that is not a number is refused, one out of range is brought to
    /// the nearest end of it, one near the usual size (to a hundredth) is the usual size and is forgotten.
    pub fn put_size(&mut self, part: TouchPart, factor: f32) {
        if !factor.is_finite() {
            return;
        }
        let factor = (factor.clamp(MIN_PART_SIZE, MAX_PART_SIZE) * 100.0).round() / 100.0;
        if factor == 1.0 {
            self.sizes.remove(&part);
        } else {
            self.sizes.insert(part, factor);
        }
    }

    /// The size the player gave `part`, if any.
    pub fn size_of(&self, part: TouchPart) -> Option<f32> {
        self.sizes.get(&part).copied()
    }

    /// How big `part` is on top of the overall size: 1 for the usual one.
    pub fn factor(&self, part: TouchPart) -> f32 {
        self.size_of(part).unwrap_or(1.0)
    }

    /// Every control that was given a size, and which.
    pub fn sizes(&self) -> impl Iterator<Item = (TouchPart, f32)> + '_ {
        self.sizes.iter().map(|(part, size)| (*part, *size))
    }
}

/// What the player can change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchSettings {
    /// The size of the controls, [`MIN_SCALE`] to [`MAX_SCALE`] (1 is the design size).
    pub scale: f32,
    /// How opaque the controls are when no finger is on them, [`MIN_OPACITY`] to 1.
    pub opacity: f32,
    /// Mirror the layout: the stick on the right, looking and the buttons on the left.
    pub left_handed: bool,
    /// Look units (mouse counts) per pixel of a finger's move on a screen 1080 pixels high; the look-sensitivity option
    /// applies after this.
    pub look_gain: f32,
    /// A short tick under the finger when a button is pressed (T03-073). Only a phone that can give one does; elsewhere it is
    /// kept and does nothing.
    pub haptics: bool,
}

/// The smallest [`TouchSettings::scale`].
pub const MIN_SCALE: f32 = 0.6;
/// The largest [`TouchSettings::scale`].
pub const MAX_SCALE: f32 = 1.4;
/// The lowest [`TouchSettings::opacity`].
pub const MIN_OPACITY: f32 = 0.1;

impl Default for TouchSettings {
    fn default() -> Self {
        Self {
            scale: 1.0,
            opacity: 0.75,
            left_handed: false,
            look_gain: 0.5,
            haptics: true,
        }
    }
}

impl TouchSettings {
    /// The settings with every value inside its range (a value that is not a number goes back to the default).
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        let pick = |value: f32, default: f32, lo: f32, hi: f32| {
            if value.is_finite() {
                value.clamp(lo, hi)
            } else {
                default
            }
        };
        Self {
            scale: pick(self.scale, d.scale, MIN_SCALE, MAX_SCALE),
            opacity: pick(self.opacity, d.opacity, MIN_OPACITY, 1.0),
            left_handed: self.left_handed,
            look_gain: pick(self.look_gain, d.look_gain, 0.05, 5.0),
            haptics: self.haptics,
        }
    }
}

/// What the controls ask of the game.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TouchOutput {
    /// The stick's push, each axis -1 to 1: `x` to the right, `y` forward (up the screen).
    Move {
        /// Right is positive.
        x: f32,
        /// Forward is positive.
        y: f32,
    },
    /// The view turns by this many look units (mouse counts): `dx` to the right, `dy` down.
    Look {
        /// Right is positive.
        dx: f32,
        /// Down is positive.
        dy: f32,
    },
    /// A button went down or up.
    Button {
        /// Which.
        button: TouchButton,
        /// Down is `true`.
        pressed: bool,
    },
}

/// Which controls are live.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TouchMode {
    /// All of them.
    #[default]
    Play,
    /// Netricsa's page is open: only its own button (to close it) is live and drawn.
    NetricsaOpen,
}

/// What a finger landed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    Stick,
    Look,
    Button(TouchButton),
}

/// A shape of the overlay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// What it is.
    pub kind: ShapeKind,
    /// Its centre, in window pixels.
    pub center: Point,
    /// Its radius, in window pixels.
    pub radius: f32,
    /// How opaque it is, 0 to 1.
    pub alpha: f32,
}

/// What the second fire button is good for now ([`TouchControls::set_second_fire`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecondFire {
    /// The scope of the weapon in hand.
    Scope,
    /// A second gun: the left hand's, or a vehicle's.
    Gun,
}

/// What a [`Shape`] stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShapeKind {
    /// A button; `held` while a finger is on it, or while it is a switch that is on.
    Button {
        /// Which.
        button: TouchButton,
        /// A finger is on it, or it is on.
        held: bool,
    },
    /// The second fire button ([`TouchButton::AltFire`]) while it works a scope.
    Scope {
        /// A finger is on it.
        held: bool,
    },
    /// The area the stick's thumb moves in; `held` while a finger is on the stick.
    StickBase {
        /// A finger is on it.
        held: bool,
    },
    /// The stick's thumb; `held` while a finger is on the stick.
    StickThumb {
        /// A finger is on it.
        held: bool,
    },
}

/// `value` held between `low` and `high`; when the room is narrower than the thing to fit in it (`low` above `high`: a
/// window much taller than wide, or insets that take most of the width), the middle of the room. (`f32::clamp` panics
/// when its bounds are the wrong way round.)
fn fit(value: f32, low: f32, high: f32) -> f32 {
    if low <= high {
        value.clamp(low, high)
    } else {
        (low + high) / 2.0
    }
}

/// The safe rectangle, as the pixel edges of the area.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Safe {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Safe {
    fn width(&self) -> f32 {
        self.right - self.left
    }

    fn height(&self) -> f32 {
        self.bottom - self.top
    }
}

/// Where a button's centre is measured from.
#[derive(Clone, Copy)]
enum Corner {
    BottomRight,
    BottomLeft,
    TopRight,
    /// The middle of the top edge; the left-handed layout does not mirror it.
    TopMiddle,
}

/// One button of the layout: its corner, the distance from it along x and y, and its radius, all in heights of the safe
/// rectangle.
struct Slot {
    button: TouchButton,
    corner: Corner,
    x: f32,
    y: f32,
    radius: f32,
}

const fn slot(button: TouchButton, corner: Corner, x: f32, y: f32, radius: f32) -> Slot {
    Slot {
        button,
        corner,
        x,
        y,
        radius,
    }
}

/// The right-handed layout (the left-handed one is its mirror image). The thumb rests at the lower right: fire under it,
/// the others in an arc around it.
const SLOTS: [Slot; 16] = [
    slot(TouchButton::Fire, Corner::BottomRight, 0.17, 0.27, 0.115),
    // Seldom there (a scope, a second gun), so not in the best place.
    slot(TouchButton::AltFire, Corner::BottomRight, 0.57, 0.12, 0.065),
    slot(TouchButton::Jump, Corner::BottomRight, 0.12, 0.48, 0.08),
    slot(TouchButton::Crouch, Corner::BottomRight, 0.37, 0.40, 0.065),
    slot(TouchButton::Use, Corner::BottomRight, 0.58, 0.52, 0.065),
    slot(TouchButton::Grenade, Corner::BottomRight, 0.56, 0.30, 0.055),
    slot(TouchButton::Sprint, Corner::BottomRight, 0.37, 0.14, 0.075),
    slot(TouchButton::Mark, Corner::BottomLeft, 0.10, 0.66, 0.05),
    slot(TouchButton::Chat, Corner::BottomLeft, 0.25, 0.66, 0.05),
    // At the edge, where the score table it shows does not reach.
    slot(TouchButton::Scores, Corner::BottomLeft, 0.10, 0.53, 0.05),
    slot(
        TouchButton::PreviousWeapon,
        Corner::TopMiddle,
        -0.11,
        0.07,
        0.055,
    ),
    slot(
        TouchButton::NextWeapon,
        Corner::TopMiddle,
        0.11,
        0.07,
        0.055,
    ),
    slot(TouchButton::Netricsa, Corner::TopRight, 0.07, 0.07, 0.05),
    slot(TouchButton::Pause, Corner::TopRight, 0.20, 0.07, 0.05),
    slot(TouchButton::Combo, Corner::TopMiddle, 0.0, 0.07, 0.05),
    slot(
        TouchButton::LeftHand,
        Corner::BottomRight,
        0.37,
        0.54,
        0.045,
    ),
];

/// How much bigger than drawn a button is to the finger: a thumb is not precise.
const HIT_SLOP: f32 = 1.2;
/// The stick's radius, in heights.
const STICK_RADIUS: f32 = 0.17;
/// The stick's centre while no finger is on it, from the left-bottom corner, in heights.
const STICK_HOME: (f32, f32) = (0.30, 0.30);
/// How far the stick must be pushed (of its radius) before it counts.
const STICK_DEAD_ZONE: f32 = 0.12;

/// One button of the laid out screen.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placed {
    button: TouchButton,
    center: Point,
    radius: f32,
}

/// The stick while a finger is on it.
#[derive(Clone, Copy, Debug)]
struct Stick {
    id: u64,
    /// Where the stick is drawn: where the finger landed, held inside the safe rectangle.
    base: Point,
    /// Where the finger landed. The push is the finger's move since then, so a landing at the edge, where the base is
    /// held inward, pushes nothing (T03-144).
    origin: Point,
    thumb: Point,
}

/// The on-screen controls.
#[derive(Debug)]
pub struct TouchControls {
    settings: TouchSettings,
    placed: TouchLayout,
    mode: TouchMode,
    team: bool,
    /// There are scores to show.
    scores: bool,
    /// Sprinting is allowed.
    sprint: bool,
    /// What the second fire button does, if anything.
    second_fire: Option<SecondFire>,
    /// Combo weapons are allowed, and whether they are on.
    combo: Option<bool>,
    /// The switches that are on.
    lit: BTreeSet<TouchButton>,
    window: (f32, f32),
    insets: (f32, f32, f32, f32),
    safe: Safe,
    buttons: Vec<Placed>,
    tracker: TouchTracker<Owner>,
    stick: Option<Stick>,
    /// The finger holding each button that is down.
    held: BTreeMap<u64, TouchButton>,
    /// The last push reported, so only a change is.
    pushed: (f32, f32),
    out: Vec<TouchOutput>,
}

impl TouchControls {
    /// Controls for a window of `width` by `height` pixels with nothing covering its edges.
    pub fn new(settings: TouchSettings, width: u32, height: u32) -> Self {
        let mut controls = Self {
            settings: settings.sanitized(),
            placed: TouchLayout::default(),
            mode: TouchMode::Play,
            team: false,
            scores: false,
            sprint: true,
            second_fire: Some(SecondFire::Gun),
            combo: None,
            lit: BTreeSet::new(),
            window: (0.0, 0.0),
            insets: (0.0, 0.0, 0.0, 0.0),
            safe: Safe {
                left: 0.0,
                top: 0.0,
                right: 1.0,
                bottom: 1.0,
            },
            buttons: Vec::new(),
            tracker: TouchTracker::new(GestureConfig::default()),
            stick: None,
            held: BTreeMap::new(),
            pushed: (0.0, 0.0),
            out: Vec::new(),
        };
        controls.set_screen(width, height, (0.0, 0.0, 0.0, 0.0));
        controls
    }

    /// The settings in force.
    pub fn settings(&self) -> TouchSettings {
        self.settings
    }

    /// Change the settings: the layout is made again (fingers that are down keep what they hold).
    pub fn set_settings(&mut self, settings: TouchSettings) {
        let settings = settings.sanitized();
        if settings != self.settings {
            self.settings = settings;
            self.lay_out();
        }
    }

    /// Where the player has put the controls.
    pub fn layout(&self) -> &TouchLayout {
        &self.placed
    }

    /// Put the controls where `layout` says, the others at their usual places.
    pub fn set_layout(&mut self, layout: &TouchLayout) {
        if *layout != self.placed {
            self.placed = layout.clone();
            self.lay_out();
        }
    }

    /// Make `part` `factor` times as big as usual (see [`TouchLayout::put_size`]): it keeps its centre, held whole inside the
    /// safe rectangle.
    pub(crate) fn size_part(&mut self, part: TouchPart, factor: f32) {
        let before = self.placed.clone();
        self.placed.put_size(part, factor);
        if self.placed != before {
            self.lay_out();
        }
    }

    /// Put `part` as near to `at` (window pixels) as it is whole inside the safe rectangle.
    pub(crate) fn move_part(&mut self, part: TouchPart, at: Point) {
        let Some((_, radius)) = self.place_of(part) else {
            return;
        };
        let safe = self.safe;
        let x = fit(at.x, safe.left + radius, safe.right - radius);
        let y = fit(at.y, safe.top + radius, safe.bottom - radius);
        let across = (x - safe.left) / safe.width();
        let across = if self.settings.left_handed {
            1.0 - across
        } else {
            across
        };
        self.placed
            .put(part, (across, (y - safe.top) / safe.height()));
        self.lay_out();
    }

    /// The centre and the radius of `part`, in window pixels.
    pub(crate) fn place_of(&self, part: TouchPart) -> Option<(Point, f32)> {
        match part {
            TouchPart::Stick => Some((self.stick_home(), self.stick_radius())),
            TouchPart::Button(button) => self
                .buttons
                .iter()
                .find(|p| p.button == button)
                .map(|p| (p.center, p.radius)),
        }
    }

    /// The control at `at` to take hold of: of those the point is on, the nearest by share of its radius.
    pub(crate) fn part_at(&self, at: Point) -> Option<TouchPart> {
        TouchPart::all()
            .filter(|part| match part {
                TouchPart::Stick => self.mode == TouchMode::Play,
                TouchPart::Button(button) => self.live(*button),
            })
            .filter_map(|part| {
                let (center, radius) = self.place_of(part)?;
                let share = center.distance(at) / radius;
                (share <= HIT_SLOP).then_some((part, share))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(part, _)| part)
    }

    /// Where `part` is when the player has put nothing anywhere, as the right-handed layout has it at the size in force: the centre
    /// and the radius in window pixels, and the corner of the safe rectangle (or the middle of its top edge) the centre is measured
    /// from. The ready-made layouts ([`crate::touch_preset`]) are made from it.
    pub(crate) fn usual_place(&self, part: TouchPart) -> (Point, f32, Point) {
        let safe = self.safe;
        let unit = safe.height();
        let scale = self.settings.scale;
        match part {
            TouchPart::Stick => (
                Point::new(
                    safe.left + STICK_HOME.0 * unit,
                    safe.bottom - STICK_HOME.1 * unit,
                ),
                STICK_RADIUS * unit * scale,
                Point::new(safe.left, safe.bottom),
            ),
            TouchPart::Button(button) => {
                let s = SLOTS
                    .iter()
                    .find(|s| s.button == button)
                    .expect("every button has a slot");
                let (dx, dy) = (s.x * unit * scale, s.y * unit * scale);
                let (corner, centre) = match s.corner {
                    Corner::BottomRight => (
                        Point::new(safe.right, safe.bottom),
                        Point::new(safe.right - dx, safe.bottom - dy),
                    ),
                    Corner::BottomLeft => (
                        Point::new(safe.left, safe.bottom),
                        Point::new(safe.left + dx, safe.bottom - dy),
                    ),
                    Corner::TopRight => (
                        Point::new(safe.right, safe.top),
                        Point::new(safe.right - dx, safe.top + dy),
                    ),
                    Corner::TopMiddle => {
                        let middle = (safe.left + safe.right) / 2.0;
                        (
                            Point::new(middle, safe.top),
                            Point::new(middle + dx, safe.top + dy),
                        )
                    }
                };
                (centre, s.radius * unit * scale, corner)
            }
        }
    }

    /// The window in pixels and what the system covers of it (left, top, right, bottom).
    pub(crate) fn screen(&self) -> ((f32, f32), (f32, f32, f32, f32)) {
        (self.window, self.insets)
    }

    /// The safe rectangle: its left, top, right and bottom edges in window pixels.
    pub(crate) fn safe_edges(&self) -> (f32, f32, f32, f32) {
        let Safe {
            left,
            top,
            right,
            bottom,
        } = self.safe;
        (left, top, right, bottom)
    }

    /// Which controls are live.
    pub fn mode(&self) -> TouchMode {
        self.mode
    }

    /// Change which controls are live. What was held is let go: the buttons it was on may be gone.
    pub fn set_mode(&mut self, mode: TouchMode) {
        if mode != self.mode {
            self.mode = mode;
            self.release_all();
        }
    }

    /// Whether the player is one of a team: only then are there buttons to mark a place and to write with.
    pub fn set_team(&mut self, team: bool) {
        self.team = team;
    }

    /// Whether there are scores of several players: only then is there a button that shows them.
    pub fn set_scores(&mut self, scores: bool) {
        self.scores = scores;
    }

    /// Whether the game allows sprinting: only then is there a button for it.
    pub fn set_sprint(&mut self, allowed: bool) {
        self.sprint = allowed;
    }

    /// What second fire would do now: with nothing for it to do there is no button for it.
    pub fn set_second_fire(&mut self, use_of_it: Option<SecondFire>) {
        self.second_fire = use_of_it;
    }

    /// `None`: the game has no combo weapons and there is no button for them. Else whether the player holds two weapons of
    /// their own choice now, which is when the left hand's button is there too.
    pub fn set_combo(&mut self, combo: Option<bool>) {
        self.combo = combo;
        self.set_lit(TouchButton::Combo, combo == Some(true));
    }

    /// Show `button` as switched on: it looks pressed with no finger on it.
    pub fn set_lit(&mut self, button: TouchButton, on: bool) {
        if on {
            self.lit.insert(button);
        } else {
            self.lit.remove(&button);
        }
    }

    /// The window is `width` by `height` pixels and the system covers `insets` (left, top, right, bottom) of it.
    pub fn set_screen(&mut self, width: u32, height: u32, insets: (f32, f32, f32, f32)) {
        let window = (width.max(1) as f32, height.max(1) as f32);
        if window != self.window || insets != self.insets {
            self.window = window;
            self.insets = insets;
            self.lay_out();
        }
    }

    fn lay_out(&mut self) {
        let (w, h) = self.window;
        let (l, t, r, b) = self.insets;
        let mut safe = Safe {
            left: l.max(0.0),
            top: t.max(0.0),
            right: w - r.max(0.0),
            bottom: h - b.max(0.0),
        };
        if safe.width() < 1.0 || safe.height() < 1.0 {
            safe = Safe {
                left: 0.0,
                top: 0.0,
                right: w,
                bottom: h,
            };
        }
        self.safe = safe;
        let unit = safe.height();
        let scale = self.settings.scale;
        let mirror = self.settings.left_handed;
        self.buttons = SLOTS
            .iter()
            .map(|s| {
                // The whole layout grows or shrinks about its corners, so that bigger buttons never run into each other.
                let (dx, dy) = (s.x * unit * scale, s.y * unit * scale);
                let radius =
                    s.radius * unit * scale * self.placed.factor(TouchPart::Button(s.button));
                let own = self.placed.get(TouchPart::Button(s.button));
                let (x, y) = match (own, s.corner) {
                    (Some((x, y)), _) => {
                        (safe.left + x * safe.width(), safe.top + y * safe.height())
                    }
                    (None, Corner::BottomRight) => (safe.right - dx, safe.bottom - dy),
                    (None, Corner::BottomLeft) => (safe.left + dx, safe.bottom - dy),
                    (None, Corner::TopRight) => (safe.right - dx, safe.top + dy),
                    (None, Corner::TopMiddle) => {
                        ((safe.left + safe.right) / 2.0 + dx, safe.top + dy)
                    }
                };
                // Keep the whole button on the screen even at the largest scale.
                let x = fit(x, safe.left + radius, safe.right - radius);
                let y = fit(y, safe.top + radius, safe.bottom - radius);
                // The two along the top are a pair that points left and right: they keep their sides, unless the player
                // has put them somewhere.
                let x = if mirror && (own.is_some() || !matches!(s.corner, Corner::TopMiddle)) {
                    safe.left + safe.right - x
                } else {
                    x
                };
                Placed {
                    button: s.button,
                    center: Point::new(x, y),
                    radius,
                }
            })
            .collect();
    }

    fn live(&self, button: TouchButton) -> bool {
        match self.mode {
            TouchMode::Play => match button {
                TouchButton::Mark | TouchButton::Chat => self.team,
                TouchButton::Scores => self.scores,
                TouchButton::Sprint => self.sprint,
                TouchButton::AltFire => self.second_fire.is_some(),
                TouchButton::Combo => self.combo.is_some(),
                TouchButton::LeftHand => self.combo == Some(true),
                _ => true,
            },
            TouchMode::NetricsaOpen => button == TouchButton::Netricsa,
        }
    }

    fn button_at(&self, at: Point) -> Option<TouchButton> {
        // The nearest, by share of its radius, of the buttons the point is on (the slop can overlap two).
        self.buttons
            .iter()
            .filter(|p| self.live(p.button))
            .map(|p| (p, p.center.distance(at) / p.radius))
            .filter(|(_, share)| *share <= HIT_SLOP)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(p, _)| p.button)
    }

    /// The stick's radius in pixels.
    fn stick_radius(&self) -> f32 {
        STICK_RADIUS
            * self.safe.height()
            * self.settings.scale
            * self.placed.factor(TouchPart::Stick)
    }

    /// Where the stick sits while no finger is on it.
    fn stick_home(&self) -> Point {
        let safe = self.safe;
        let unit = safe.height();
        let radius = self.stick_radius();
        let (x, y) = match self.placed.get(TouchPart::Stick) {
            Some((x, y)) => (
                fit(
                    safe.left + x * safe.width(),
                    safe.left + radius,
                    safe.right - radius,
                ),
                fit(safe.top + y * unit, safe.top + radius, safe.bottom - radius),
            ),
            // A stick the player made bigger still rests at its usual place, held whole on the screen.
            None if self.placed.size_of(TouchPart::Stick).is_some() => (
                fit(
                    safe.left + STICK_HOME.0 * unit,
                    safe.left + radius,
                    safe.right - radius,
                ),
                fit(
                    safe.bottom - STICK_HOME.1 * unit,
                    safe.top + radius,
                    safe.bottom - radius,
                ),
            ),
            None => (
                safe.left + STICK_HOME.0 * unit,
                safe.bottom - STICK_HOME.1 * unit,
            ),
        };
        let x = if self.settings.left_handed {
            safe.left + safe.right - x
        } else {
            x
        };
        Point::new(x, y)
    }

    /// Whether `at` is in the half of the screen the stick owns: the one it rests in.
    fn in_stick_half(&self, at: Point) -> bool {
        let middle = (self.safe.left + self.safe.right) / 2.0;
        let left = match self.placed.get(TouchPart::Stick) {
            Some((x, _)) => (x <= 0.5) != self.settings.left_handed,
            None => !self.settings.left_handed,
        };
        (at.x < middle) == left
    }

    fn claim(&self, at: Point) -> Option<Owner> {
        if let Some(button) = self.button_at(at) {
            return Some(Owner::Button(button));
        }
        if self.mode == TouchMode::NetricsaOpen {
            return None;
        }
        if self.in_stick_half(at) {
            // One stick: a second finger in its half has nothing to do.
            return self.stick.is_none().then_some(Owner::Stick);
        }
        Some(Owner::Look)
    }

    /// Whether a finger landing at `at` would belong to the controls (a button, the stick, the look pad): with Netricsa's
    /// page open only its own button, so that the rest of the screen is the page's to scroll.
    pub fn claims(&self, at: Point) -> bool {
        self.claim(at).is_some()
    }

    /// Whether a finger landing at `at` would press a button.
    pub fn on_button(&self, at: Point) -> bool {
        matches!(self.claim(at), Some(Owner::Button(_)))
    }

    /// One report about a finger, at time `now` (seconds on any steady clock).
    pub fn event(&mut self, id: u64, phase: TouchPhase, at: Point, now: f32) {
        // A landing on an id that is still down (its lift was lost) lets the old finger go first: what it held (the stick)
        // is free for the new one (T03-144).
        if phase == TouchPhase::Started && self.tracker.finger(id).is_some() {
            for event in self
                .tracker
                .event_all(id, TouchPhase::Cancelled, at, now, |_| None)
            {
                self.apply(event);
            }
        }
        let claim = self.claim(at);
        let events = self.tracker.event_all(id, phase, at, now, |_| claim);
        for event in events {
            self.apply(event);
        }
    }

    fn apply(&mut self, event: FingerEvent<Owner>) {
        let lifted = matches!(event, FingerEvent::Up { .. });
        match event {
            FingerEvent::Down { id, owner, at } => match owner {
                Owner::Button(button) => {
                    let held_already = self.held.values().any(|b| *b == button);
                    self.held.insert(id, button);
                    // A button of a tap waits for the lift: the landing may be the start of a drag. One that another finger
                    // holds is down already (T03-168).
                    if !button.taps() && !held_already {
                        self.out.push(TouchOutput::Button {
                            button,
                            pressed: true,
                        });
                    }
                }
                Owner::Stick => self.land_stick(id, at),
                Owner::Look => {}
            },
            FingerEvent::Moved {
                id,
                owner,
                delta,
                at,
                from_start,
            } => match owner {
                Owner::Look => self.look(delta),
                Owner::Button(button) if button.looks() => self.look(delta),
                Owner::Button(button) if button.taps() => {
                    self.drag_off_a_tap_button(id, at, from_start);
                }
                Owner::Button(_) => {}
                Owner::Stick => {
                    if let Some(stick) = &mut self.stick
                        && stick.id == id
                    {
                        stick.thumb = at;
                        self.push_stick();
                    }
                }
            },
            FingerEvent::Up { id, owner, .. } | FingerEvent::Cancelled { id, owner } => match owner
            {
                Owner::Button(_) => {
                    if let Some(button) = self.held.remove(&id) {
                        // A button of a tap is pressed by the lift (a finger the system took away presses nothing).
                        if button.taps() {
                            if lifted {
                                for pressed in [true, false] {
                                    self.out.push(TouchOutput::Button { button, pressed });
                                }
                            }
                        } else if !self.held.values().any(|b| *b == button) {
                            self.out.push(TouchOutput::Button {
                                button,
                                pressed: false,
                            });
                        }
                    }
                }
                Owner::Stick => {
                    if self.stick.is_some_and(|s| s.id == id) {
                        self.stick = None;
                        self.push_stick();
                    }
                }
                Owner::Look => {}
            },
        }
    }

    /// A finger landed on the stick's half at `at`: the stick is drawn there (inside the safe rectangle) and the push is
    /// measured from where the finger landed.
    fn land_stick(&mut self, id: u64, at: Point) {
        let radius = self.stick_radius();
        let base = Point::new(
            fit(at.x, self.safe.left + radius, self.safe.right - radius),
            fit(at.y, self.safe.top + radius, self.safe.bottom - radius),
        );
        self.stick = Some(Stick {
            id,
            base,
            origin: at,
            thumb: at,
        });
        self.push_stick();
    }

    /// The finger `id` landed on a button of a tap and has moved (to `at`, `from_start` from where it landed): once it is
    /// past the slop it is no tap, and no button: it is the stick's, or the look pad's, as if it had landed beside the button.
    fn drag_off_a_tap_button(&mut self, id: u64, at: Point, from_start: Point) {
        if from_start.x.hypot(from_start.y) <= self.tracker.config().slop {
            return;
        }
        self.held.remove(&id);
        let start = Point::new(at.x - from_start.x, at.y - from_start.y);
        if !self.in_stick_half(start) {
            self.tracker.set_owner(id, Owner::Look);
            self.look(from_start);
        } else if self.stick.is_none() {
            self.tracker.set_owner(id, Owner::Stick);
            self.land_stick(id, start);
            if let Some(stick) = &mut self.stick {
                stick.thumb = at;
            }
            self.push_stick();
        } else {
            // One stick: a second finger in its half has nothing to do.
            let _ = self
                .tracker
                .event_all(id, TouchPhase::Cancelled, at, 0.0, |_| None);
        }
    }

    fn look(&mut self, delta: Point) {
        // The same swipe turns a tall screen and a short one alike: the gain is for 1080 pixels of height.
        let gain = self.settings.look_gain * 1080.0 / self.window.1;
        self.out.push(TouchOutput::Look {
            dx: delta.x * gain,
            dy: delta.y * gain,
        });
    }

    /// The stick's push now, from where its thumb is; reported when it changed.
    fn push_stick(&mut self) {
        let push = match self.stick {
            None => (0.0, 0.0),
            Some(stick) => {
                let radius = self.stick_radius();
                let (dx, dy) = (
                    stick.thumb.x - stick.origin.x,
                    stick.thumb.y - stick.origin.y,
                );
                let far = dx.hypot(dy);
                let length = far / radius;
                if length <= STICK_DEAD_ZONE {
                    (0.0, 0.0)
                } else {
                    // Past the dead zone the push grows from nothing to full at the rim, whichever way it points.
                    let strength = ((length - STICK_DEAD_ZONE) / (1.0 - STICK_DEAD_ZONE)).min(1.0);
                    (dx / far * strength, -dy / far * strength)
                }
            }
        };
        if push != self.pushed {
            self.pushed = push;
            self.out.push(TouchOutput::Move {
                x: push.0,
                y: push.1,
            });
        }
    }

    /// Whether a finger is on the controls, or something they asked has not been taken yet.
    pub fn is_busy(&self) -> bool {
        !self.tracker.is_empty()
            || self.stick.is_some()
            || !self.held.is_empty()
            || !self.out.is_empty()
    }

    /// Everything the controls have asked since the last call.
    pub fn take_outputs(&mut self) -> Vec<TouchOutput> {
        std::mem::take(&mut self.out)
    }

    /// Let go of everything held: buttons up, the stick back to the middle (the app lost the focus, a menu opened).
    pub fn release_all(&mut self) {
        for event in self.tracker.cancel_all() {
            self.apply(event);
        }
        self.held.clear();
        self.stick = None;
        self.push_stick();
    }

    /// The shapes to draw, back to front, in window pixels.
    pub fn overlay(&self) -> Vec<Shape> {
        let idle = self.settings.opacity;
        let live = (idle * 1.9).min(1.0);
        let mut shapes = Vec::new();
        if self.mode == TouchMode::Play {
            let radius = self.stick_radius();
            match self.stick {
                Some(stick) => {
                    shapes.push(Shape {
                        kind: ShapeKind::StickBase { held: true },
                        center: stick.base,
                        radius,
                        alpha: idle,
                    });
                    // The thumb stays in the base: it is drawn as far from the base's middle as the finger is from where it
                    // landed (the same place unless the base was held inward from an edge).
                    let (dx, dy) = (
                        stick.thumb.x - stick.origin.x,
                        stick.thumb.y - stick.origin.y,
                    );
                    let reach = dx.hypot(dy).max(f32::EPSILON);
                    let k = (radius / reach).min(1.0);
                    shapes.push(Shape {
                        kind: ShapeKind::StickThumb { held: true },
                        center: Point::new(stick.base.x + dx * k, stick.base.y + dy * k),
                        radius: radius * 0.45,
                        alpha: live,
                    });
                }
                None => {
                    let home = self.stick_home();
                    shapes.push(Shape {
                        kind: ShapeKind::StickBase { held: false },
                        center: home,
                        radius,
                        alpha: idle * 0.8,
                    });
                    shapes.push(Shape {
                        kind: ShapeKind::StickThumb { held: false },
                        center: home,
                        radius: radius * 0.45,
                        alpha: idle,
                    });
                }
            }
        }
        for placed in self.buttons.iter().filter(|p| self.live(p.button)) {
            let held = self.lit.contains(&placed.button)
                || self.held.values().any(|b| *b == placed.button);
            let scope = placed.button == TouchButton::AltFire
                && self.second_fire == Some(SecondFire::Scope);
            shapes.push(Shape {
                kind: if scope {
                    ShapeKind::Scope { held }
                } else {
                    ShapeKind::Button {
                        button: placed.button,
                        held,
                    }
                },
                center: placed.center,
                radius: placed.radius,
                alpha: if held { live } else { idle },
            });
        }
        shapes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_much_taller_than_wide_lays_out_without_panicking() {
        // 20:9 held upright (a phone in portrait, a split-screen strip): the stick is wider than the room it must stay in.
        for (width, height) in [(1080, 2400), (300, 2400), (1, 2400), (40, 40)] {
            let mut c = TouchControls::new(TouchSettings::default(), width, height);
            for a in &c.buttons {
                assert!(
                    a.center.x.is_finite() && a.center.y.is_finite(),
                    "{:?}",
                    a.button
                );
            }
            for (i, (fx, fy)) in [(0.1, 0.9), (0.5, 0.5), (0.2, 0.7), (0.9, 0.9)]
                .into_iter()
                .enumerate()
            {
                let at = Point::new(width as f32 * fx, height as f32 * fy);
                c.event(i as u64, TouchPhase::Started, at, 0.0);
                c.event(i as u64, TouchPhase::Ended, at, 0.1);
            }
        }
    }

    fn controls() -> TouchControls {
        TouchControls::new(TouchSettings::default(), 2400, 1080)
    }

    fn center_of(c: &TouchControls, button: TouchButton) -> Point {
        c.buttons
            .iter()
            .find(|p| p.button == button)
            .unwrap()
            .center
    }

    fn radius_of(c: &TouchControls, button: TouchButton) -> f32 {
        c.buttons
            .iter()
            .find(|p| p.button == button)
            .unwrap()
            .radius
    }

    fn down(c: &mut TouchControls, id: u64, at: Point) {
        c.event(id, TouchPhase::Started, at, 0.0);
    }

    fn drag(c: &mut TouchControls, id: u64, at: Point) {
        c.event(id, TouchPhase::Moved, at, 0.1);
    }

    fn up(c: &mut TouchControls, id: u64, at: Point) {
        c.event(id, TouchPhase::Ended, at, 0.2);
    }

    fn pressed(button: TouchButton, pressed: bool) -> TouchOutput {
        TouchOutput::Button { button, pressed }
    }

    #[test]
    fn every_button_is_on_the_screen_and_no_two_overlap() {
        let screens = [
            (2400, 1080, 1.0),
            (1920, 1080, 1.4),
            (1280, 720, 0.6),
            (2560, 1600, 1.4),
            (1600, 1200, 1.4),
        ];
        for (width, height, scale) in screens {
            for left_handed in [false, true] {
                let settings = TouchSettings {
                    scale,
                    left_handed,
                    ..TouchSettings::default()
                };
                let c = TouchControls::new(settings, width, height);
                for a in &c.buttons {
                    assert!(
                        a.center.x - a.radius >= -0.5
                            && a.center.x + a.radius <= width as f32 + 0.5
                            && a.center.y - a.radius >= -0.5
                            && a.center.y + a.radius <= height as f32 + 0.5,
                        "{:?} is off a {width}x{height} screen at scale {scale}",
                        a.button
                    );
                    for b in &c.buttons {
                        if a.button < b.button {
                            assert!(
                                a.center.distance(b.center) >= a.radius + b.radius,
                                "{:?} and {:?} overlap on {width}x{height} at scale {scale}",
                                a.button,
                                b.button
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_left_handed_layout_is_the_mirror_image() {
        let right = controls();
        let left = TouchControls::new(
            TouchSettings {
                left_handed: true,
                ..TouchSettings::default()
            },
            2400,
            1080,
        );
        for a in &right.buttons {
            let b = left.buttons.iter().find(|p| p.button == a.button).unwrap();
            if matches!(
                a.button,
                TouchButton::PreviousWeapon | TouchButton::NextWeapon
            ) {
                // An arrow to the left stays the left one.
                assert_eq!(a.center, b.center);
                continue;
            }
            assert!(
                (a.center.x + b.center.x - 2400.0).abs() < 0.01,
                "{:?}",
                a.button
            );
            assert!((a.center.y - b.center.y).abs() < 0.01);
        }
        // The fire button is under the right thumb, or the left one; the stick is on the other side.
        assert!(center_of(&right, TouchButton::Fire).x > 1200.0);
        assert!(center_of(&left, TouchButton::Fire).x < 1200.0);
        assert!(right.stick_home().x < 1200.0 && left.stick_home().x > 1200.0);
    }

    #[test]
    fn the_controls_stay_inside_a_notch() {
        let mut c = controls();
        c.set_screen(2400, 1080, (140.0, 0.0, 60.0, 30.0));
        for p in &c.buttons {
            assert!(p.center.x - p.radius >= 140.0 - 0.5, "{:?}", p.button);
            assert!(p.center.x + p.radius <= 2340.0 + 0.5, "{:?}", p.button);
            assert!(p.center.y + p.radius <= 1050.0 + 0.5, "{:?}", p.button);
        }
        assert!(c.stick_home().x - c.stick_radius() >= 140.0 - 0.5);
    }

    #[test]
    fn two_thumbs_move_and_look_at_once_and_each_keeps_its_own_finger() {
        let mut c = controls();
        // The left thumb lands low in the stick's half; the right one in the middle of the look pad.
        down(&mut c, 1, Point::new(400.0, 800.0));
        down(&mut c, 2, Point::new(1500.0, 300.0));
        assert!(c.take_outputs().is_empty(), "landing alone moves nothing");
        // The stick is pushed to the right and a little forward, past its dead zone.
        let r = c.stick_radius();
        drag(&mut c, 1, Point::new(400.0 + r * 0.6, 800.0 - r * 0.3));
        let out = c.take_outputs();
        let [TouchOutput::Move { x, y }] = out[..] else {
            panic!("one stick report: {out:?}");
        };
        assert!(x > 0.3 && x < 1.0, "{x}");
        assert!(y > 0.1 && y < x, "forward is up the screen: {y}");
        // The right thumb drags left and down: the view turns that way.
        drag(&mut c, 2, Point::new(1450.0, 340.0));
        let out = c.take_outputs();
        let [TouchOutput::Look { dx, dy }] = out[..] else {
            panic!("one look: {out:?}");
        };
        assert!(dx < 0.0 && dy > 0.0, "{dx} {dy}");
        // The left thumb wanders across into the look pad's half: still the stick's, no look comes of it.
        drag(&mut c, 1, Point::new(1700.0, 800.0));
        let out = c.take_outputs();
        assert!(
            out.iter().all(|o| matches!(o, TouchOutput::Move { .. })),
            "the stick's finger never looks: {out:?}"
        );
        // Lifting the stick finger centres the stick; the look finger is untouched.
        up(&mut c, 1, Point::new(1700.0, 800.0));
        assert_eq!(c.take_outputs(), vec![TouchOutput::Move { x: 0.0, y: 0.0 }]);
        drag(&mut c, 2, Point::new(1440.0, 340.0));
        assert!(matches!(c.take_outputs()[..], [TouchOutput::Look { .. }]));
    }

    #[test]
    fn the_stick_has_a_dead_zone_and_tops_out_at_its_rim_whichever_way_it_points() {
        let mut c = controls();
        down(&mut c, 1, Point::new(500.0, 700.0));
        let r = c.stick_radius();
        drag(&mut c, 1, Point::new(500.0 + r * 0.05, 700.0));
        assert!(
            c.take_outputs().is_empty(),
            "a twitch inside the dead zone is nothing"
        );
        drag(&mut c, 1, Point::new(500.0, 700.0 + r * 5.0));
        let out = c.take_outputs();
        let [TouchOutput::Move { x, y }] = out[..] else {
            panic!("{out:?}");
        };
        assert!(
            x.abs() < 1e-4 && (y + 1.0).abs() < 1e-4,
            "a long way back is full backward: {x} {y}"
        );
        drag(&mut c, 1, Point::new(500.0 + r * 5.0, 700.0 - r * 5.0));
        let out = c.take_outputs();
        let [TouchOutput::Move { x, y }] = out[..] else {
            panic!("{out:?}");
        };
        assert!(
            (x.hypot(y) - 1.0).abs() < 1e-4,
            "never more than full: {}",
            x.hypot(y)
        );
        assert!(
            (x - y).abs() < 1e-4 && x > 0.0,
            "up and to the right alike: {x} {y}"
        );
    }

    #[test]
    fn the_stick_floats_to_where_the_finger_landed_but_stays_on_the_screen() {
        let mut c = controls();
        down(&mut c, 1, Point::new(5.0, 1075.0));
        let stick = c.stick.unwrap();
        let r = c.stick_radius();
        assert!((stick.base.x - r).abs() < 0.01 && (stick.base.y - (1080.0 - r)).abs() < 0.01);
        // The thumb is drawn inside the base, however far the finger is from it.
        let shapes = c.overlay();
        let thumb = shapes
            .iter()
            .find(|s| matches!(s.kind, ShapeKind::StickThumb { .. }))
            .unwrap();
        assert!(thumb.center.distance(stick.base) <= r + 0.01);
    }

    #[test]
    fn a_button_is_down_while_its_finger_is_and_the_fire_thumb_aims() {
        let mut c = controls();
        let fire = center_of(&c, TouchButton::Fire);
        down(&mut c, 3, fire);
        assert_eq!(c.take_outputs(), vec![pressed(TouchButton::Fire, true)]);
        // The thumb rolls up and to the left while it holds the button: the view turns, the button stays down.
        drag(&mut c, 3, Point::new(fire.x - 60.0, fire.y - 40.0));
        let out = c.take_outputs();
        assert!(
            matches!(out[..], [TouchOutput::Look { dx, dy }] if dx < 0.0 && dy < 0.0),
            "{out:?}"
        );
        up(&mut c, 3, Point::new(fire.x - 60.0, fire.y - 40.0));
        assert_eq!(c.take_outputs(), vec![pressed(TouchButton::Fire, false)]);
    }

    #[test]
    fn buttons_that_are_not_for_aiming_do_not_look_and_can_be_held_together() {
        let mut c = controls();
        let jump = center_of(&c, TouchButton::Jump);
        let fire = center_of(&c, TouchButton::Fire);
        down(&mut c, 1, jump);
        down(&mut c, 2, fire);
        drag(&mut c, 1, Point::new(jump.x - 100.0, jump.y));
        assert_eq!(
            c.take_outputs(),
            vec![
                pressed(TouchButton::Jump, true),
                pressed(TouchButton::Fire, true)
            ],
            "two presses and no look"
        );
        // A cancelled finger lets go as a lifted one does.
        c.event(2, TouchPhase::Cancelled, fire, 0.3);
        assert_eq!(c.take_outputs(), vec![pressed(TouchButton::Fire, false)]);
    }

    #[test]
    fn a_button_under_two_fingers_is_let_go_by_the_last() {
        let mut c = controls();
        let at = center_of(&c, TouchButton::Fire);
        let fire = |pressed| {
            vec![TouchOutput::Button {
                button: TouchButton::Fire,
                pressed,
            }]
        };
        c.event(1, TouchPhase::Started, at, 0.0);
        assert_eq!(c.take_outputs(), fire(true));
        c.event(2, TouchPhase::Started, at, 0.1);
        c.event(1, TouchPhase::Ended, at, 0.2);
        assert_eq!(c.take_outputs(), [], "the second finger holds it");
        c.event(2, TouchPhase::Cancelled, at, 0.3);
        assert_eq!(c.take_outputs(), fire(false));
    }

    #[test]
    fn a_finger_on_the_look_pad_that_moves_into_a_button_does_not_press_it() {
        let mut c = controls();
        let jump = center_of(&c, TouchButton::Jump);
        down(&mut c, 1, Point::new(1500.0, 200.0));
        drag(&mut c, 1, jump);
        let out = c.take_outputs();
        assert!(
            out.iter().all(|o| matches!(o, TouchOutput::Look { .. })),
            "{out:?}"
        );
    }

    #[test]
    fn a_look_swipe_turns_a_tall_screen_less_than_a_short_one_by_their_heights() {
        let look = |c: &mut TouchControls| match c.take_outputs()[..] {
            [TouchOutput::Look { dy, .. }] => dy,
            ref other => panic!("{other:?}"),
        };
        let mut tall = TouchControls::new(TouchSettings::default(), 2160, 2160);
        let mut short = TouchControls::new(TouchSettings::default(), 2160, 1080);
        // The same 100 pixels from the same spot of the look pad.
        for c in [&mut tall, &mut short] {
            down(c, 1, Point::new(1700.0, 300.0));
            drag(c, 1, Point::new(1700.0, 400.0));
        }
        let (tall, short) = (look(&mut tall), look(&mut short));
        assert!((short / tall - 2.0).abs() < 1e-3, "{tall} {short}");
        assert!(
            (short - 100.0 * TouchSettings::default().look_gain).abs() < 1e-3,
            "at 1080 pixels high the gain is the setting itself: {short}"
        );
    }

    #[test]
    fn letting_go_of_everything_frees_buttons_and_centres_the_stick() {
        let mut c = controls();
        down(&mut c, 1, Point::new(400.0, 800.0));
        let at = center_of(&c, TouchButton::Fire);
        down(&mut c, 2, at);
        let at = center_of(&c, TouchButton::Sprint);
        down(&mut c, 3, at);
        let r = c.stick_radius();
        drag(&mut c, 1, Point::new(400.0 + r, 800.0));
        c.take_outputs();
        c.release_all();
        let out = c.take_outputs();
        assert!(out.contains(&pressed(TouchButton::Fire, false)), "{out:?}");
        assert!(
            out.contains(&pressed(TouchButton::Sprint, false)),
            "{out:?}"
        );
        assert!(
            out.contains(&TouchOutput::Move { x: 0.0, y: 0.0 }),
            "{out:?}"
        );
        assert!(
            c.overlay()
                .iter()
                .all(|s| !matches!(s.kind, ShapeKind::Button { held: true, .. }))
        );
        // The fingers are gone: a late lift says nothing.
        up(&mut c, 2, Point::new(0.0, 0.0));
        assert!(c.take_outputs().is_empty());
    }

    #[test]
    fn with_netricsa_open_only_its_button_is_live_and_drawn() {
        let mut c = controls();
        let at = center_of(&c, TouchButton::Fire);
        down(&mut c, 1, at);
        c.take_outputs();
        c.set_mode(TouchMode::NetricsaOpen);
        assert_eq!(
            c.take_outputs(),
            vec![pressed(TouchButton::Fire, false)],
            "what was held is let go"
        );
        let shapes = c.overlay();
        assert_eq!(shapes.len(), 1, "{shapes:?}");
        assert!(matches!(
            shapes[0].kind,
            ShapeKind::Button {
                button: TouchButton::Netricsa,
                ..
            }
        ));
        let at = center_of(&c, TouchButton::Fire);
        down(&mut c, 2, at);
        down(&mut c, 3, Point::new(1500.0, 300.0));
        assert!(c.take_outputs().is_empty(), "nothing else answers");
        let at = center_of(&c, TouchButton::Netricsa);
        down(&mut c, 4, at);
        assert_eq!(c.take_outputs(), vec![pressed(TouchButton::Netricsa, true)]);
    }

    #[test]
    fn the_team_buttons_are_there_only_in_a_team() {
        for button in [TouchButton::Mark, TouchButton::Chat] {
            let mut c = controls();
            let at = center_of(&c, button);
            assert_ne!(c.button_at(at), Some(button));
            c.set_team(true);
            assert_eq!(c.button_at(at), Some(button));
            c.set_mode(TouchMode::NetricsaOpen);
            assert_ne!(c.button_at(at), Some(button));
        }
    }

    /// T03-161: a recording that is watched has scores, and nobody to write to.
    #[test]
    fn the_scores_button_is_there_without_the_team_buttons_and_is_pressed_by_a_tap() {
        let mut c = controls();
        let at = center_of(&c, TouchButton::Scores);
        assert_ne!(c.button_at(at), Some(TouchButton::Scores));
        c.set_scores(true);
        assert_eq!(c.button_at(at), Some(TouchButton::Scores));
        let chat = center_of(&c, TouchButton::Chat);
        assert_ne!(c.button_at(chat), Some(TouchButton::Chat));
        down(&mut c, 1, at);
        assert!(c.take_outputs().is_empty(), "it may be the stick's");
        up(&mut c, 1, at);
        assert_eq!(
            c.take_outputs(),
            vec![
                pressed(TouchButton::Scores, true),
                pressed(TouchButton::Scores, false)
            ]
        );
    }

    #[test]
    fn the_buttons_of_what_the_game_does_not_allow_are_not_there() {
        let mut c = controls();
        let shown = |c: &TouchControls, button| {
            c.overlay()
                .iter()
                .any(|s| matches!(s.kind, ShapeKind::Button { button: b, .. } if b == button))
        };
        assert!(shown(&c, TouchButton::Sprint));
        assert!(!shown(&c, TouchButton::Combo) && !shown(&c, TouchButton::LeftHand));
        c.set_combo(Some(false));
        assert!(shown(&c, TouchButton::Combo) && !shown(&c, TouchButton::LeftHand));
        c.set_combo(Some(true));
        assert!(shown(&c, TouchButton::LeftHand));
        c.set_combo(None);
        c.set_sprint(false);
        for button in [
            TouchButton::Sprint,
            TouchButton::Combo,
            TouchButton::LeftHand,
        ] {
            assert!(!shown(&c, button));
            assert_ne!(c.button_at(center_of(&c, button)), Some(button));
        }
    }

    #[test]
    fn second_fire_is_there_only_while_it_does_something() {
        let mut c = controls();
        let at = center_of(&c, TouchButton::AltFire);
        c.set_second_fire(Some(SecondFire::Scope));
        let scope = |c: &TouchControls, held| {
            c.overlay()
                .iter()
                .any(|s| s.kind == ShapeKind::Scope { held } && s.center == at)
        };
        assert!(scope(&c, false));
        down(&mut c, 1, at);
        assert!(scope(&c, true));
        assert_eq!(c.take_outputs(), [pressed(TouchButton::AltFire, true)]);
        // The rifle is put away under the finger: the button goes, and is let go with the finger.
        c.set_second_fire(None);
        let count = c.overlay().len();
        c.event(1, TouchPhase::Ended, at, 0.0);
        assert_eq!(c.take_outputs(), [pressed(TouchButton::AltFire, false)]);
        assert_ne!(c.button_at(at), Some(TouchButton::AltFire));
        c.set_second_fire(Some(SecondFire::Gun));
        assert_eq!(c.overlay().len(), count + 1);
        assert_eq!(c.button_at(at), Some(TouchButton::AltFire));
    }

    #[test]
    fn a_switch_that_is_on_looks_pressed_without_a_finger() {
        let mut c = controls();
        let held = |c: &TouchControls, button| {
            c.overlay().iter().any(
                |s| matches!(s.kind, ShapeKind::Button { button: b, held: true } if b == button),
            )
        };
        assert!(!held(&c, TouchButton::Sprint));
        c.set_lit(TouchButton::Sprint, true);
        assert!(held(&c, TouchButton::Sprint));
        c.release_all();
        assert!(held(&c, TouchButton::Sprint), "no finger held it");
        c.set_lit(TouchButton::Sprint, false);
        assert!(!held(&c, TouchButton::Sprint));
        c.set_combo(Some(true));
        assert!(held(&c, TouchButton::Combo));
    }

    #[test]
    fn a_control_the_player_moved_is_there_on_every_screen_and_hand() {
        let fire = TouchPart::Button(TouchButton::Fire);
        let mut c = controls();
        let usual = center_of(&c, TouchButton::Jump);
        c.move_part(fire, Point::new(1200.0, 540.0));
        assert_eq!(center_of(&c, TouchButton::Fire), Point::new(1200.0, 540.0));
        assert_eq!(center_of(&c, TouchButton::Jump), usual, "only that one");
        // Pressing it there works, and where it was nobody is.
        down(&mut c, 1, Point::new(1200.0, 540.0));
        assert_eq!(c.take_outputs(), vec![pressed(TouchButton::Fire, true)]);
        up(&mut c, 1, Point::new(1200.0, 540.0));
        // A corner of the screen: it stays whole on it.
        c.move_part(fire, Point::new(-500.0, 9000.0));
        let (at, r) = (
            center_of(&c, TouchButton::Fire),
            radius_of(&c, TouchButton::Fire),
        );
        assert!((at.x - r).abs() < 0.1 && (at.y - (1080.0 - r)).abs() < 0.1);
        // Another screen with a notch: still in its corner, still whole.
        c.set_screen(1600, 1200, (100.0, 0.0, 0.0, 40.0));
        let (at, r) = (
            center_of(&c, TouchButton::Fire),
            radius_of(&c, TouchButton::Fire),
        );
        assert!(at.x - r >= 99.9 && at.y + r <= 1160.1, "{at:?}");
        // The other hand mirrors it, and a drag there lands under the finger too.
        let layout = c.layout().clone();
        let mut left = TouchControls::new(
            TouchSettings {
                left_handed: true,
                ..TouchSettings::default()
            },
            2400,
            1080,
        );
        left.set_layout(&layout);
        assert!(center_of(&left, TouchButton::Fire).x > 2000.0);
        left.move_part(fire, Point::new(700.0, 300.0));
        let at = center_of(&left, TouchButton::Fire);
        assert!((at.x - 700.0).abs() < 0.1 && (at.y - 300.0).abs() < 0.1);
        // And back to the usual places.
        c.set_layout(&TouchLayout::default());
        c.set_screen(2400, 1080, (0.0, 0.0, 0.0, 0.0));
        assert_eq!(
            center_of(&c, TouchButton::Fire),
            center_of(&controls(), TouchButton::Fire)
        );
    }

    #[test]
    fn the_stick_moves_with_its_half_of_the_screen() {
        let mut c = controls();
        c.move_part(TouchPart::Stick, Point::new(2000.0, 700.0));
        assert!(c.stick_home().distance(Point::new(2000.0, 700.0)) < 0.1);
        // The right half steers now and the left one looks.
        down(&mut c, 1, Point::new(1700.0, 300.0));
        drag(&mut c, 1, Point::new(1700.0, 100.0));
        assert!(matches!(c.take_outputs()[..], [TouchOutput::Move { .. }]));
        up(&mut c, 1, Point::new(1700.0, 100.0));
        c.take_outputs();
        down(&mut c, 2, Point::new(500.0, 300.0));
        drag(&mut c, 2, Point::new(500.0, 200.0));
        assert!(matches!(c.take_outputs()[..], [TouchOutput::Look { .. }]));
    }

    /// T03-151.
    #[test]
    fn a_size_is_kept_in_range_and_the_usual_one_is_not_kept() {
        let fire = TouchPart::Button(TouchButton::Fire);
        let mut layout = TouchLayout::default();
        assert_eq!(layout.factor(fire), 1.0);
        layout.put_size(fire, f32::NAN);
        layout.put_size(fire, f32::INFINITY);
        assert!(layout.is_empty(), "not a number: refused");
        layout.put_size(fire, 1.3);
        assert_eq!(layout.size_of(fire), Some(1.3));
        assert!(!layout.is_empty(), "a size alone is a layout");
        assert_eq!(layout.iter().count(), 0, "and has no place");
        layout.put_size(fire, 9.0);
        assert_eq!(layout.size_of(fire), Some(MAX_PART_SIZE));
        layout.put_size(fire, 0.0);
        assert_eq!(layout.size_of(fire), Some(MIN_PART_SIZE));
        layout.put_size(fire, 1.004);
        assert_eq!(layout.size_of(fire), None, "the usual size is not stored");
        assert!(layout.is_empty());
        // A place alone, and both.
        layout.put(TouchPart::Stick, (0.5, 0.5));
        assert!(!layout.is_empty() && layout.sizes().count() == 0);
        layout.put_size(TouchPart::Stick, 0.7);
        assert_eq!(
            layout.sizes().collect::<Vec<_>>(),
            [(TouchPart::Stick, 0.7)]
        );
        assert_eq!(layout.get(TouchPart::Stick), Some((0.5, 0.5)));
    }

    /// T03-151: a layout whose sizes are all the usual one is the one there always was, to the pixel.
    #[test]
    fn controls_of_the_usual_size_are_where_and_as_big_as_before() {
        let mut layout = TouchLayout::default();
        for part in TouchPart::all() {
            layout.put_size(part, 1.0);
        }
        assert_eq!(layout, TouchLayout::default());
        let mut c = controls();
        c.set_layout(&layout);
        let unit = 1080.0;
        let fire = SLOTS
            .iter()
            .find(|s| s.button == TouchButton::Fire)
            .unwrap();
        assert_eq!(radius_of(&c, TouchButton::Fire), fire.radius * unit);
        assert_eq!(
            center_of(&c, TouchButton::Fire),
            Point::new(2400.0 - fire.x * unit, 1080.0 - fire.y * unit)
        );
        assert_eq!(c.stick_radius(), STICK_RADIUS * unit);
        assert_eq!(
            c.stick_home(),
            Point::new(STICK_HOME.0 * unit, 1080.0 - STICK_HOME.1 * unit)
        );
    }

    /// T03-151.
    #[test]
    fn a_resized_button_keeps_its_centre_and_its_hit_area_follows() {
        let jump = TouchPart::Button(TouchButton::Jump);
        let mut c = controls();
        let (centre, radius) = c.place_of(jump).unwrap();
        c.size_part(jump, 1.5);
        let (now, bigger) = c.place_of(jump).unwrap();
        assert!((bigger - radius * 1.5).abs() < 0.01, "{bigger} {radius}");
        assert!(
            now.distance(centre) < 0.01,
            "kept its centre: {now:?} {centre:?}"
        );
        // A point a little farther than the old hit area is on it now, and not before.
        let off = Point::new(now.x - radius * 1.4, now.y);
        assert_eq!(c.part_at(off), Some(jump));
        assert!(c.on_button(off));
        let mut usual = controls();
        usual.size_part(jump, 1.0);
        assert_ne!(usual.part_at(off), Some(jump));
        // Smaller, the old rim is no longer on it.
        c.size_part(jump, 0.5);
        assert!(c.part_at(off).is_none_or(|p| p != jump));
        // A size is the size of that control alone.
        assert_eq!(
            radius_of(&c, TouchButton::Fire),
            radius_of(&controls(), TouchButton::Fire)
        );
    }

    /// T03-151.
    #[test]
    fn the_largest_control_in_a_corner_stays_whole_on_every_screen() {
        for (w, h, insets, left) in [
            (2400, 1080, (0.0, 0.0, 0.0, 0.0), false),
            (1920, 1080, (0.0, 0.0, 0.0, 0.0), false),
            (1600, 1200, (0.0, 0.0, 0.0, 0.0), false),
            (2400, 1080, (120.0, 40.0, 90.0, 30.0), false),
            (2400, 1080, (120.0, 40.0, 90.0, 30.0), true),
            (1920, 1080, (0.0, 0.0, 0.0, 0.0), true),
        ] {
            let settings = TouchSettings {
                left_handed: left,
                ..TouchSettings::default()
            };
            let mut c = TouchControls::new(settings, w, h);
            c.set_screen(w, h, insets);
            let (l, t, r, b) = c.safe_edges();
            for part in TouchPart::all() {
                // At its usual place, and driven into each corner.
                c.size_part(part, MAX_PART_SIZE);
                for corner in [
                    None,
                    Some((-1e5, -1e5)),
                    Some((1e5, 1e5)),
                    Some((-1e5, 1e5)),
                ] {
                    if let Some((x, y)) = corner {
                        c.move_part(part, Point::new(x, y));
                    }
                    let (at, radius) = c.place_of(part).unwrap();
                    assert!(
                        at.x - radius >= l - 0.1
                            && at.x + radius <= r + 0.1
                            && at.y - radius >= t - 0.1
                            && at.y + radius <= b + 0.1,
                        "{part:?} {corner:?} on {w}x{h} {insets:?} left {left}: {at:?} {radius}"
                    );
                }
                c.set_layout(&TouchLayout::default());
            }
        }
    }

    /// T03-151.
    #[test]
    fn a_bigger_stick_needs_a_longer_push_and_a_smaller_one_a_shorter() {
        let push = |c: &mut TouchControls, far: f32| {
            let at = Point::new(500.0, 800.0);
            c.event(1, TouchPhase::Started, at, 0.0);
            c.event(1, TouchPhase::Moved, Point::new(at.x + far, at.y), 0.1);
            let out = c.take_outputs();
            c.event(1, TouchPhase::Ended, at, 0.2);
            c.take_outputs();
            out.iter().rev().find_map(|o| match o {
                TouchOutput::Move { x, .. } => Some(*x),
                _ => None,
            })
        };
        let radius = controls().stick_radius();
        let full = |x: Option<f32>| x.is_some_and(|x| (x - 1.0).abs() < 1e-4);
        assert!(full(push(&mut controls(), radius)));
        let mut big = controls();
        big.size_part(TouchPart::Stick, 2.0);
        assert_eq!(big.stick_radius(), radius * 2.0);
        let half = push(&mut big, radius).unwrap();
        assert!(half > 0.0 && half < 0.6, "{half}");
        assert!(full(push(&mut big, radius * 2.0)));
        let mut small = controls();
        small.size_part(TouchPart::Stick, 0.5);
        assert!(full(push(&mut small, radius * 0.5)));
        // Drawn with it, at rest and held.
        let base = big
            .overlay()
            .into_iter()
            .find(|s| matches!(s.kind, ShapeKind::StickBase { .. }));
        assert_eq!(base.unwrap().radius, radius * 2.0);
        // Where it rests, it is whole on the screen.
        let (at, r) = big.place_of(TouchPart::Stick).unwrap();
        assert!(
            at.x - r >= -0.1 && at.y + r <= 1080.1 && at.y - r >= -0.1,
            "{at:?} {r}"
        );
    }

    #[test]
    fn every_part_has_a_name_of_its_own_and_a_place() {
        let names: BTreeSet<&str> = TouchPart::all().map(TouchPart::name).collect();
        assert_eq!(names.len(), TouchPart::all().count());
        assert_eq!(names.len(), SLOTS.len() + 1);
        let c = controls();
        assert!(TouchPart::all().all(|part| c.place_of(part).is_some()));
        let mut layout = TouchLayout::default();
        layout.put(TouchPart::Stick, (f32::NAN, 0.5));
        assert!(layout.is_empty());
        layout.put(TouchPart::Stick, (4.0, -1.0));
        assert_eq!(layout.get(TouchPart::Stick), Some((1.0, 0.0)));
    }

    #[test]
    fn the_settings_are_kept_in_range_and_change_the_layout() {
        let wild = TouchSettings {
            scale: 40.0,
            opacity: f32::NAN,
            left_handed: true,
            look_gain: -3.0,
            haptics: false,
        }
        .sanitized();
        assert!(!wild.haptics, "the tick is the player's to switch off");
        assert_eq!(wild.scale, MAX_SCALE);
        assert_eq!(wild.opacity, TouchSettings::default().opacity);
        assert_eq!(wild.look_gain, 0.05);
        let mut c = controls();
        let before = radius_of(&c, TouchButton::Fire);
        c.set_settings(TouchSettings {
            scale: 1.3,
            ..TouchSettings::default()
        });
        assert!((radius_of(&c, TouchButton::Fire) / before - 1.3).abs() < 1e-3);
    }

    fn moves_of(outputs: &[TouchOutput]) -> Vec<(f32, f32)> {
        outputs
            .iter()
            .filter_map(|o| match *o {
                TouchOutput::Move { x, y } => Some((x, y)),
                _ => None,
            })
            .collect()
    }

    /// T03-144: a thumb that lands at an edge, where the stick's base is held inward, pushes nothing until it moves; then
    /// the push is its move since it landed.
    #[test]
    fn a_landing_near_an_edge_pushes_nothing_and_the_push_is_the_move_since_the_landing() {
        for landing in [
            Point::new(5.0, 1075.0),
            Point::new(5.0, 540.0),
            Point::new(300.0, 1078.0),
            Point::new(300.0, 2.0),
        ] {
            let mut c = controls();
            down(&mut c, 1, landing);
            assert!(
                moves_of(&c.take_outputs()).is_empty(),
                "a landing at {landing:?} must not push"
            );
            let r = c.stick_radius();
            // A whole radius to the right of where it landed is full right, and nothing else.
            drag(&mut c, 1, Point::new(landing.x + r, landing.y));
            let [(x, y)] = moves_of(&c.take_outputs())[..] else {
                panic!("one push")
            };
            assert!((x - 1.0).abs() < 1e-4 && y.abs() < 1e-4, "{x} {y}");
            // The thumb is drawn in the base all the while.
            let stick = c.stick.unwrap();
            let thumb = c
                .overlay()
                .into_iter()
                .find(|s| matches!(s.kind, ShapeKind::StickThumb { .. }))
                .unwrap();
            assert!(thumb.center.distance(stick.base) <= r + 0.01);
        }
    }

    /// T03-144: away from the edges the stick is what it was: the base is where the finger landed.
    #[test]
    fn a_landing_away_from_the_edges_is_centred_on_the_finger() {
        let mut c = controls();
        let at = Point::new(500.0, 700.0);
        down(&mut c, 1, at);
        let stick = c.stick.unwrap();
        assert_eq!((stick.base, stick.origin), (at, at));
    }

    /// T03-144: a finger that lands on an id whose lift was lost lets the old one go first, so the stick the old one held
    /// is free for it.
    #[test]
    fn a_landing_on_an_id_whose_lift_was_lost_steers_at_once() {
        let mut c = controls();
        down(&mut c, 1, Point::new(500.0, 700.0));
        c.take_outputs();
        drag(&mut c, 1, Point::new(500.0, 600.0));
        c.take_outputs();
        down(&mut c, 1, Point::new(600.0, 800.0));
        let out = c.take_outputs();
        assert!(
            out.contains(&TouchOutput::Move { x: 0.0, y: 0.0 }),
            "the old push is let go: {out:?}"
        );
        let stick = c.stick.expect("the new landing is the stick");
        assert_eq!(stick.origin, Point::new(600.0, 800.0));
        drag(&mut c, 1, Point::new(600.0, 600.0));
        assert!(matches!(
            moves_of(&c.take_outputs())[..],
            [(_, y)] if y > 0.5
        ));
    }

    fn team_controls() -> TouchControls {
        let mut c = controls();
        c.set_team(true);
        c
    }

    /// T03-144: the team buttons sit in the stick's half; a landing there that goes on to drag is the stick's, and presses
    /// nothing.
    #[test]
    fn a_thumb_that_lands_on_chat_and_drags_is_the_stick_not_the_chat() {
        for button in [TouchButton::Chat, TouchButton::Mark] {
            let mut c = team_controls();
            let at = center_of(&c, button);
            down(&mut c, 1, at);
            assert!(
                c.take_outputs().is_empty(),
                "the landing alone presses nothing"
            );
            assert!(
                c.overlay().iter().any(|s| matches!(
                    s.kind,
                    ShapeKind::Button { button: b, held: true } if b == button
                )),
                "but it looks pressed while the finger is on it"
            );
            let r = c.stick_radius();
            drag(&mut c, 1, Point::new(at.x, at.y - 3.0 * r));
            let out = c.take_outputs();
            assert!(
                out.iter().all(|o| matches!(o, TouchOutput::Move { .. })),
                "{out:?}"
            );
            assert!(
                matches!(moves_of(&out)[..], [(_, y)] if y > 0.99),
                "forward at once, from where it landed: {out:?}"
            );
            assert!(c.stick.is_some());
            up(&mut c, 1, at);
            let out = c.take_outputs();
            assert_eq!(out, vec![TouchOutput::Move { x: 0.0, y: 0.0 }]);
        }
    }

    /// T03-144: a tap (down and up on the button) is the press, in one go.
    #[test]
    fn a_tap_on_chat_or_mark_presses_it_when_it_lifts() {
        for button in [TouchButton::Chat, TouchButton::Mark] {
            let mut c = team_controls();
            let at = center_of(&c, button);
            down(&mut c, 1, at);
            up(&mut c, 1, Point::new(at.x + 3.0, at.y));
            assert_eq!(
                c.take_outputs(),
                vec![pressed(button, true), pressed(button, false)]
            );
            assert!(!c.is_busy());
        }
    }

    /// T03-144: a finger the system takes away presses nothing, and one that drags while the stick is busy does nothing.
    #[test]
    fn a_cancelled_team_button_presses_nothing_and_a_drag_with_the_stick_busy_does_nothing() {
        let mut c = team_controls();
        let at = center_of(&c, TouchButton::Chat);
        down(&mut c, 1, at);
        c.event(1, TouchPhase::Cancelled, at, 0.1);
        assert!(c.take_outputs().is_empty() && !c.is_busy());
        down(&mut c, 2, Point::new(800.0, 500.0));
        c.take_outputs();
        down(&mut c, 1, at);
        drag(&mut c, 1, Point::new(at.x, at.y - 200.0));
        assert!(c.take_outputs().is_empty(), "one stick only");
        assert!(c.stick.is_some_and(|s| s.id == 2));
        up(&mut c, 1, Point::new(at.x, at.y - 200.0));
        assert!(c.take_outputs().is_empty(), "and no press at the lift");
    }

    /// T03-144: a team button the player has put in the look pad's half: a drag from it turns the view.
    #[test]
    fn a_drag_from_a_team_button_in_the_look_half_looks() {
        let mut c = team_controls();
        c.move_part(
            TouchPart::Button(TouchButton::Chat),
            Point::new(1800.0, 300.0),
        );
        let at = center_of(&c, TouchButton::Chat);
        assert!(!c.in_stick_half(at));
        down(&mut c, 1, at);
        drag(&mut c, 1, Point::new(at.x - 60.0, at.y));
        let out = c.take_outputs();
        assert!(
            matches!(out[..], [TouchOutput::Look { dx, .. }] if dx < 0.0),
            "{out:?}"
        );
    }

    #[test]
    fn the_overlay_shows_a_ghost_stick_at_rest_and_the_held_button_brighter() {
        let mut c = controls();
        let alpha_of = |shapes: &[Shape], b: TouchButton| {
            shapes
                .iter()
                .find(|s| matches!(s.kind, ShapeKind::Button { button, .. } if button == b))
                .unwrap()
                .alpha
        };
        let idle = c.overlay();
        assert!(
            idle.iter()
                .any(|s| s.kind == ShapeKind::StickBase { held: false }),
            "the stick's home is shown"
        );
        let before = alpha_of(&idle, TouchButton::Jump);
        let at = center_of(&c, TouchButton::Jump);
        down(&mut c, 1, at);
        let held = c.overlay();
        assert!(alpha_of(&held, TouchButton::Jump) > before);
        assert!(held.iter().all(|s| (0.0..=1.0).contains(&s.alpha)));
    }
}

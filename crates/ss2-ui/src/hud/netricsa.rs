//! Netricsa's page (T10-008, T10-052): the screen the player opens with the "display Netricsa" key, a panel over the
//! stopped world with the Netricsa sign, the level's statistics or its description on the left and the mission
//! objectives on the right.
//!
//! **From the original** (`docs/re/secrets-objectives-beacons.md` section 3.3, `hud-classes.md` section 9,
//! `hud-classes-special.md` section 2, `hud-classes-params.md` section 7 and the values of `HudParams.rsc`): the
//! panel's place (48, 59.2) and size (548 x 364) on the 640 x 480 canvas; the inner area (4.5 from the left, 8 from
//! the right, from 0.185 to 0.86 of the height); the left box (to the middle of the panel, from 0.35 to 0.83 of the
//! height) that shows **seven statistic rows** (score, difficulty, kills, lives when the game has them, secrets
//! found of all, playing time, estimated time; each a label and a value, 20 apart, the first 35 under the box's top)
//! or **the level's description** (16 inside the box), switched by the Use key; the objective box on the right with
//! the title `MISSION OBJECTIVES` and every started objective, newest first (an accomplished or failed one at half
//! strength); the sign (the ring, the letter N that spins in it, `Etricsa` and `v2.0 LITE`); the scroll arrows that
//! show only where the text goes on; the drop shadow under the header; and the button bar with its keys. The
//! pictures are the game's own (`Textures/Interface/Netricsa` and `Textures/Menu`).
//!
//! **Chosen** (the drawing functions of the original were not read as wholes and their texture boxes were lost with
//! the compiler's constants): where the right box starts, the places of the statistic columns, of the level name and
//! of the button bar's pictures, the width of the bar, the tints of the pictures, scrolling by whole lines, no
//! additive blending of the glow, and no level picture beside the level name.

use std::borrow::Cow;

use crate::draw::Color;
use crate::geometry::{Rect, Vec2};
use crate::l10n::StringTable;

use super::{BitmapFont, HAlign, HudCmd, HudFrame, HudImage, HudMetrics, HudResources, PadPicture};

/// The panel (`CNetricsaHudElementParams`: position and `nhep_vSize`), in canvas units.
const PANEL: (f32, f32, f32, f32) = (48.0, 59.2, 548.0, 364.0);
/// The picture of the panel's side is a quarter as wide as high.
const SIDE_RATIO: f32 = 0.25;
/// The inner area: from the left edge, from the right edge, from the top and to the bottom (shares of the height).
const INNER_LEFT: f32 = 4.5;
const INNER_RIGHT: f32 = 8.0;
const INNER_TOP: f32 = 0.185;
const INNER_BOTTOM: f32 = 0.86;
/// The left box: to the middle of the width, from and to these shares of the height.
const LEFT_TOP: f32 = 0.35;
const LEFT_BOTTOM: f32 = 0.83;
/// The objective box starts here, from the panel's left edge (**chosen**: the title sits at 327 and its text margin
/// is 20).
const OBJ_LEFT: f32 = 307.0;
/// The objective box's text margins: top, bottom, left, right (`nhep_mObjMargins`).
const OBJ_MARGINS: (f32, f32, f32, f32) = (53.0, 16.0, 20.0, 15.0);
/// The description's margin on every side (`nhep_mLevelDescMargins`).
const DESC_MARGIN: f32 = 16.0;
/// The title's place from the panel's corner (`nhep_vObjTitleRelPos`).
const TITLE_REL: (f32, f32) = (327.0, 80.1);
/// The statistic rows: spacing, the first row under the box's top (`nhep_fStatLineSpacing`, `nhep_fStatTopMargin`),
/// and the gap between a label and its value.
const STAT_SPACING: f32 = 20.0;
const STAT_TOP: f32 = 35.0;
const STAT_GAP: f32 = 8.0;
/// The logo's place and size from the panel's corner (`nhep_vLogoRelPos`, `nhep_vLogoSize`).
const LOGO_REL: (f32, f32, f32, f32) = (340.0, 12.0, 150.0, 50.0);
/// The ring: its corner from the panel's, its stretch and its speed in degrees a second (`nhep_vRingRelPos`,
/// `nhep_fRingStretch`, `nhep_fRingRotSpeed`), and the stretch of the letter N (`nhep_fNStretch`).
const RING_REL: (f32, f32) = (10.82, 18.0);
const RING_STRETCH: f32 = 0.25;
const RING_DEGREES_PER_SECOND: f32 = 180.0;
const N_STRETCH: f32 = 0.2;
/// `Etricsa` and the `v2.0 LITE` text from the panel's corner (`nhep_vEtricsaRelPos`, `nhep_fEtricsaStretch`,
/// `nhep_vVerRelPos`), the sign's text size.
const ETRICSA_REL: (f32, f32) = (45.2, 46.2);
const ETRICSA_STRETCH: f32 = 0.157;
const VERSION_REL: (f32, f32) = (125.0, 50.5);
const VERSION_SIZE: f32 = 12.0;
/// The level's name: where `LEVEL` stands from the panel's corner (`nhep_vLevelRelPos`) and how far its name is
/// from it.
const LEVEL_REL: (f32, f32) = (20.2, 85.0);
const LEVEL_GAP: f32 = 8.0;
/// The grid and the bars behind the boxes (`nhep_vNetRelPos`, `nhep_vBarsRelPos`, `nhep_fBarsStretch`), and the
/// sniper picture's place and stretch (`nhep_vSniperRelPos`, `nhep_fSniperStretch`).
const NET_REL: (f32, f32) = (12.0, 135.0);
const BARS_REL: (f32, f32) = (294.43, 78.74);
const BARS_STRETCH: f32 = 1.642;
const SNIPER_REL: (f32, f32) = (311.25, 70.2);
const SNIPER_STRETCH: f32 = 0.3;
/// The drop shadow under the header: its height (`nhep_fShadowH`).
const SHADOW_HEIGHT: f32 = 10.0;
/// The button bar: its corner from the panel's, its picture stretch (`nhep_vButtonsBarRelPos`,
/// `nhep_fButtonStretch`), the places of the two labels (`nhep_vTextRelPosForExit`, `...ForUse`) and its width.
const BAR_REL: (f32, f32) = (23.0, 322.0);
const BAR_STRETCH: f32 = 0.185;
const BAR_WIDTH: f32 = 502.0;
const EXIT_TEXT_REL: (f32, f32) = (48.0, 326.0);
const USE_TEXT_REL: (f32, f32) = (118.0, 326.0);
/// The scroll arrow's size and its distance from the text (`nhep_fScrollButtonSize`, `nhep_fScrollButtonOffsetY`).
const ARROW_SIZE: f32 = 15.0;
const ARROW_OFFSET: f32 = 5.0;
/// How long an arrow stays bright after the text moved.
const ARROW_FLASH: f32 = 0.25;
/// The size of the text box's corner picture (it is 32 by 32 texels).
const CORNER: f32 = 32.0;
/// The scales of the fonts (`SeriousVerdana_HD`), in canvas units per texel.
const LIST_SCALE: f32 = 0.2;
const HINT_SCALE: f32 = 0.15;
/// The most the player's text size makes the page's letters bigger.
const MAX_GROW: f32 = 1.5;
/// The room bigger letters leave to the frame of their box, and the share of a row of the statistics they may take (a line
/// of the font has some air over and under its letters).
const FIT_MARGIN: f32 = 6.0;
const STAT_FILL: f32 = 1.1;
/// The width of the hint line under the panel, which keeps clear of the health and the ammo in the corners.
const HINT_WIDTH: f32 = 390.0;
/// The size of a line in the fallback font, canvas units, and how many characters of it fit a line.
const FALLBACK_PX: f32 = 14.0;
const FALLBACK_COLUMNS: usize = 36;
/// The dark layer over the world behind the panel.
const DIM: Color = Color([0.0, 0.0, 0.0, 0.6]);
/// Colours of the data: the text (`nhep_colFont`), the box lines (`nhep_colDescLine`), the shadow
/// (`nhep_colShadow`), the bars (`nhep_colBars`) and the button bar (`nhep_colButtonBar`).
const WHITE: Color = Color([1.0, 1.0, 1.0, 1.0]);
const PALE_BLUE: Color = rgba(0xCA, 0xCD, 0xFF, 0xFF);
const LINE: Color = rgba(0x04, 0x7B, 0xAF, 0xFF);
const SHADOW: Color = rgba(0xFF, 0xFF, 0xFF, 0x80);
const BARS: Color = rgba(0xBF, 0xBF, 0xBF, 0x80);
const BUTTON_BAR: Color = rgba(0x00, 0x84, 0x92, 0xFF);
/// The thumb of the objective list's scroll bar (not in the original: the arrows are its only sign).
const TRACK: Color = Color([0.45, 0.8, 1.0, 0.2]);
const THUMB: Color = Color([0.45, 0.8, 1.0, 0.7]);

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color([
        r as f32 / 255.0,
        g as f32 / 255.0,
        b as f32 / 255.0,
        a as f32 / 255.0,
    ])
}

/// One objective as the page lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectiveLine {
    /// The objective's added text.
    pub text: String,
    /// Whether it is done (accomplished or failed): drawn at half strength.
    pub dimmed: bool,
}

/// What the page tells of the level (T10-052): its name and description, and the numbers of the statistics.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetricsaLevel {
    /// The level's name (`LEVEL` and then this, in the header).
    pub name: String,
    /// The level's description text (`<level>.dsc`).
    pub description: String,
    /// The score.
    pub score: i64,
    /// The difficulty's name.
    pub difficulty: String,
    /// Enemies killed.
    pub kills: u32,
    /// Lives left; `None` when the game has none (the row is left out).
    pub lives: Option<u32>,
    /// Secrets found.
    pub secrets: u32,
    /// Secrets the level has.
    pub secrets_total: u32,
    /// Seconds played.
    pub playing_seconds: u32,
    /// The level's estimated time in seconds, 0 without one.
    pub par_seconds: u32,
}

/// Which of the two text areas moved lately.
#[derive(Clone, Copy)]
enum Area {
    Objectives,
    Description,
}

/// The pad's buttons the page's bar shows while a pad is in use: the one that closes the page and the one that
/// switches the left box. `None`: the button bound to it has no picture, and none is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PadPrompts {
    /// Closes the page.
    pub exit: Option<PadPicture>,
    /// Switches the left box.
    pub toggle: Option<PadPicture>,
}

/// What the page shows and where it is scrolled to.
#[derive(Clone, Debug, PartialEq)]
pub struct NetricsaPage {
    /// The install's translations of the page's own labels (`ETRSHUD.Netricsa.*`).
    strings: StringTable,
    objectives: Vec<ObjectiveLine>,
    level: NetricsaLevel,
    /// Whether the left box shows the description (`nhe_bShowLevelDesc`) and not the statistics.
    description: bool,
    /// The first line shown, counted over every wrapped line of the list.
    first: usize,
    /// How far [`Self::first`] may go, as the last drawing found.
    max_first: usize,
    /// The same for the description.
    desc_first: usize,
    desc_max: usize,
    /// Seconds the page has been open (the ring's turn, the arrows' flash).
    clock: f32,
    /// The clock at the last scroll of each area.
    moved: [f32; 2],
    /// Set while a pad is in use.
    pad: Option<PadPrompts>,
    /// Set while the page is worked by fingers (T10-204), and where a tap closes it, in window pixels as last drawn.
    finger: bool,
    exit_at: Option<Rect>,
    /// The clock at the last [`Self::refresh_due`].
    refreshed: f32,
    /// What the frame's drawing would otherwise work out again (T10-196): the statistic rows, the wrapped objectives and the
    /// wrapped description. Each is dropped when its content changes and rebuilt when the font or the width does.
    stat_rows: Option<Vec<(String, String)>>,
    list_rows: Option<(Fit, Vec<Row>)>,
    desc_rows: Option<(Fit, Vec<String>)>,
    /// How many times each was built, for the tests.
    #[cfg(test)]
    built: [u32; 3],
}

/// What a wrapped text depends on besides its words: the font (by where it is) and the room in texels.
type Fit = (usize, i32, u32);

fn fit_of(font: Option<&BitmapFont>, room: f32) -> Fit {
    (
        font.map_or(0, |f| std::ptr::from_ref(f) as usize),
        font.map_or(0, BitmapFont::line_height),
        room.to_bits(),
    )
}

/// One wrapped line of the list; `None` text is the space between two objectives.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    text: Option<String>,
    dimmed: bool,
}

/// The seconds as `HH:MM:SS`.
fn clock_text(seconds: u32) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// The statistic rows of `level`, label and value, in the order of the original's page.
fn statistic_rows(level: &NetricsaLevel, strings: &StringTable) -> Vec<(String, String)> {
    let label = |tagged: &str| strings.translate(tagged).into_owned();
    let mut rows = vec![
        (
            label("ETRSHUD.Netricsa.Score=SCORE:"),
            level.score.to_string(),
        ),
        (
            label("ETRSHUD.Netricsa.Difficulty=DIFFICULTY:"),
            level.difficulty.clone(),
        ),
        (
            label("ETRSHUD.Netricsa.Kills=KILLS:"),
            level.kills.to_string(),
        ),
    ];
    if let Some(lives) = level.lives {
        rows.push((label("ETRSHUD.Netricsa.Lives=LIVES:"), lives.to_string()));
    }
    rows.push((
        label("ETRSHUD.Netricsa.Secrets=SECRETS:"),
        format!("{}/{}", level.secrets, level.secrets_total),
    ));
    rows.push((
        label("ETRSHUD.Netricsa.Playtime=PLAYTIME:"),
        clock_text(level.playing_seconds),
    ));
    rows.push((
        label("ETRSHUD.Netricsa.EstTime=EST. TIME:"),
        clock_text(level.par_seconds),
    ));
    rows
}

impl NetricsaPage {
    /// The page of `objectives`, newest first, scrolled to the top, with the statistics on the left.
    #[must_use]
    pub fn new(objectives: Vec<ObjectiveLine>) -> Self {
        Self {
            strings: StringTable::new(),
            objectives,
            level: NetricsaLevel::default(),
            description: false,
            first: 0,
            max_first: 0,
            desc_first: 0,
            desc_max: 0,
            clock: 0.0,
            moved: [f32::MIN; 2],
            pad: None,
            finger: false,
            exit_at: None,
            refreshed: 0.0,
            stat_rows: None,
            list_rows: None,
            desc_rows: None,
            #[cfg(test)]
            built: [0; 3],
        }
    }

    /// The same page with what it tells of the level.
    #[must_use]
    pub fn with_level(mut self, level: NetricsaLevel) -> Self {
        self.level = level;
        self.stat_rows = None;
        self.desc_rows = None;
        self
    }

    /// The same page with its labels from these tables.
    #[must_use]
    pub fn with_strings(mut self, strings: StringTable) -> Self {
        self.strings = strings;
        self.stat_rows = None;
        self
    }

    /// Put what the page tells now where it was (a co-op level goes on while the page is open, T10-196): the objectives and
    /// the level's numbers are these, and the scroll positions, the left box that was chosen and the clock stay. Only what
    /// changed is wrapped again.
    pub fn refresh(&mut self, objectives: Vec<ObjectiveLine>, level: NetricsaLevel) {
        if self.objectives != objectives {
            self.objectives = objectives;
            self.list_rows = None;
        }
        if self.level != level {
            if self.level.description != level.description {
                self.desc_rows = None;
            }
            self.level = level;
            self.stat_rows = None;
        }
    }

    /// Whether `every` seconds of the page's clock have passed since the last time this said so (or since it opened).
    pub fn refresh_due(&mut self, every: f32) -> bool {
        let due = self.clock - self.refreshed >= every;
        if due {
            self.refreshed = self.clock;
        }
        due
    }

    /// Show the pad's buttons (`Some`, while a pad is in use) or the keyboard's on the button bar.
    pub fn set_pad(&mut self, pad: Option<PadPrompts>) {
        self.pad = pad;
    }

    /// Name taps and drags on the button bar instead of keys, while no pad is in use (T10-204).
    pub fn set_finger(&mut self, finger: bool) {
        self.finger = finger;
    }

    /// Whether a tap at `at` (window pixels) is one on the word that closes the page. Never when the page is not worked by fingers.
    #[must_use]
    pub fn exit_tapped(&self, at: Vec2) -> bool {
        self.finger && self.exit_at.is_some_and(|word| word.contains(at))
    }

    /// A label of the page in the language in force.
    fn say(&self, tagged: &str) -> String {
        self.strings.translate(tagged).into_owned()
    }

    /// The objectives listed.
    #[must_use]
    pub fn objectives(&self) -> &[ObjectiveLine] {
        &self.objectives
    }

    /// What the page tells of the level now.
    #[must_use]
    pub fn level(&self) -> &NetricsaLevel {
        &self.level
    }

    /// The first line shown.
    #[must_use]
    pub fn first_line(&self) -> usize {
        self.first
    }

    /// The first line of the description shown.
    #[must_use]
    pub fn description_line(&self) -> usize {
        self.desc_first
    }

    /// Whether the left box shows the level's description and not its statistics.
    #[must_use]
    pub fn shows_description(&self) -> bool {
        self.description
    }

    /// Let `dt` seconds pass: the ring turns and the arrows flash by this clock.
    pub fn tick(&mut self, dt: f32) {
        self.clock += dt.max(0.0);
    }

    /// Switch the left box between the statistics and the description (`HC_NETRICSA_USE`).
    pub fn toggle_left(&mut self) {
        self.description = !self.description;
    }

    /// Scroll the objectives by `lines` (negative: up), as far as the list goes.
    pub fn scroll(&mut self, lines: i32) {
        let to = (self.first as i64 + i64::from(lines)).clamp(0, self.max_first as i64);
        if to as usize != self.first {
            self.moved[Area::Objectives as usize] = self.clock;
        }
        self.first = to as usize;
    }

    /// Scroll the description by `lines` (negative: up), as far as the text goes.
    pub fn scroll_description(&mut self, lines: i32) {
        let to = (self.desc_first as i64 + i64::from(lines)).clamp(0, self.desc_max as i64);
        if to as usize != self.desc_first {
            self.moved[Area::Description as usize] = self.clock;
        }
        self.desc_first = to as usize;
    }

    fn rows(&mut self, font: Option<&BitmapFont>, room: f32) -> Vec<Row> {
        let fit = fit_of(font, room);
        match self.list_rows.take() {
            Some((was, rows)) if was == fit => rows,
            _ => {
                #[cfg(test)]
                {
                    self.built[1] += 1;
                }
                self.wrapped_objectives(font, room)
            }
        }
    }

    /// Put the rows [`Self::rows`] gave back, to be kept for the next frame.
    fn keep_rows(&mut self, font: Option<&BitmapFont>, room: f32, rows: Vec<Row>) {
        self.list_rows = Some((fit_of(font, room), rows));
    }

    fn wrapped_objectives(&self, font: Option<&BitmapFont>, room: f32) -> Vec<Row> {
        // `room` is in texels of the list's font.
        let mut rows = Vec::new();
        for (i, objective) in self.objectives.iter().enumerate() {
            if i > 0 {
                rows.push(Row {
                    text: None,
                    dimmed: false,
                });
            }
            wrap(font, room, &objective.text, |line| {
                rows.push(Row {
                    text: Some(line.to_owned()),
                    dimmed: objective.dimmed,
                });
            });
        }
        rows
    }

    /// Draw the page over the whole window.
    pub fn draw(&mut self, m: &HudMetrics, res: &HudResources<'_>, out: &mut HudFrame) {
        let at = |x: f32, y: f32, w: f32, h: f32| rect_of(m, x, y, w, h);
        let window = Rect {
            x: 0.0,
            y: 0.0,
            w: m.window.0,
            h: m.window.1,
        };
        out.quad(window, DIM);

        let (px, py, pw, ph) = PANEL;
        let size_of = |image| (res.image_size)(image).map(|(w, h)| (w as f32, h as f32));
        let have = |image| size_of(image).is_some();
        let font = res.messages;

        // The panel: the rounded side, the tile, the side mirrored.
        let side = ph * SIDE_RATIO;
        if have(HudImage::NetricsaPanelCorner) && have(HudImage::NetricsaPanelTile) {
            out.image(HudImage::NetricsaPanelCorner, at(px, py, side, ph), WHITE);
            out.image(
                HudImage::NetricsaPanelTile,
                at(px + side, py, pw - 2.0 * side, ph),
                WHITE,
            );
            out.image_uv(
                HudImage::NetricsaPanelCorner,
                at(px + pw - side, py, side, ph),
                [1.0, 0.0, 0.0, 1.0],
                WHITE,
            );
        } else {
            out.quad(at(px, py, pw, ph), Color([0.05, 0.13, 0.22, 0.95]));
        }

        let inner_left = px + INNER_LEFT;
        let inner_right = px + pw - INNER_RIGHT;
        let inner_top = py + ph * INNER_TOP;
        let inner_bottom = py + ph * INNER_BOTTOM;
        let left_box = (
            inner_left,
            py + ph * LEFT_TOP,
            px + pw * 0.5 - inner_left,
            ph * (LEFT_BOTTOM - LEFT_TOP),
        );
        let right_box = (
            px + OBJ_LEFT,
            inner_top,
            inner_right - (px + OBJ_LEFT),
            inner_bottom - inner_top,
        );

        // Behind the boxes: the grid on the left, the lines and the sniper's picture on the right.
        if let Some((w, h)) = size_of(HudImage::NetricsaNet) {
            let w = w.min(left_box.2 - 8.0);
            out.image(
                HudImage::NetricsaNet,
                at(px + NET_REL.0, py + NET_REL.1, w, h),
                Color([1.0, 1.0, 1.0, 0.6]),
            );
        }
        if let Some((w, h)) = size_of(HudImage::NetricsaBars) {
            out.image(
                HudImage::NetricsaBars,
                at(
                    px + BARS_REL.0,
                    py + BARS_REL.1,
                    w * BARS_STRETCH,
                    h * BARS_STRETCH,
                ),
                BARS,
            );
        }
        if let Some((w, h)) = size_of(HudImage::WayPoint) {
            out.image(
                HudImage::WayPoint,
                at(
                    px + SNIPER_REL.0,
                    py + SNIPER_REL.1,
                    w * SNIPER_STRETCH,
                    h * SNIPER_STRETCH,
                ),
                Color([1.0, 1.0, 1.0, 0.5]),
            );
        }

        self.sign(m, res, out, (px, py));
        if have(HudImage::NetricsaShadow) {
            out.image(
                HudImage::NetricsaShadow,
                at(
                    inner_left,
                    inner_top,
                    inner_right - inner_left,
                    SHADOW_HEIGHT,
                ),
                SHADOW,
            );
        }
        if have(HudImage::NetricsaLogo) {
            let (x, y, w, h) = LOGO_REL;
            out.image(HudImage::NetricsaLogo, at(px + x, py + y, w, h), WHITE);
        }

        // The level's name.
        let g = grow(m, font);
        let pitch = line_pitch(font) * g;
        let level_label = self.say("ETRSHUD.Netricsa.Level=LEVEL");
        // The two stand left of the right box, whose title begins on their height.
        let wide = text_width(font, &level_label, LIST_SCALE)
            + line_units(m, font, &self.level.name, LIST_SCALE);
        let g = fitted(g, wide, OBJ_LEFT - LEVEL_REL.0 - LEVEL_GAP - FIT_MARGIN);
        let label_width = text_width(font, &level_label, LIST_SCALE * g);
        text(
            m,
            out,
            font,
            &level_label,
            m.point(px + LEVEL_REL.0, py + LEVEL_REL.1),
            LIST_SCALE * g,
            HAlign::Left,
            PALE_BLUE,
        );
        text(
            m,
            out,
            font,
            &self.level.name,
            m.point(px + LEVEL_REL.0 + label_width + LEVEL_GAP, py + LEVEL_REL.1),
            LIST_SCALE * g,
            HAlign::Left,
            WHITE,
        );

        box_frame(out, res, &at, left_box);
        box_frame(out, res, &at, right_box);

        self.left(m, res, out, left_box, pitch);
        self.right(m, res, out, right_box, pitch);
        self.exit_at = Some(self.button_bar(m, res, out, (px, py)));
    }

    /// The sign: the still ring, the two that turn, the letter N that spins, `Etricsa` and `v2.0 LITE`.
    fn sign(
        &self,
        m: &HudMetrics,
        res: &HudResources<'_>,
        out: &mut HudFrame,
        (px, py): (f32, f32),
    ) {
        let size_of = |image| (res.image_size)(image).map(|(w, h)| (w as f32, h as f32));
        let angle = self.clock * RING_DEGREES_PER_SECOND.to_radians();
        if let Some((w, h)) = size_of(HudImage::NetricsaRing) {
            let (w, h) = (w * RING_STRETCH, h * RING_STRETCH);
            let (cx, cy) = (px + RING_REL.0 + w / 2.0, py + RING_REL.1 + h / 2.0);
            let ring = rect_of(m, cx - w / 2.0, cy - h / 2.0, w, h);
            out.image(HudImage::NetricsaRing, ring, WHITE);
            out.image_rotated(HudImage::NetricsaLeftRing, ring, angle, WHITE);
            out.image_rotated(HudImage::NetricsaRightGlow, ring, -angle, WHITE);
            if let Some((nw, nh)) = size_of(HudImage::NetricsaN) {
                // The letter turns about its upright axis: its width follows the cosine, a negative one shows it
                // from behind.
                let nw = nw * N_STRETCH * angle.cos();
                let nh = nh * N_STRETCH;
                let uv = if nw < 0.0 {
                    [1.0, 0.0, 0.0, 1.0]
                } else {
                    [0.0, 0.0, 1.0, 1.0]
                };
                out.image_uv(
                    HudImage::NetricsaN,
                    rect_of(m, cx - nw.abs() / 2.0, cy - nh / 2.0, nw.abs(), nh),
                    uv,
                    WHITE,
                );
            }
        }
        if let Some((w, h)) = size_of(HudImage::NetricsaEtricsa) {
            out.image(
                HudImage::NetricsaEtricsa,
                rect_of(
                    m,
                    px + ETRICSA_REL.0,
                    py + ETRICSA_REL.1,
                    w * ETRICSA_STRETCH,
                    h * ETRICSA_STRETCH,
                ),
                WHITE,
            );
        }
        text(
            m,
            out,
            res.messages,
            &self.say("ETRSHUD.Netricsa.Lite=v2.0 LITE"),
            m.point(px + VERSION_REL.0, py + VERSION_REL.1),
            LIST_SCALE * VERSION_SIZE / 14.0,
            HAlign::Left,
            PALE_BLUE,
        );
    }

    /// The left box: the statistics, or the description.
    fn left(
        &mut self,
        m: &HudMetrics,
        res: &HudResources<'_>,
        out: &mut HudFrame,
        (bx, by, bw, bh): (f32, f32, f32, f32),
        pitch: f32,
    ) {
        let font = res.messages;
        let g = grow(m, font);
        if !self.description {
            // The rows do not scroll, so bigger letters end where the box does (T10-185).
            let middle = bx + bw * 0.5;
            let rows = match self.stat_rows.take() {
                Some(rows) => rows,
                None => {
                    #[cfg(test)]
                    {
                        self.built[0] += 1;
                    }
                    statistic_rows(&self.level, &self.strings)
                }
            };
            let count = rows.len().max(1) as f32;
            let spacing = (STAT_SPACING * g.max(1.0)).min((bh - 2.0 * FIT_MARGIN) / count);
            let line = line_pitch(font);
            let mut g = fitted(g, line, spacing * STAT_FILL);
            for (label, value) in &rows {
                for (words, room) in [(label, bw * 0.5), (value, bw * 0.5 - STAT_GAP)] {
                    g = fitted(g, line_units(m, font, words, LIST_SCALE), room - FIT_MARGIN);
                }
            }
            let lowest = bh - FIT_MARGIN - spacing * (count - 0.5);
            let mut y = by + STAT_TOP.min(lowest);
            for (label, value) in &rows {
                let at = |x: f32| m.point(x, y - line * g / 2.0);
                text(
                    m,
                    out,
                    font,
                    label,
                    at(middle),
                    LIST_SCALE * g,
                    HAlign::Right,
                    PALE_BLUE,
                );
                text(
                    m,
                    out,
                    font,
                    value,
                    at(middle + STAT_GAP),
                    LIST_SCALE * g,
                    HAlign::Left,
                    WHITE,
                );
                y += spacing;
            }
            self.stat_rows = Some(rows);
            return;
        }
        let (x, y) = (bx + DESC_MARGIN, by + DESC_MARGIN);
        let (w, h) = (bw - 2.0 * DESC_MARGIN, bh - 2.0 * DESC_MARGIN);
        let room = rect_of(m, 0.0, 0.0, w, 0.0).w / m.len(LIST_SCALE * g);
        let fit = fit_of(font, room);
        let rows = match self.desc_rows.take() {
            Some((was, rows)) if was == fit => rows,
            _ => {
                #[cfg(test)]
                {
                    self.built[2] += 1;
                }
                let mut rows = Vec::new();
                wrap(font, room, &self.level.description, |line| {
                    rows.push(line.trim_end().to_owned());
                });
                rows
            }
        };
        let lines = ((h / pitch) as usize).max(1);
        self.desc_max = rows.len().saturating_sub(lines);
        self.desc_first = self.desc_first.min(self.desc_max);
        for (n, line) in rows.iter().skip(self.desc_first).take(lines).enumerate() {
            text(
                m,
                out,
                font,
                line,
                m.point(x, y + n as f32 * pitch),
                LIST_SCALE * g,
                HAlign::Left,
                PALE_BLUE,
            );
        }
        self.arrows(
            m,
            res,
            out,
            (x + w / 2.0, y, y + h),
            (self.desc_first > 0, self.desc_first < self.desc_max),
            Area::Description,
        );
        self.desc_rows = Some((fit, rows));
    }

    /// The right box: the title and the objectives.
    fn right(
        &mut self,
        m: &HudMetrics,
        res: &HudResources<'_>,
        out: &mut HudFrame,
        (bx, by, bw, bh): (f32, f32, f32, f32),
        pitch: f32,
    ) {
        let font = res.messages;
        let g = grow(m, font);
        let (px, py, _, _) = PANEL;
        let title = self.say("ETRSHUD.Netricsa.MissionObjectives=MISSION OBJECTIVES");
        let title_room = bx + bw - FIT_MARGIN - px - TITLE_REL.0;
        let title_grow = fitted(g, line_units(m, font, &title, LIST_SCALE), title_room);
        text(
            m,
            out,
            font,
            &title,
            m.point(px + TITLE_REL.0, py + TITLE_REL.1),
            LIST_SCALE * title_grow,
            HAlign::Left,
            PALE_BLUE,
        );
        let (top, bottom, left, right) = OBJ_MARGINS;
        let (x, y) = (bx + left, by + top);
        let (w, h) = (bw - left - right, bh - top - bottom);
        let lines = ((h / pitch) as usize).max(1);
        let room = rect_of(m, 0.0, 0.0, w, 0.0).w / m.len(LIST_SCALE * g);
        let rows = self.rows(font, room);
        self.max_first = rows.len().saturating_sub(lines);
        self.first = self.first.min(self.max_first);
        for (n, row) in rows.iter().skip(self.first).take(lines).enumerate() {
            let Some(line) = &row.text else { continue };
            let alpha = if row.dimmed { 0.5 } else { 1.0 };
            text(
                m,
                out,
                font,
                line,
                m.point(x, y + n as f32 * pitch),
                LIST_SCALE * g,
                HAlign::Left,
                Color([1.0, 1.0, 1.0, alpha]),
            );
        }
        self.arrows(
            m,
            res,
            out,
            (x + w / 2.0, y, y + h),
            (self.first > 0, self.first < self.max_first),
            Area::Objectives,
        );
        // A thin bar at the box's edge for where the list is, kept from T10-008.
        if self.max_first > 0 {
            let (tx, ty) = (bx + bw - 10.0, y);
            out.quad(rect_of(m, tx, ty, 3.0, h), TRACK);
            let thumb = (h * lines as f32 / rows.len() as f32).max(10.0);
            let offset = (h - thumb) * self.first as f32 / self.max_first as f32;
            out.quad(rect_of(m, tx, ty + offset, 3.0, thumb), THUMB);
        }
        self.keep_rows(font, room, rows);
    }

    /// The scroll arrows of one text area: up where it was scrolled down, down where it goes on. `(x, top, bottom)`
    /// are the text area's middle and its two ends; `(up, down)` say which arrows show.
    fn arrows(
        &self,
        m: &HudMetrics,
        res: &HudResources<'_>,
        out: &mut HudFrame,
        (x, top, bottom): (f32, f32, f32),
        (up, down): (bool, bool),
        area: Area,
    ) {
        if (res.image_size)(HudImage::NetricsaArrowUp).is_none() {
            return;
        }
        let bright = self.clock - self.moved[area as usize] < ARROW_FLASH;
        let tint = if bright {
            WHITE
        } else {
            Color([1.0, 1.0, 1.0, 0.5])
        };
        let mut put = |y: f32, uv: [f32; 4]| {
            let rect = rect_of(
                m,
                x - ARROW_SIZE / 2.0,
                y - ARROW_SIZE / 2.0,
                ARROW_SIZE,
                ARROW_SIZE,
            );
            out.image_uv(HudImage::NetricsaArrowUp, rect, uv, tint);
        };
        if up {
            put(top - ARROW_OFFSET - ARROW_SIZE / 2.0, [0.0, 0.0, 1.0, 1.0]);
        }
        if down {
            put(
                bottom + ARROW_OFFSET + ARROW_SIZE / 2.0,
                [0.0, 1.0, 1.0, 0.0],
            );
        }
    }

    /// The button bar under the boxes: the key that closes the page and the one that switches the left box. Returns the place of the
    /// first, big enough for a finger: from the bar's end to the second word, and down past the hint.
    fn button_bar(
        &self,
        m: &HudMetrics,
        res: &HudResources<'_>,
        out: &mut HudFrame,
        (px, py): (f32, f32),
    ) -> Rect {
        let size_of = |image| (res.image_size)(image).map(|(w, h)| (w as f32, h as f32));
        let g = grow(m, res.messages);
        let (bx, by) = (px + BAR_REL.0, py + BAR_REL.1);
        let bar_h = size_of(HudImage::NetricsaButtonBar).map_or(0.0, |(_, h)| h * BAR_STRETCH);
        if bar_h > 0.0 {
            out.image(
                HudImage::NetricsaButtonBar,
                rect_of(m, bx, by, BAR_WIDTH, bar_h),
                BUTTON_BAR,
            );
        }
        // A pad button whose picture the install lacks leaves the key's picture in its place.
        let picture = |key: HudImage, button: fn(PadPrompts) -> Option<PadPicture>| match self.pad {
            None => (!self.finger).then_some(key),
            Some(pad) => button(pad).map(|b| {
                let image = HudImage::NetricsaPad(crate::pad_words::picture(b));
                if size_of(image).is_some() { image } else { key }
            }),
        };
        let exit = self.say("ETRSHUD.Netricsa.Exit=exit");
        let exit_picture = picture(HudImage::NetricsaKeyTab, |p| p.exit);
        let use_picture = picture(HudImage::NetricsaKeyEnter, |p| p.toggle);
        // Bigger letters keep the middle of the line, and push the second key along instead of running into it.
        let lift = line_pitch(res.messages) * (g - 1.0).max(0.0) / 2.0;
        let use_width = use_picture
            .and_then(size_of)
            .map_or(0.0, |(w, _)| w * BAR_STRETCH + 4.0);
        let exit_end = EXIT_TEXT_REL.0 + line_units(m, res.messages, &exit, LIST_SCALE * g);
        let use_x = if g > 1.0 {
            USE_TEXT_REL.0.max(exit_end + FIT_MARGIN + use_width)
        } else {
            USE_TEXT_REL.0
        };
        for (image, text_x) in [(exit_picture, EXIT_TEXT_REL.0), (use_picture, use_x)] {
            let Some((image, (w, h))) = image.and_then(|i| Some((i, size_of(i)?))) else {
                continue;
            };
            let (w, h) = (w * BAR_STRETCH, h * BAR_STRETCH);
            out.image(
                image,
                rect_of(m, px + text_x - w - 4.0, by + (bar_h - h) / 2.0, w, h),
                WHITE,
            );
        }
        text(
            m,
            out,
            res.messages,
            &exit,
            m.point(px + EXIT_TEXT_REL.0, py + EXIT_TEXT_REL.1 - lift),
            LIST_SCALE * g,
            HAlign::Left,
            PALE_BLUE,
        );
        let toggle = if self.description {
            self.say("ETRSHUD.Netricsa.Statistic=statistic")
        } else {
            self.say("ETRSHUD.Netricsa.Description=description")
        };
        text(
            m,
            out,
            res.messages,
            &toggle,
            m.point(px + use_x, py + USE_TEXT_REL.1 - lift),
            LIST_SCALE * g,
            HAlign::Left,
            PALE_BLUE,
        );
        let hint = if self.pad.is_some() {
            self.say(
                "SS2RSNetricsa.HintPad=D-PAD UP / DOWN: objectives    LEFT / RIGHT: description",
            )
        } else if self.finger {
            self.say("SS2RSNetricsa.HintFinger=TAP \"{exit}\": close    TAP the page: {other}    DRAG: scroll")
                .replace("{exit}", &exit)
                .replace("{other}", &toggle)
        } else {
            self.say(
                "SS2RSNetricsa.HintKeys=UP / DOWN: objectives    PAGE UP / PAGE DOWN: description",
            )
        };
        let hint_grow = fitted(
            g,
            line_units(m, res.messages, &hint, HINT_SCALE),
            HINT_WIDTH,
        );
        let [red, green, blue, _] = PALE_BLUE.0;
        text(
            m,
            out,
            res.messages,
            &hint,
            m.point(px + PANEL.2 / 2.0, py + PANEL.3 + 6.0),
            HINT_SCALE * hint_grow,
            HAlign::Center,
            Color([red, green, blue, 0.7]),
        );
        let top = BAR_REL.1 - 12.0;
        rect_of(m, px, py + top, use_x - 10.0, PANEL.3 + 24.0 - top)
    }
}

/// `x, y, w, h` in canvas units as a window rectangle.
fn rect_of(m: &HudMetrics, x: f32, y: f32, w: f32, h: f32) -> Rect {
    let a = m.point(x, y);
    let b = m.point(x + w, y + h);
    Rect {
        x: a.x,
        y: a.y,
        w: b.x - a.x,
        h: b.y - a.y,
    }
}

/// How much bigger than the original's the page's letters are drawn: the player's text size (T10-010b, at most
/// [`MAX_GROW`], the boxes scroll but the statistics do not), and never below the smallest line the screen allows
/// ([`HudMetrics::with_min_text`], for a small screen held close). 1 with the defaults, which draw the page as before.
fn grow(m: &HudMetrics, font: Option<&BitmapFont>) -> f32 {
    let grow = m.text.min(MAX_GROW);
    match font {
        Some(font) => m.font_px(LIST_SCALE, font.line_height(), grow) / m.len(LIST_SCALE),
        None => grow,
    }
}

/// `grow` as far as something `size` long at the original's letters has `room` for it; never smaller than the original's
/// letters on that account.
fn fitted(grow: f32, size: f32, room: f32) -> f32 {
    if size > 0.0 {
        grow.min((room / size).max(1.0))
    } else {
        grow
    }
}

/// The width of `line` on the canvas as it is drawn: letters keep their shape where the canvas is stretched over a wide
/// window, so there they take fewer of its units.
fn line_units(m: &HudMetrics, font: Option<&BitmapFont>, line: &str, scale: f32) -> f32 {
    let across = rect_of(m, 0.0, 0.0, 1.0, 0.0).w;
    text_width(font, line, scale) * m.len(1.0) / across
}

/// The distance between two lines of the list, canvas units.
fn line_pitch(font: Option<&BitmapFont>) -> f32 {
    match font {
        Some(font) => font.line_height() as f32 * LIST_SCALE,
        None => FALLBACK_PX * 1.3,
    }
}

/// The width of `line` in canvas units.
fn text_width(font: Option<&BitmapFont>, line: &str, scale: f32) -> f32 {
    match font {
        Some(font) => font.width(line) as f32 * scale,
        None => line.chars().count() as f32 * FALLBACK_PX * 0.55,
    }
}

/// Break `text` into lines `room` texels wide (the fallback font counts columns).
fn wrap(font: Option<&BitmapFont>, room: f32, text: &str, mut push: impl FnMut(&str)) {
    let text = text.replace('\r', "");
    match font {
        Some(font) => font.wrap(&text, room as i32, &mut push),
        None => wrap_columns(&text, FALLBACK_COLUMNS, &mut push),
    }
}

/// A text box: a dark fill and, where the pictures are there, its four rounded corners and the lines between them
/// (`RenderLeftSide`: the corner picture at its native size, the strip turned a quarter for the top and bottom
/// edges), in the box line colour; a thin line without them.
fn box_frame(
    out: &mut HudFrame,
    res: &HudResources<'_>,
    at: &dyn Fn(f32, f32, f32, f32) -> Rect,
    (x, y, w, h): (f32, f32, f32, f32),
) {
    out.quad(at(x, y, w, h), Color([0.0, 0.0, 0.0, 0.35]));
    let have_corner = (res.image_size)(HudImage::NetricsaBoxCorner).is_some();
    let have_tile = (res.image_size)(HudImage::NetricsaBoxTile).is_some()
        && (res.image_size)(HudImage::NetricsaBoxTileFlat).is_some();
    if !have_corner || !have_tile {
        let t = 0.75;
        out.quad(at(x, y, w, t), LINE);
        out.quad(at(x, y + h - t, w, t), LINE);
        out.quad(at(x, y, t, h), LINE);
        out.quad(at(x + w - t, y, t, h), LINE);
        return;
    }
    let c = CORNER;
    // The picture is the top left corner; mirrored for the others.
    for (cx, cy, uv) in [
        (x, y, [0.0, 0.0, 1.0, 1.0]),
        (x + w - c, y, [1.0, 0.0, 0.0, 1.0]),
        (x, y + h - c, [0.0, 1.0, 1.0, 0.0]),
        (x + w - c, y + h - c, [1.0, 1.0, 0.0, 0.0]),
    ] {
        out.image_uv(HudImage::NetricsaBoxCorner, at(cx, cy, c, c), uv, LINE);
    }
    // The strip is 32 across with its line on the left side: as it is for the left edge, mirrored for the right.
    let (long_v, long_h) = (h - 2.0 * c, w - 2.0 * c);
    out.image_uv(
        HudImage::NetricsaBoxTile,
        at(x, y + c, c, long_v),
        [0.0, 0.0, 1.0, 1.0],
        LINE,
    );
    out.image_uv(
        HudImage::NetricsaBoxTile,
        at(x + w - c, y + c, c, long_v),
        [1.0, 0.0, 0.0, 1.0],
        LINE,
    );
    // The strip turned a quarter has its line along the top; upside down along the bottom.
    out.image_uv(
        HudImage::NetricsaBoxTileFlat,
        at(x + c, y, long_h, c),
        [0.0, 0.0, 1.0, 1.0],
        LINE,
    );
    out.image_uv(
        HudImage::NetricsaBoxTileFlat,
        at(x + c, y + h - c, long_h, c),
        [0.0, 1.0, 1.0, 0.0],
        LINE,
    );
}

/// One line in `font` at `scale` canvas units per texel over a shadow, or in the fallback text.
#[allow(clippy::too_many_arguments)]
fn text(
    m: &HudMetrics,
    out: &mut HudFrame,
    font: Option<&BitmapFont>,
    text: &str,
    at: Vec2,
    scale: f32,
    align: HAlign,
    color: Color,
) {
    let Some(font) = font else {
        out.cmds.push(HudCmd::Text {
            pos: at,
            text: Cow::Owned(text.to_owned()),
            px: m.len(FALLBACK_PX),
            color,
            align,
        });
        return;
    };
    let px = m.len(scale);
    let drop = m.len(1.0);
    let shadow = Vec2 {
        x: at.x + drop,
        y: at.y + drop,
    };
    let shade = Color([0.0, 0.0, 0.0, color.0[3] * 0.75]);
    font.draw_line(out, text, shadow, px, align, shade);
    font.draw_line(out, text, at, px, align, color);
}

/// Break `text` at spaces into lines of at most `columns` characters (the fallback font has no widths).
fn wrap_columns(text: &str, columns: usize, mut line: impl FnMut(&str)) {
    for paragraph in text.split('\n') {
        let mut current = String::new();
        for word in paragraph.split_whitespace() {
            if !current.is_empty() && current.chars().count() + 1 + word.chars().count() > columns {
                line(&current);
                current.clear();
            }
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(word);
        }
        line(&current);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud::GlyphRect;

    fn font() -> BitmapFont {
        // Every character 10 texels wide, 20 high.
        let glyph = GlyphRect {
            x: 0,
            y: 0,
            w: 10,
            h: 20,
            x_offset: 0,
            advance: 10,
        };
        BitmapFont::new(
            HudImage::MessageFont,
            (64, 64),
            vec![glyph],
            vec![0; 256],
            20,
        )
        .expect("a font")
    }

    fn objectives(n: usize) -> Vec<ObjectiveLine> {
        (0..n)
            .map(|i| ObjectiveLine {
                text: format!(
                    "Objective number {i} needs a long wrapped sentence to say what to do"
                ),
                dimmed: i % 2 == 1,
            })
            .collect()
    }

    fn level() -> NetricsaLevel {
        NetricsaLevel {
            name: "JUNGLE".to_owned(),
            description: "Welcome to M'Digbo, Sam!\r\nFind the village. ".repeat(30),
            score: 12_345,
            difficulty: "NORMAL".to_owned(),
            kills: 42,
            lives: Some(3),
            secrets: 1,
            secrets_total: 4,
            playing_seconds: 3725,
            par_seconds: 600,
        }
    }

    fn draw(page: &mut NetricsaPage, with_font: bool) -> HudFrame {
        draw_with(page, with_font, &|_| None)
    }

    fn draw_with(
        page: &mut NetricsaPage,
        with_font: bool,
        size: &dyn Fn(HudImage) -> Option<(u32, u32)>,
    ) -> HudFrame {
        let m = HudMetrics::new(1280, 720).unwrap();
        let f = font();
        let res = HudResources {
            numbers: with_font.then_some(&f),
            messages: with_font.then_some(&f),
            image_size: size,
        };
        let mut out = HudFrame::default();
        page.draw(&m, &res, &mut out);
        out
    }

    fn texts(frame: &HudFrame) -> Vec<String> {
        frame
            .cmds
            .iter()
            .filter_map(|c| match c {
                HudCmd::Text { text, .. } => Some(text.to_string()),
                _ => None,
            })
            .collect()
    }

    fn all_pictures(_: HudImage) -> Option<(u32, u32)> {
        Some((64, 64))
    }

    /// T10-010b: the page's letters follow the player's text size and the smallest line of a small screen, and with
    /// the defaults they are as the original's.
    #[test]
    fn the_letters_follow_the_text_size_and_the_smallest_line() {
        let f = font();
        let m = HudMetrics::new(1280, 720).unwrap();
        assert_eq!(grow(&m, Some(&f)), 1.0);
        assert_eq!(grow(&m, None), 1.0);
        assert_eq!(grow(&m.with_text_scale(1.25), Some(&f)), 1.25);
        assert_eq!(grow(&m.with_text_scale(2.0), Some(&f)), MAX_GROW);
        // A line may not be below 60 pixels here, which is more than the page's 0.2 canvas units a texel give.
        let small = m.with_min_text(60.0);
        let line = f.line_height() as f32;
        assert!(grow(&small, Some(&f)) > 1.0);
        assert!(small.font_px(LIST_SCALE, f.line_height(), grow(&small, Some(&f))) * line >= 59.0);
    }

    #[test]
    fn a_bigger_text_size_draws_the_page_bigger_and_still_in_order() {
        let draw_at = |text: f32| {
            let m = HudMetrics::new(1280, 720).unwrap().with_text_scale(text);
            let f = font();
            let res = HudResources {
                numbers: Some(&f),
                messages: Some(&f),
                image_size: &|_| None,
            };
            let mut page = NetricsaPage::new(objectives(3)).with_level(level());
            let mut out = HudFrame::default();
            page.draw(&m, &res, &mut out);
            out
        };
        let (plain, big) = (draw_at(1.0), draw_at(1.5));
        assert_ne!(plain, big);
        assert_eq!(draw_at(1.0), plain);
    }

    /// T10-185: whatever the text size, the letters stay inside the panel (the hint line stands under it), the statistics
    /// in their box, and the two keys' words apart. The letters here are as big as those of the install's font.
    #[test]
    fn bigger_letters_stay_inside_their_boxes() {
        let glyph = GlyphRect {
            x: 0,
            y: 0,
            w: 48,
            h: 90,
            x_offset: 0,
            advance: 50,
        };
        let f = BitmapFont::new(
            HudImage::MessageFont,
            (64, 128),
            vec![glyph],
            vec![0; 256],
            102,
        )
        .expect("a font");
        for (size, text) in [
            ((1280, 720), 1.0),
            ((1280, 720), 1.5),
            ((2400, 1080), 1.5),
            ((1024, 768), 1.25),
        ] {
            let m = HudMetrics::new(size.0, size.1).unwrap();
            let m = m.with_text_scale(text);
            let res = HudResources {
                numbers: Some(&f),
                messages: Some(&f),
                image_size: &all_pictures,
            };
            let mut page = NetricsaPage::new(objectives(3)).with_level(level());
            let mut out = HudFrame::default();
            page.draw(&m, &res, &mut out);
            let letters: Vec<Rect> = out
                .cmds
                .iter()
                .filter_map(|c| match c {
                    HudCmd::Image { image, rect, .. } if *image == HudImage::MessageFont => {
                        Some(*rect)
                    }
                    _ => None,
                })
                .collect();
            let (px, py, pw, ph) = PANEL;
            let panel = rect_of(&m, px, py, pw, ph);
            let under = m.point(0.0, py + ph).y;
            let hint: Vec<&Rect> = letters.iter().filter(|r| r.y >= under).collect();
            assert!(!hint.is_empty());
            for r in letters.iter().filter(|r| r.y < under) {
                assert!(
                    r.x >= panel.x && r.x + r.w <= panel.x + panel.w,
                    "{r:?} beside {panel:?} at {size:?}, {text}"
                );
            }
            // The statistics end over the bar of keys, whose words begin at `BAR_REL`.
            let bar = m.point(0.0, py + BAR_REL.1 - 4.0).y;
            let box_end = m.point(0.0, py + PANEL.3 * LEFT_BOTTOM + 4.0).y;
            assert!(
                letters
                    .iter()
                    .filter(|r| r.y < bar)
                    .all(|r| r.y + r.h <= box_end),
                "a row runs into the keys at {size:?}, {text}"
            );
            // The hint is never smaller than the original's page would have it.
            let height = hint[0].h / (m.len(HINT_SCALE) * 90.0);
            assert!((0.999..1.501).contains(&height), "{height}");
        }
    }

    #[test]
    fn the_title_and_the_objectives_are_drawn_without_fonts_too() {
        let mut page = NetricsaPage::new(objectives(2));
        let shown = texts(&draw(&mut page, false));
        assert!(shown.iter().any(|t| t == "MISSION OBJECTIVES"), "{shown:?}");
        assert!(shown.iter().any(|t| t.starts_with("Objective number 0")));
        assert!(shown.iter().any(|t| t.starts_with("Objective number 1")));
    }

    #[test]
    fn an_empty_list_draws_the_title_and_no_objective() {
        let mut page = NetricsaPage::new(Vec::new());
        let shown = texts(&draw(&mut page, false));
        assert!(shown.iter().any(|t| t == "MISSION OBJECTIVES"));
        assert!(!shown.iter().any(|t| t.contains("Objective")));
    }

    #[test]
    fn scrolling_stays_inside_the_list_and_moves_the_first_line() {
        let mut page = NetricsaPage::new(objectives(12));
        let top = texts(&draw(&mut page, false));
        assert!(top.iter().any(|t| t.starts_with("Objective number 0")));
        page.scroll(-5);
        assert_eq!(page.first_line(), 0);
        page.scroll(3);
        let moved = texts(&draw(&mut page, false));
        assert_eq!(page.first_line(), 3);
        assert_ne!(top, moved);
        page.scroll(10_000);
        draw(&mut page, false);
        let last = page.first_line();
        assert!(last > 3);
        page.scroll(1);
        assert_eq!(page.first_line(), last, "the end of the list stops it");
        let end = texts(&draw(&mut page, false));
        assert!(
            end.iter().any(|t| t.starts_with("Objective number 11"))
                || end.iter().any(|t| t.contains("to do"))
        );
    }

    #[test]
    fn a_done_objective_is_dimmed_and_an_open_one_is_not() {
        let mut page = NetricsaPage::new(objectives(2));
        let frame = draw(&mut page, false);
        let alpha_of = |prefix: &str| {
            frame.cmds.iter().find_map(|c| match c {
                HudCmd::Text { text, color, .. } if text.starts_with(prefix) => Some(color.0[3]),
                _ => None,
            })
        };
        assert_eq!(alpha_of("Objective number 0"), Some(1.0));
        assert_eq!(alpha_of("Objective number 1"), Some(0.5));
    }

    #[test]
    fn with_a_font_the_text_is_wrapped_to_the_box() {
        let long = "walk to the far village and talk to the elder ".repeat(12);
        let mut page = NetricsaPage::new(vec![ObjectiveLine {
            text: long,
            dimmed: false,
        }]);
        let frame = draw(&mut page, true);
        // Glyph images stand for the lines; the wrapped text makes several rows of them.
        let rows: std::collections::BTreeSet<i32> = frame
            .cmds
            .iter()
            .filter_map(|c| match c {
                HudCmd::Image { rect, tint, .. } if tint.0[0] == 1.0 && tint.0[3] == 1.0 => {
                    Some(rect.y as i32)
                }
                _ => None,
            })
            .collect();
        assert!(rows.len() >= 2, "{rows:?}");
    }

    #[test]
    fn the_statistics_show_the_seven_rows_in_the_original_s_order() {
        let mut page = NetricsaPage::new(Vec::new()).with_level(level());
        let shown = texts(&draw(&mut page, false));
        let labels = [
            "SCORE:",
            "DIFFICULTY:",
            "KILLS:",
            "LIVES:",
            "SECRETS:",
            "PLAYTIME:",
            "EST. TIME:",
        ];
        let places: Vec<_> = labels
            .iter()
            .map(|l| shown.iter().position(|s| s == l))
            .collect();
        assert!(places.iter().all(Option::is_some), "{shown:?}");
        assert!(places.windows(2).all(|w| w[0] < w[1]), "{places:?}");
        for value in ["12345", "NORMAL", "42", "3", "1/4", "01:02:05", "00:10:00"] {
            assert!(shown.iter().any(|s| s == value), "{value} in {shown:?}");
        }
    }

    #[test]
    fn the_labels_are_looked_up_in_the_tables() {
        let mut table = StringTable::new();
        table.add_table(
            "HUD.Netricsa.Score=A*\nHUD.Netricsa.EstTime=B*\nHUD.Netricsa.Exit=C*\n\
             HUD.Netricsa.MissionObjectives=D*\nHUD.Netricsa.Level=E*\n",
        );
        let mut page = NetricsaPage::new(Vec::new())
            .with_level(level())
            .with_strings(table);
        let shown = texts(&draw(&mut page, false));
        for want in ["A*", "B*", "C*", "D*", "E*"] {
            assert!(shown.iter().any(|s| s == want), "{want} in {shown:?}");
        }
    }

    #[test]
    fn a_game_without_lives_has_no_lives_row() {
        let mut level = level();
        level.lives = None;
        let mut page = NetricsaPage::new(Vec::new()).with_level(level);
        let shown = texts(&draw(&mut page, false));
        assert!(!shown.iter().any(|s| s == "LIVES:"));
        assert!(shown.iter().any(|s| s == "SECRETS:"));
    }

    #[test]
    fn the_clock_text_is_hours_minutes_seconds() {
        assert_eq!(clock_text(0), "00:00:00");
        assert_eq!(clock_text(3599), "00:59:59");
        assert_eq!(clock_text(36_000), "10:00:00");
    }

    #[test]
    fn the_use_key_swaps_the_statistics_for_the_description_and_back() {
        let mut page = NetricsaPage::new(Vec::new()).with_level(level());
        assert!(!page.shows_description());
        page.toggle_left();
        assert!(page.shows_description());
        let shown = texts(&draw(&mut page, false));
        assert!(!shown.iter().any(|s| s == "SCORE:"), "{shown:?}");
        assert!(shown.iter().any(|s| s.starts_with("Welcome to M'Digbo")));
        assert!(shown.iter().any(|s| s == "statistic"));
        page.toggle_left();
        let shown = texts(&draw(&mut page, false));
        assert!(shown.iter().any(|s| s == "SCORE:"));
        assert!(shown.iter().any(|s| s == "description"));
    }

    #[test]
    fn the_description_scrolls_by_itself_and_stops_at_its_ends() {
        let mut page = NetricsaPage::new(objectives(12)).with_level(level());
        page.toggle_left();
        draw(&mut page, false);
        page.scroll_description(2);
        assert_eq!(page.description_line(), 2);
        assert_eq!(page.first_line(), 0, "the objectives stay");
        page.scroll_description(-10);
        assert_eq!(page.description_line(), 0);
        page.scroll_description(10_000);
        draw(&mut page, false);
        let end = page.description_line();
        assert!(end > 2);
        page.scroll_description(1);
        assert_eq!(page.description_line(), end);
    }

    fn arrow_count(frame: &HudFrame) -> usize {
        frame
            .cmds
            .iter()
            .filter(
                |c| matches!(c, HudCmd::Image { image, .. } if *image == HudImage::NetricsaArrowUp),
            )
            .count()
    }

    #[test]
    fn the_arrows_show_only_where_the_text_goes_on() {
        let mut page = NetricsaPage::new(objectives(40));
        assert_eq!(arrow_count(&draw_with(&mut page, true, &all_pictures)), 1);
        page.scroll(1);
        assert_eq!(arrow_count(&draw_with(&mut page, true, &all_pictures)), 2);
        page.scroll(10_000);
        draw_with(&mut page, true, &all_pictures);
        assert_eq!(arrow_count(&draw_with(&mut page, true, &all_pictures)), 1);
        let mut short = NetricsaPage::new(objectives(1));
        assert_eq!(arrow_count(&draw_with(&mut short, true, &all_pictures)), 0);
    }

    fn turn_of(page: &mut NetricsaPage, image: HudImage) -> Option<f32> {
        draw_with(page, true, &all_pictures)
            .cmds
            .iter()
            .find_map(|c| match c {
                HudCmd::RotatedImage {
                    image: i, angle, ..
                } if *i == image => Some(*angle),
                _ => None,
            })
    }

    #[test]
    fn the_ring_turns_with_the_clock_and_the_glow_turns_the_other_way() {
        let mut page = NetricsaPage::new(Vec::new());
        assert_eq!(turn_of(&mut page, HudImage::NetricsaLeftRing), Some(0.0));
        page.tick(0.25);
        let left = turn_of(&mut page, HudImage::NetricsaLeftRing).unwrap();
        let right = turn_of(&mut page, HudImage::NetricsaRightGlow).unwrap();
        assert!((left - 0.25 * RING_DEGREES_PER_SECOND.to_radians()).abs() < 1e-5);
        assert!((left + right).abs() < 1e-6);
    }

    #[test]
    fn the_letter_is_seen_from_behind_after_half_a_turn() {
        let mirrored = |page: &mut NetricsaPage| {
            draw_with(page, true, &all_pictures).cmds.iter().any(|c| {
                matches!(c, HudCmd::Image { image: HudImage::NetricsaN, uv, .. } if uv[0] > uv[2])
            })
        };
        let mut page = NetricsaPage::new(Vec::new());
        assert!(!mirrored(&mut page));
        // A turn of 180 degrees a second: a second is half a turn of the letter's width.
        page.tick(1.0);
        assert!(mirrored(&mut page));
    }

    #[test]
    fn the_sign_says_lite() {
        let mut page = NetricsaPage::new(Vec::new());
        let shown = texts(&draw(&mut page, false));
        assert!(shown.iter().any(|t| t == "v2.0 LITE"), "{shown:?}");
        assert!(shown.iter().any(|t| t == "LEVEL"));
    }

    #[test]
    fn the_pictures_stay_inside_the_original_s_panel() {
        let mut page = NetricsaPage::new(objectives(3)).with_level(level());
        let m = HudMetrics::new(1280, 720).unwrap();
        let frame = draw_with(&mut page, true, &all_pictures);
        let (px, py, pw, ph) = PANEL;
        let (left, top) = (m.point(px, py), m.point(px, py));
        let right = m.point(px + pw, py + ph);
        let slack = m.len(40.0);
        for cmd in &frame.cmds {
            let rect = match cmd {
                HudCmd::Image { rect, .. } | HudCmd::RotatedImage { rect, .. } => rect,
                _ => continue,
            };
            if rect.w >= m.window.0 {
                continue;
            }
            assert!(
                rect.x >= left.x - slack && rect.x + rect.w <= right.x + slack,
                "{cmd:?}"
            );
            assert!(
                rect.y >= top.y - slack && rect.y <= right.y + slack,
                "{cmd:?}"
            );
        }
    }

    #[test]
    fn the_button_bar_shows_the_pads_buttons_while_a_pad_is_in_use() {
        // Every picture 32 by 32 but the B button's, which the install lacks here.
        let sizes = |image| (image != HudImage::NetricsaPad(PadPicture::B)).then_some((32, 32));
        let shown = |page: &mut NetricsaPage| -> Vec<HudImage> {
            draw_with(page, true, &sizes)
                .cmds
                .iter()
                .filter_map(|c| match c {
                    HudCmd::Image { image, .. } => Some(*image),
                    _ => None,
                })
                .filter(|i| {
                    matches!(
                        i,
                        HudImage::NetricsaKeyTab
                            | HudImage::NetricsaKeyEnter
                            | HudImage::NetricsaPad(_)
                    )
                })
                .collect()
        };
        let mut page = NetricsaPage::new(Vec::new());
        let keys = [HudImage::NetricsaKeyTab, HudImage::NetricsaKeyEnter];
        assert_eq!(shown(&mut page), keys);
        page.set_pad(Some(PadPrompts {
            exit: Some(PadPicture::Y),
            toggle: Some(PadPicture::X),
        }));
        assert_eq!(
            shown(&mut page),
            [PadPicture::Y, PadPicture::X].map(HudImage::NetricsaPad)
        );
        // A button with no picture draws none; a picture that is not there leaves the key's.
        page.set_pad(Some(PadPrompts {
            exit: Some(PadPicture::B),
            toggle: None,
        }));
        assert_eq!(shown(&mut page), [HudImage::NetricsaKeyTab]);
        page.set_pad(None);
        assert_eq!(shown(&mut page), keys);
        // Fingers have neither, and a pad attached to a phone comes first (T10-204).
        page.set_finger(true);
        assert_eq!(shown(&mut page), []);
        page.set_pad(Some(PadPrompts {
            exit: Some(PadPicture::Y),
            toggle: None,
        }));
        assert_eq!(shown(&mut page), [HudImage::NetricsaPad(PadPicture::Y)]);
    }

    /// T10-204: with fingers the hint names no key, and a tap on "exit" closes the page, one elsewhere does not.
    #[test]
    fn fingers_read_of_taps_and_find_the_exit() {
        let f = font();
        for window in [(1280, 720), (2400, 1080), (1024, 768)] {
            let mut page = NetricsaPage::new(objectives(2)).with_level(level());
            page.set_finger(true);
            let said = texts(&draw_with(&mut page, false, &all_pictures)).join("|");
            let hint = "TAP \"exit\": close    TAP the page: description    DRAG: scroll";
            assert!(said.contains(hint), "{said}");
            assert!(!said.contains("PAGE UP"), "{said}");
            frame_with(&mut page, &f, window);
            let m = HudMetrics::new(window.0, window.1).unwrap();
            let at = |x: f32, y: f32| m.point(PANEL.0 + x, PANEL.1 + y);
            assert!(page.exit_tapped(at(EXIT_TEXT_REL.0 + 5.0, EXIT_TEXT_REL.1 + 5.0)));
            for (x, y) in [(USE_TEXT_REL.0 + 5.0, USE_TEXT_REL.1 + 5.0), (60.0, 200.0)] {
                assert!(!page.exit_tapped(at(x, y)), "{x} {y}");
            }
            page.set_finger(false);
            assert!(!page.exit_tapped(at(EXIT_TEXT_REL.0 + 5.0, EXIT_TEXT_REL.1 + 5.0)));
        }
    }

    /// A frame of the page with one font, so that its place (a cache key) is the same from frame to frame.
    fn frame_with(page: &mut NetricsaPage, f: &BitmapFont, window: (u32, u32)) -> HudFrame {
        let m = HudMetrics::new(window.0, window.1).unwrap();
        let res = HudResources {
            numbers: Some(f),
            messages: Some(f),
            image_size: &|_| None,
        };
        let mut out = HudFrame::default();
        page.draw(&m, &res, &mut out);
        out
    }

    /// T10-196: the wrapped lines and the statistic rows are made once, and again only when their content or the width changes.
    #[test]
    fn nothing_is_wrapped_again_while_the_content_and_the_width_stay() {
        let f = font();
        let mut page = NetricsaPage::new(objectives(6)).with_level(level());
        let first = texts(&frame_with(&mut page, &f, (1280, 720)));
        assert_eq!(page.built, [1, 1, 0], "the statistics and the list");
        let again = texts(&frame_with(&mut page, &f, (1280, 720)));
        assert_eq!(page.built, [1, 1, 0], "nothing is made again");
        assert_eq!(first, again);
        // The description is wrapped when the left box shows it.
        page.toggle_left();
        frame_with(&mut page, &f, (1280, 720));
        frame_with(&mut page, &f, (1280, 720));
        assert_eq!(page.built, [1, 1, 1]);
        page.toggle_left();
        frame_with(&mut page, &f, (1280, 720));
        assert_eq!(
            page.built,
            [1, 1, 1],
            "the statistics were kept while the description showed"
        );
        // A window of another shape has its own width.
        frame_with(&mut page, &f, (1920, 720));
        assert_eq!(page.built[1], 2);
        // Only what changed is made again.
        let mut moved = level();
        moved.kills += 1;
        page.refresh(objectives(6), moved);
        frame_with(&mut page, &f, (1920, 720));
        assert_eq!(
            page.built,
            [2, 2, 1],
            "the numbers changed, the words did not"
        );
        page.refresh(objectives(7), page.level.clone());
        frame_with(&mut page, &f, (1920, 720));
        assert_eq!(page.built, [2, 3, 1]);
    }

    /// T10-196: a refreshed page shows the new numbers and objectives and keeps the box that was chosen and the scroll places.
    #[test]
    fn a_refresh_keeps_the_box_and_the_scroll_and_shows_the_new_numbers() {
        let mut page = NetricsaPage::new(objectives(12)).with_level(level());
        draw(&mut page, false);
        page.scroll(3);
        page.toggle_left();
        draw(&mut page, false);
        page.scroll_description(2);
        draw(&mut page, false);
        let (first, desc) = (page.first_line(), page.description_line());
        assert!(first > 0 && desc > 0);
        let mut later = level();
        later.kills = 99;
        later.secrets = 3;
        later.playing_seconds = 3800;
        page.refresh(objectives(13), later);
        draw(&mut page, false);
        assert!(page.shows_description(), "the box that was chosen");
        assert_eq!(page.first_line(), first);
        assert_eq!(page.description_line(), desc);
        assert_eq!(page.objectives().len(), 13);
        page.toggle_left();
        draw(&mut page, false);
        let rows = statistic_rows(&page.level, &page.strings);
        for value in ["99", "3/4", "01:03:20"] {
            assert!(rows.iter().any(|(_, v)| v == value), "{value} in {rows:?}");
        }
        assert_eq!(
            page.stat_rows.as_deref(),
            Some(&rows[..]),
            "and the page draws these"
        );
    }

    #[test]
    fn the_refresh_is_due_once_a_second_of_the_pages_clock() {
        let mut page = NetricsaPage::new(Vec::new());
        assert!(!page.refresh_due(1.0));
        page.tick(0.6);
        assert!(!page.refresh_due(1.0));
        page.tick(0.6);
        assert!(page.refresh_due(1.0));
        assert!(
            !page.refresh_due(1.0),
            "and then not again until a second has passed"
        );
        page.tick(1.0);
        assert!(page.refresh_due(1.0));
    }
}

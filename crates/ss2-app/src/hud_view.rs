//! The HUD of a level as the app runs it (T10-003): the `ss2_ui::hud::Hud`, its loaded assets and the frames it
//! draws into, plus the glue from the game's own state to what the HUD shows.
//!
//! The flow, once per frame: [`HudView::update`] (in `App::advance`) ages the lines and flashes and starts the
//! shake of a number that changed; [`HudView::build`] (in `App::redraw`) loads the assets the first time (and a
//! crosshair the first time it is wanted), lays the HUD out for the window and fills [`HudView::frame`], the
//! `UiFrame` the renderer draws over the world. Events reach the HUD through [`HudView::say`],
//! [`HudView::picked`] and [`HudView::hit`].

use ss2_core::math::Vec3;
use ss2_game::entities::AimedPuppet;
use ss2_game::entities::MiniBossBar;
use ss2_game::items::{ItemEffect, PowerUpIndex};
use ss2_game::power_ups::duration_seconds;
use ss2_game::radar::Radar;
use ss2_game::way_markers::{self, WayMarker, WayMarkerKind};
use ss2_game::weapon_data::AmmoKind;
use ss2_game::weapon_slots::WeaponSelection;
use ss2_game::weapon_switch::strength_rank;
use ss2_render::{ImageHandle, Renderer, UiFrame};
use ss2_render_api::{Camera, Projection};
use ss2_sim::EntityId;
use ss2_ui::accessibility::{AccessibilitySettings, StatusPalette};
use ss2_ui::high_contrast;
use ss2_ui::hud::{
    AmmoIcon, BossShown, DEFAULT_CROSSHAIR_SIZE, Edge, Hud, HudCmd, HudFrame, HudImage, HudMetrics,
    HudResources, HudState, Insets, ListedWeapon, NetricsaLevel, NetricsaPage, ObjectiveLine,
    PowerUpShown, RadarDot, RadarShown, ScopeShown, StackExtras, Talker, VERTICAL_ROWS,
    WeaponListShown, edge_for, overlays, scope,
};
use ss2_ui::l10n::StringTable;
use ss2_ui::{Color, Rect, Vec2};
use ss2_vfs::Vfs;

use crate::controls::InHand;
use crate::hud_assets::HudAssets;

/// The HUD, its assets and its frames.
pub(crate) struct HudView {
    hud: Hud,
    /// Whether the text effect files were handed to the HUD (T10-058).
    effects_set: bool,
    assets: Option<HudAssets>,
    frame: HudFrame,
    /// The strips of the window a notch or rounded corners cover, which the HUD stays out of (T03-008).
    insets: Insets,
    /// Whether a wide window's HUD keeps to the 16:9 middle ([`HudView::set_narrow`]).
    narrow: bool,
    /// The player's UI size (T10-080).
    user_scale: f32,
    /// The player's accessibility options, as far as the HUD draws them (T10-010b).
    access: AccessibilitySettings,
    /// The lowest line of text on this display, window pixels (T10-057b).
    min_text_px: f32,
    ui: UiFrame,
    /// The registered boss's name and its health from 0 to 1 (T09-020a).
    boss: Option<(String, f32)>,
    /// Whether that boss ignores damage now: its bar flashes (T10-056).
    boss_invulnerable: bool,
    /// The boss's own picture (`mpp_ptxBossIcon`, T10-039), and the character file it was read for.
    boss_icon: Option<(String, Option<u8>)>,
    /// The character file's own boss name (`mpp_strBossName`, tagged), for a boss the script gave none (T10-109).
    boss_own_name: Option<String>,
    /// The use key's prompt for what the player looks at (T09-169: a ride to get into).
    prompt: Option<String>,
    respawn: bool,
    /// The game's own strings of the install's language (T10-011); English when it has no tables.
    strings: StringTable,
    /// Whether the player with no lives left reads "Game over" (T10-044).
    game_over: bool,
    /// What the player has in the hands: the line under "Game over" names the way on with it.
    game_over_hand: InHand,
    /// What the respawn prompt says (it names the fire key).
    respawn_text: String,
    the_end: bool,
    power_ups: Vec<PowerUpShown>,
    /// The enemy marker of this frame, and the seconds since another one was aimed at (T09-191).
    target: Option<TargetMarker>,
    target_age: f32,
    /// The way point markers of this frame and their pulse, 0 to 1 (T09-092).
    way_marks: Vec<WayMark>,
    world_bars: Vec<WorldBar>,
    way_pulse: f32,
    /// The radar, while the game option puts it on the screen (T09-291).
    radar: Option<RadarShown>,
    /// A level script keeps Netricsa's icon up.
    netricsa: bool,
    /// Seconds the icon stays up for a found secret.
    netricsa_left: f32,
    /// Netricsa's mission page while the player has it open (T10-008).
    page: Option<NetricsaPage>,
    /// The sniper's scope while the rifle is zoomed (T09-015m), drawn under the HUD.
    scope: Option<ScopeShown>,
    scope_frame: HudFrame,
    /// The Serious Bomb's white-out this frame (T09-015k): its colour, covering the whole window.
    glare: Option<[f32; 4]>,
    /// Seconds since the player was last booted (a level start, a respawn, a continue, a restored checkpoint): the black
    /// that clears over the first half second of it (T09-492).
    boot_age: f32,
    /// Whether the player was dead at the last [`HudView::update`].
    was_dead: bool,
}

/// The marker on the aimed enemy (T09-191), placed by its share of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TargetMarker {
    /// Which enemy: the pulse starts again on another one.
    pub(crate) entity: EntityId,
    /// Its centre, 0 to 1 from the left and from the top.
    pub(crate) at: (f32, f32),
    /// The diagonal of its box as it is seen, as a share of the window's height.
    pub(crate) diagonal: f32,
    /// Its health colour.
    pub(crate) color: Color,
}

/// A navigation beacon's or objective's marker on the screen (T09-092), placed by its share of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WayMark {
    /// 0 to 1 from the left and from the top.
    pub(crate) at: (f32, f32),
    /// The distance from the camera, written on the marker.
    pub(crate) metres: u32,
    /// Yellow for a beacon, orange for an objective; the alpha is the marker's strength.
    pub(crate) color: Color,
}

/// Where `camera` shows the `markers`, `since_use` seconds after the Use key: none behind the eye, none near by,
/// none once the key's seven seconds are over.
pub(crate) fn way_marks(
    camera: &Camera,
    aspect: f32,
    since_use: f32,
    markers: &[WayMarker],
) -> Vec<WayMark> {
    let shown = way_markers::use_strength(since_use);
    let view_projection = camera.view_projection(aspect);
    markers
        .iter()
        .filter_map(|marker| {
            let distance = camera.position.distance(marker.position);
            let alpha = shown * way_markers::distance_strength(distance);
            let clip = view_projection * marker.position.extend(1.0);
            (alpha > 0.0 && clip.w > 0.0).then(|| {
                let [r, g, b] = match marker.kind {
                    WayMarkerKind::Beacon => [1.0, 1.0, 0.0],
                    WayMarkerKind::Objective => [1.0, 127.0 / 255.0, 63.0 / 255.0],
                };
                WayMark {
                    at: (0.5 + 0.5 * clip.x / clip.w, 0.5 - 0.5 * clip.y / clip.w),
                    metres: distance as u32,
                    color: Color([r, g, b, alpha]),
                }
            })
        })
        .collect()
}

/// A mini-boss bar as the HUD draws it: its middle and its width as shares of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WorldBar {
    at: (f32, f32),
    width: f32,
    ratio: f32,
}

/// The mini-boss bars put on the screen (T09-817): each is as wide as its metres look from here.
pub(crate) fn world_bars(camera: &Camera, aspect: f32, bars: &[MiniBossBar]) -> Vec<WorldBar> {
    let view_projection = camera.view_projection(aspect);
    let right = camera.forward().cross(Vec3::Y).normalize_or(Vec3::X);
    let on_screen = |point: Vec3| {
        let clip = view_projection * point.extend(1.0);
        (clip.w > 0.0).then(|| (0.5 + 0.5 * clip.x / clip.w, 0.5 - 0.5 * clip.y / clip.w))
    };
    bars.iter()
        .filter_map(|bar| {
            let at = on_screen(bar.centre)?;
            let side = on_screen(bar.centre + right * (bar.width * 0.5))?;
            Some(WorldBar {
                at,
                width: 2.0 * (side.0 - at.0).abs(),
                ratio: bar.ratio,
            })
        })
        .collect()
}

/// A mini-boss bar: a dark back and the health left, a tenth as high as wide. **Stand-in:** the
/// original draws its own edge and tile textures.
fn world_bar(frame: &mut HudFrame, m: &HudMetrics, bar: &WorldBar, palette: Option<StatusPalette>) {
    let w = bar.width * m.window.0;
    let h = w * 0.1;
    let mut rect = Rect {
        x: bar.at.0 * m.window.0 - w * 0.5,
        y: bar.at.1 * m.window.1 - h * 0.5,
        w,
        h,
    };
    frame.quad(rect, Color([0.0, 0.0, 0.0, 0.6]));
    rect.w = w * bar.ratio;
    frame.quad(rect, status_color(health_color(bar.ratio), palette));
}

/// The game's radar as the HUD draws it, its dial's corner at `corner` on the HUD canvas (T09-291).
pub(crate) fn radar_shown(corner: (f32, f32), radar: &Radar) -> RadarShown {
    let dot = |mark: &ss2_game::radar::RadarMark| {
        let argb = mark.kind.argb();
        let [a, r, g, b] = argb.to_be_bytes().map(|c| f32::from(c) / 255.0);
        RadarDot {
            at: mark.at,
            color: Color([r, g, b, a]),
            arrow: mark.arrow,
        }
    };
    RadarShown {
        corner,
        turn: radar.turn,
        dots: radar.marks.iter().map(dot).collect(),
    }
}

/// The marker's picture at the top of its pulse, window pixels (`ggp_pixNavBeaconCrosshairSize`).
const WAY_MARK_PIXELS: f32 = 100.0;

/// The status colours of the options, `None` for a player who keeps the original's.
pub(crate) fn status_palette(access: &AccessibilitySettings) -> Option<StatusPalette> {
    access.hud_palette()
}

/// One of [`health_color`]'s three in `palette`'s colour of the same meaning.
pub(crate) fn status_color(color: Color, palette: Option<StatusPalette>) -> Color {
    let Some(p) = palette else {
        return color;
    };
    let [r, g, b] = match color.0 {
        [1.0, 0.0, 0.0, _] => p.danger,
        [1.0, 1.0, 0.0, _] => p.caution,
        [0.0, 1.0, 0.0, _] => p.good,
        _ => return color,
    };
    Color([r, g, b, color.0[3]])
}

/// The bomb's white-out with the flashes at `strength`.
fn soft_glare([r, g, b, a]: [f32; 4], strength: f32) -> [f32; 4] {
    [r, g, b, a * strength]
}

/// The colour of an enemy's health: red under a quarter, green from three quarters, else yellow.
pub(crate) fn health_color(ratio: f32) -> Color {
    if ratio < 0.25 {
        Color([1.0, 0.0, 0.0, 1.0])
    } else if ratio >= 0.75 {
        Color([0.0, 1.0, 0.0, 1.0])
    } else {
        Color([1.0, 1.0, 0.0, 1.0])
    }
}

/// Where `camera` shows `target` in a window of `aspect`; `None` behind the eye.
pub(crate) fn target_marker(
    camera: &Camera,
    aspect: f32,
    target: &AimedPuppet,
) -> Option<TargetMarker> {
    let clip = camera.view_projection(aspect) * target.centre.extend(1.0);
    let Projection::Perspective { fov_y, .. } = camera.projection else {
        return None;
    };
    if clip.w <= 0.0 {
        return None;
    }
    Some(TargetMarker {
        entity: target.entity,
        at: (0.5 + 0.5 * clip.x / clip.w, 0.5 - 0.5 * clip.y / clip.w),
        diagonal: target.diagonal / (2.0 * clip.w * (fov_y * 0.5).tan()),
        color: health_color(target.health_ratio),
    })
}

/// The marker's side in HUD canvas units: the seen diagonal within 40 to 200, pulsing.
fn marker_side(diagonal_units: f32, age: f32) -> f32 {
    diagonal_units.clamp(40.0, 200.0) * (0.7 + 0.1 * (4.488 * age).sin())
}

impl HudView {
    pub(crate) fn new() -> Self {
        Self {
            hud: Hud::new(),
            effects_set: false,
            assets: None,
            frame: HudFrame::default(),
            insets: Insets::default(),
            narrow: false,
            user_scale: 1.0,
            access: AccessibilitySettings::default(),
            min_text_px: 0.0,
            ui: UiFrame::new(),
            boss: None,
            boss_invulnerable: false,
            boss_icon: None,
            boss_own_name: None,
            prompt: None,
            respawn: false,
            strings: StringTable::new(),
            game_over: false,
            game_over_hand: InHand::Keys,
            respawn_text: respawn_prompt(&StringTable::new(), "Mouse Button 1"),
            the_end: false,
            power_ups: Vec::new(),
            target: None,
            target_age: 0.0,
            way_marks: Vec::new(),
            world_bars: Vec::new(),
            way_pulse: 0.0,
            radar: None,
            netricsa: false,
            netricsa_left: 0.0,
            page: None,
            scope: None,
            scope_frame: HudFrame::default(),
            glare: None,
            boot_age: 0.0,
            was_dead: false,
        }
    }

    /// Drop the pictures and fonts, so that they are read again from the files in use now (other mods, another install).
    pub(crate) fn drop_assets(&mut self, renderer: Option<&mut Renderer>) {
        if let (Some(renderer), Some(assets)) = (renderer, self.assets.take()) {
            assets.destroy(renderer);
        }
        self.assets = None;
        self.effects_set = false;
        self.boss_icon = None;
    }

    /// A new level: forget every line, flash and shake.
    pub(crate) fn reset(&mut self) {
        self.hud.reset();
        self.boss = None;
        self.prompt = None;
        self.respawn = false;
        self.game_over = false;
        self.the_end = false;
        self.power_ups.clear();
        self.target = None;
        self.way_marks.clear();
        self.world_bars.clear();
        self.radar = None;
        self.netricsa = false;
        self.netricsa_left = 0.0;
        self.page = None;
        self.scope = None;
        self.glare = None;
        self.boot_age = 0.0;
        self.was_dead = false;
    }

    /// The player was booted again (a respawn, a continue, a restored checkpoint): the view fades in from black once
    /// more (T09-492, `ss2_game::spawn_fade`).
    pub(crate) fn restart_fade(&mut self) {
        self.boot_age = 0.0;
    }

    /// The colour that covers the window this frame, if the Serious Bomb has just gone off (T09-015k).
    pub(crate) fn set_glare(&mut self, glare: Option<[f32; 4]>) {
        self.glare = glare;
    }

    /// The sniper's scope for this frame, if the rifle is zoomed (T09-015m).
    pub(crate) fn set_scope(&mut self, scope: Option<ScopeShown>) {
        self.scope = scope;
    }

    /// Open Netricsa's page over the game with these objectives, newest first (T10-008), and what is known of the
    /// level (T10-052).
    pub(crate) fn open_netricsa(&mut self, objectives: Vec<ObjectiveLine>, level: NetricsaLevel) {
        self.page = Some(
            NetricsaPage::new(objectives)
                .with_level(level)
                .with_strings(self.strings.clone()),
        );
    }

    /// Let `dt` seconds pass on the open page (its ring turns while the world stands).
    pub(crate) fn tick_netricsa(&mut self, dt: f32) {
        if let Some(page) = &mut self.page {
            page.tick(dt);
        }
    }

    /// Put what the open page tells now on it, keeping where it is scrolled and the box chosen (T10-196, co-op).
    pub(crate) fn refresh_netricsa(
        &mut self,
        objectives: Vec<ObjectiveLine>,
        level: NetricsaLevel,
    ) {
        if let Some(page) = &mut self.page {
            page.refresh(objectives, level);
        }
    }

    /// What the open page tells of the level (tests).
    #[cfg(test)]
    pub(crate) fn netricsa_level(&self) -> Option<&NetricsaLevel> {
        self.page.as_ref().map(ss2_ui::hud::NetricsaPage::level)
    }

    /// Whether the open page is due for [`Self::refresh_netricsa`] (`every` seconds of its own clock have passed).
    pub(crate) fn netricsa_refresh_due(&mut self, every: f32) -> bool {
        self.page
            .as_mut()
            .is_some_and(|page| page.refresh_due(every))
    }

    /// Show the pad's buttons on the open page, or the keyboard's.
    pub(crate) fn set_netricsa_pad(&mut self, pad: Option<ss2_ui::hud::PadPrompts>) {
        if let Some(page) = &mut self.page {
            page.set_pad(pad);
        }
    }

    /// Name taps on the open page, not keys (T10-204).
    pub(crate) fn set_netricsa_finger(&mut self, finger: bool) {
        if let Some(page) = &mut self.page {
            page.set_finger(finger);
        }
    }

    /// Whether a tap at `at` is one on the open page's "exit".
    pub(crate) fn netricsa_exit_tapped(&self, at: ss2_ui::Vec2) -> bool {
        self.page.as_ref().is_some_and(|page| page.exit_tapped(at))
    }

    /// Switch the open page's left box between the statistics and the description.
    pub(crate) fn toggle_netricsa_left(&mut self) {
        if let Some(page) = &mut self.page {
            page.toggle_left();
        }
    }

    /// Whether the open page's left box shows the description.
    pub(crate) fn netricsa_description(&self) -> bool {
        (self.page.as_ref()).is_some_and(ss2_ui::hud::NetricsaPage::shows_description)
    }

    /// Scroll the open page's description by `lines` (negative: up).
    pub(crate) fn scroll_netricsa_description(&mut self, lines: i32) {
        if let Some(page) = &mut self.page {
            page.scroll_description(lines);
        }
    }

    /// Close Netricsa's page.
    pub(crate) fn close_netricsa(&mut self) {
        self.page = None;
    }

    /// Whether Netricsa's page is open.
    pub(crate) fn netricsa_open(&self) -> bool {
        self.page.is_some()
    }

    /// Scroll the open page by `lines` (negative: up).
    pub(crate) fn scroll_netricsa(&mut self, lines: i32) {
        if let Some(page) = &mut self.page {
            page.scroll(lines);
        }
    }

    /// The way point markers of this frame.
    pub(crate) fn set_way_marks(&mut self, marks: Vec<WayMark>, pulse: f32) {
        self.way_marks = marks;
        self.way_pulse = pulse;
    }

    /// The mini-boss bars of this frame.
    pub(crate) fn set_world_bars(&mut self, bars: Vec<WorldBar>) {
        self.world_bars = bars;
    }

    /// The radar of this frame; `None` draws none.
    pub(crate) fn set_radar(&mut self, radar: Option<RadarShown>) {
        self.radar = radar;
    }

    /// The radar of this frame.
    #[cfg(test)]
    pub(crate) fn radar(&self) -> Option<&RadarShown> {
        self.radar.as_ref()
    }

    /// What the HUD says now that a game keeps beside the simulation: the line spoken and the boss's bar (T09-875).
    #[cfg(test)]
    pub(crate) fn said_text(&self) -> String {
        // The app's own notes ("Game loaded") are not what the game said.
        format!(
            "{:?} boss {:?}",
            self.hud
                .messages
                .shown()
                .filter(|s| !s.text.starts_with("Game "))
                .map(|s| (format!("{:?}", s.talker), s.text.clone())),
            self.boss
        )
    }

    /// Whether a level script keeps Netricsa's icon up; `subtitles` is Netricsa's subtitle option, without which
    /// the icon is not shown (`ShowNetricsaIconInternal`).
    pub(crate) fn set_netricsa(&mut self, shown: bool, subtitles: bool) {
        self.netricsa = shown && subtitles;
    }

    /// Show Netricsa's icon for `seconds`: a found secret's message.
    pub(crate) fn show_netricsa_for(&mut self, seconds: f32) {
        self.netricsa_left = self.netricsa_left.max(seconds);
    }

    /// Whether the boss of [`Self::set_boss`] ignores damage this frame.
    pub(crate) fn set_boss_invulnerable(&mut self, invulnerable: bool) {
        self.boss_invulnerable = invulnerable;
    }

    /// The boss fight's health bar for this frame, if one is on.
    ///
    /// `params` is the boss character's parameter file: its `mpp_ptxBossIcon` is read once per file (T10-039).
    pub(crate) fn set_boss(
        &mut self,
        boss: Option<(String, f32)>,
        params: Option<&str>,
        vfs: Option<&dyn Vfs>,
    ) {
        self.boss = boss;
        let Some(path) = params.filter(|_| self.boss.is_some()) else {
            return;
        };
        if self.boss_icon.as_ref().is_some_and(|(p, _)| p == path) {
            return;
        }
        let icon = vfs
            .and_then(|vfs| ss2_game::rides::boss_icon(vfs, path))
            .and_then(|file| crate::hud_assets::boss_icon(Some(&file)));
        self.boss_icon = Some((path.to_string(), icon));
        self.boss_own_name = vfs.and_then(|vfs| ss2_game::rides::boss_name(vfs, path));
    }

    /// The text the boss bar writes: the script's name, else the character's own, translated; empty when there is none
    /// (T10-109).
    fn boss_text(strings: &StringTable, own: Option<&str>, given: &str) -> String {
        let tagged = if given.is_empty() {
            own.unwrap_or("")
        } else {
            given
        };
        strings.translate(tagged).into_owned()
    }

    /// The install's strings, for every text the HUD writes itself (T10-011).
    pub(crate) fn set_strings(&mut self, strings: StringTable) {
        self.strings = strings;
        self.set_hand_labels();
    }

    /// The words of the choose-left and sprint lines, in the language in force (T10-196).
    fn set_hand_labels(&mut self) {
        let say = |tagged: &str| self.strings.translate(tagged).into_owned();
        let labels = [
            say(CHOOSE_LEFT_TEXT),
            say(SPRINT_ALWAYS_TEXT[0]),
            say(SPRINT_ALWAYS_TEXT[1]),
        ];
        self.hud.set_hand_labels(&labels[0], &labels[1], &labels[2]);
    }

    /// The strings the HUD reads its texts from.
    pub(crate) fn strings(&self) -> &StringTable {
        &self.strings
    }

    /// The use key's prompt for this frame, if there is one.
    pub(crate) fn set_prompt(&mut self, prompt: Option<String>) {
        self.prompt = prompt;
    }

    /// Whether the dead player is asked to press fire, and whether the campaign's end is showing.
    pub(crate) fn set_announcements(&mut self, respawn: bool, the_end: bool, fire_key: &str) {
        self.respawn = respawn;
        if respawn {
            self.respawn_text = respawn_prompt(&self.strings, fire_key);
        }
        self.the_end = the_end;
    }

    /// Whether the "Game over" message was up last frame.
    pub(crate) fn shows_game_over(&self) -> bool {
        self.game_over
    }

    /// Whether the player who has no lives left reads "Game over" (T10-044), and with what in the hands.
    pub(crate) fn set_game_over(&mut self, on: bool, hand: InHand) {
        self.game_over = on;
        self.game_over_hand = hand;
    }

    /// The active power-ups of this frame.
    pub(crate) fn set_power_ups(&mut self, shown: Vec<PowerUpShown>) {
        self.power_ups = shown;
    }

    /// The aimed enemy's marker for this frame, if there is one.
    pub(crate) fn set_target(&mut self, target: Option<TargetMarker>) {
        if target.map(|t| t.entity) != self.target.map(|t| t.entity) {
            self.target_age = 0.0;
        }
        self.target = target;
    }

    /// A script made someone say a line.
    pub(crate) fn say(&mut self, talker: Talker, text: &str, stay: f32) {
        let text = crate::strings::script_line(&self.strings, text);
        self.hud.messages.say(talker, &text, stay);
    }

    /// The sound is held (the window lost its focus) or goes on: the conversation waits with it (T10-196, `Hud::hold_lines`).
    pub(crate) fn hold_lines(&mut self, held: bool) {
        self.hud.hold_lines(held);
    }

    /// A screen covers a game that goes on (co-op, T10-196): see `Hud::under_a_screen`.
    pub(crate) fn under_a_screen(&mut self, dt: f32) {
        self.hud.under_a_screen(dt);
    }

    /// A short line of the app's own (a game loaded, one that could not be saved): at once and in a place of its own, so it
    /// does not wait behind a conversation nor push the script's lines out of their queue (T10-196).
    pub(crate) fn note(&mut self, text: &str, stay: f32) {
        self.hud.note(text, stay);
    }

    /// A script cleared the conversation: the line on show and the ones waiting go.
    pub(crate) fn clear_conversation(&mut self) {
        self.hud.messages.clear();
    }

    /// Whether a line is on show (T09-913, for tests).
    #[cfg(test)]
    pub(crate) fn has_a_line(&self) -> bool {
        self.hud.messages.shown().is_some()
            || self.hud.messages.waiting() > 0
            || self.hud.shown_note().is_some()
    }

    /// The player picked something up.
    /// `full` says the player can take no more of it now (T09-491): the line then reads the name and "full" in place of
    /// the amount, and nothing at all for an item that has no amount.
    pub(crate) fn picked(&mut self, effect: &ItemEffect, full: bool) {
        if let Some((name, amount)) = pickup_label(&self.strings, effect) {
            if !full {
                self.hud.pickup.picked(&name, amount);
            } else if amount > 0 {
                let word = self.strings.translate(PICKED_ITEM_FULL).into_owned();
                self.hud.pickup.full(&name, &word);
            }
        }
    }

    /// The player chooses the left hand's weapon, or no longer does.
    pub(crate) fn set_choosing_left(&mut self, choosing: bool) {
        self.hud.set_choosing_left(choosing);
    }

    /// T09-892: the sprint switch was set.
    pub(crate) fn sprint_always(&mut self, on: bool) {
        self.hud.sprint_always(on);
    }

    /// The player got another life, picked up or earned by score (T10-099): "EXTRA LIFE!".
    pub(crate) fn extra_life(&mut self, by_score: bool) {
        let text = self.strings.translate(EXTRA_LIFE_MESSAGE).into_owned();
        self.hud.extra_life(&text, by_score);
    }

    /// The game was saved: "Saving..." for a second (`CSavingHudElement`, `ETRSSavingHudElement.Saving`).
    pub(crate) fn saving(&mut self) {
        let text = self.strings.translate(SAVING_MESSAGE).into_owned();
        self.hud.saving(&text);
    }

    /// Put `amount` of `name` on the pickup line, as a pickup does (a screenshot's sample item).
    pub(crate) fn show_pickup(&mut self, name: &str, amount: i64) {
        self.hud.pickup.picked(name, amount);
    }

    /// The player was hurt: `amount` points from the direction `towards_source` in the player's own frame
    /// (`x` right, `y` up, `z` ahead), or from none.
    pub(crate) fn hit(&mut self, amount: f32, towards_source: Option<[f32; 3]>) {
        let edge: Edge = edge_for(towards_source);
        self.hud.damage.hit(edge, amount);
    }

    /// The accessibility options the HUD follows: flashes, subtitles, text size, contrast and status colours.
    pub(crate) fn set_accessibility(&mut self, access: &AccessibilitySettings) {
        self.access = *access;
        self.set_reduce_flashing(access.flash_strength(), access.reduce_flashing);
        self.set_subtitle_style(access.subtitle_style([1.0; 3]));
        self.hud.set_status_palette(status_palette(access));
    }

    /// The reduce-flashing option: how strong the damage flashes are, 0 to 1, and whether only a few a second start.
    pub(crate) fn set_reduce_flashing(&mut self, strength: f32, limit: bool) {
        self.hud.damage.set_strength(strength);
        self.hud.damage.set_limit(limit);
    }

    /// The player's subtitle size and box for the conversation lines (T06-012b).
    pub(crate) fn set_subtitle_style(&mut self, style: ss2_ui::accessibility::SubtitleStyle) {
        self.hud.set_subtitle_style(style);
    }

    /// Advance the HUD by `dt` seconds with this frame's values.
    pub(crate) fn update(&mut self, dt: f32, state: &HudState) {
        // T04-031b: a player back from the dead comes out of black with no old flashes, however he was respawned (a
        // co-op respawn in place puts no chapter back, and a client only sees his health return).
        let dead = state.health <= 0.0;
        if self.was_dead && !dead {
            self.restart_fade();
            self.hud.player_booted();
        }
        if dead && !self.was_dead {
            self.hud.player_died();
            self.netricsa_left = 0.0;
        }
        self.was_dead = dead;
        self.hud.update(dt, state);
        self.boot_age += dt;
        self.target_age += dt;
        self.netricsa_left = (self.netricsa_left - dt).max(0.0);
    }

    /// Read the HUD's pictures now, behind the loading screen, not in the first picture that shows them.
    pub(crate) fn preload(&mut self, renderer: &mut Renderer, vfs: &dyn Vfs) {
        self.assets
            .get_or_insert_with(|| HudAssets::load(renderer, vfs));
    }

    /// The side of a ride's sight, a share of the window's height, with something `distance` metres away under it (T10-218).
    pub(crate) fn ride_sight_size(&self, distance: Option<f32>) -> f32 {
        self.assets
            .as_ref()
            .and_then(|a| a.ride_sight.as_ref())
            .map_or(DEFAULT_CROSSHAIR_SIZE, |s| s.size_share(distance))
    }

    /// Lay the HUD out for a window of `window` pixels and fill [`HudView::frame`]; `renderer` and `vfs` are what
    /// the assets load from the first time (and a crosshair the first time it is wanted). With no renderer the
    /// frame stays empty.
    pub(crate) fn build(
        &mut self,
        renderer: Option<&mut Renderer>,
        vfs: Option<&dyn Vfs>,
        window: (u32, u32),
        state: &HudState,
    ) {
        self.frame.clear();
        self.ui.clear();
        let (Some(renderer), Some(vfs)) = (renderer, vfs) else {
            return;
        };
        let assets = self
            .assets
            .get_or_insert_with(|| HudAssets::load(renderer, vfs));
        if !self.effects_set {
            self.effects_set = true;
            self.hud.set_effects(assets.text_effects.clone());
        }
        // T10-196: a chosen crosshair with no picture is drawn as the default one, or as a plain cross, not left out.
        let fallback;
        let state = match state.crosshair {
            Some(c) if state.visible => {
                let usable = assets.usable_crosshair(renderer, vfs, c.index);
                if usable == Some(c.index) {
                    state
                } else {
                    let mut changed = state.clone();
                    if let (Some(shown), Some(index)) = (&mut changed.crosshair, usable) {
                        shown.index = index;
                    }
                    fallback = changed;
                    &fallback
                }
            }
            _ => state,
        };
        let size_of = |image| assets.image_size(image);
        let res = assets.resources(&size_of);
        // T03-008: the HUD lies inside the window less the strips a notch or rounded corners cover.
        let metrics = HudMetrics::within(
            window.0,
            window.1,
            self.insets,
            if self.narrow {
                ss2_ui::hud::NARROW_ASPECT
            } else {
                ss2_ui::hud::MAX_ASPECT
            },
        )
        .map(|m| {
            m.with_user_scale(self.user_scale)
                .with_text_scale(self.access.text_scale)
                .with_min_text(self.min_text_px)
        });
        if let Some(m) = &metrics {
            // T10-162: the boss's bar and the power-ups stack with the state's own elements.
            let name = self
                .boss
                .as_ref()
                .map(|(n, _)| Self::boss_text(&self.strings, self.boss_own_name.as_deref(), n));
            let extras = StackExtras {
                boss: self
                    .boss
                    .as_ref()
                    .zip(name.as_deref())
                    .map(|((_, r), name)| BossShown {
                        name,
                        ratio: *r,
                        icon: self.boss_icon.as_ref().and_then(|(_, icon)| *icon),
                        flash: self.hud.boss_flash(self.boss_invulnerable),
                    }),
                power_ups: &self.power_ups,
            };
            self.hud
                .draw_in_with(m, state, &extras, &res, &mut self.frame);
        }
        if state.visible
            && let Some(m) = &metrics
        {
            for bar in &self.world_bars {
                world_bar(&mut self.frame, m, bar, status_palette(&self.access));
            }
            if let Some(radar) = &self.radar {
                ss2_ui::hud::radar::radar(m, &res, &mut self.frame, radar);
            }
            for mark in &self.way_marks {
                way_mark(&mut self.frame, m, &res, mark, self.way_pulse);
            }
        }
        if state.on_camera
            && !state.visible
            && let Some(m) = &metrics
        {
            overlays::power_ups_on_camera(m, &res, &mut self.frame, &self.power_ups);
        }
        // The use key's prompt, or over a cutscene's shot the one that says how to skip it (T10-021).
        if (state.visible || state.on_camera)
            && let (Some(m), Some(prompt)) = (&metrics, &self.prompt)
        {
            overlays::action_prompt(m, &res, &mut self.frame, prompt);
        }
        // T09-582: the icon is one of the elements drawn over a cutscene camera's shot too.
        if (state.visible || state.on_camera)
            && let Some(m) = &metrics
            && !self.was_dead
            && (self.netricsa || self.netricsa_left > 0.0)
            && let Some((w, h)) = assets.image_size(HudImage::NetricsaIcon)
        {
            // `CNetricsaIconHudElementParams`: its corner at (25, 270), a quarter of the picture's size.
            let rect = m.rect(25.0, 270.0, w as f32 * 0.25, h as f32 * 0.25);
            self.frame
                .image(HudImage::NetricsaIcon, rect, Color([1.0; 4]));
        }
        if state.visible
            && let Some(t) = self.target
            && assets.image_size(HudImage::AutoAimTarget).is_some()
            && let Some(m) = &metrics
        {
            let diagonal = t.diagonal * m.window.1 / m.scale;
            let side = m.len(marker_side(diagonal, self.target_age));
            let rect = Rect {
                x: t.at.0 * m.window.0 - side / 2.0,
                y: t.at.1 * m.window.1 - side / 2.0,
                w: side,
                h: side,
            };
            let color = status_color(t.color, status_palette(&self.access));
            self.frame.image(HudImage::AutoAimTarget, rect, color);
        }
        if let (Some(page), Some(m)) = (&mut self.page, &metrics) {
            page.draw(m, &res, &mut self.frame);
        }
        // Shown whatever the view is: the player is dead, or the campaign over.
        if let Some(m) = &metrics {
            if self.respawn {
                overlays::respawn_prompt(m, &res, &mut self.frame, &self.respawn_text);
            }
            if self.game_over {
                let hint = game_over_hint(&self.strings, self.game_over_hand);
                overlays::game_over(
                    m,
                    &res,
                    &mut self.frame,
                    &self.strings.translate(GAME_OVER),
                    &hint,
                );
            }
            if self.the_end {
                overlays::the_end(m, &res, &mut self.frame, &self.strings.translate(THE_END));
            }
        }
        // T10-010b: before the glare and the fade, which cover the view and are no boxes.
        if self.access.high_contrast {
            high_contrast::frame(&mut self.frame);
        }
        // T09-015m: the scope is part of the weapon's drawing, so it lies under the HUD's elements.
        self.scope_frame.clear();
        if state.visible
            && let (Some(scope), Some(m)) = (&self.scope, &metrics)
        {
            let palette = status_palette(&self.access);
            let scope = ScopeShown {
                aimed_color: scope.aimed_color.map(|c| status_color(c, palette)),
                ..scope.clone()
            };
            scope::sniper_scope(m, &res, &mut self.scope_frame, &scope);
            self.frame
                .cmds
                .splice(0..0, self.scope_frame.cmds.drain(..));
        }
        // T09-015k: the Serious Bomb's white-out is a fading of the view, so the HUD is drawn over it.
        if let Some(rgba) = self.glare {
            let cover = HudCmd::Quad {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    w: window.0 as f32,
                    h: window.1 as f32,
                },
                color: Color(soft_glare(rgba, self.access.flash_strength())),
            };
            self.frame.cmds.insert(0, cover);
        }
        // T09-492: the fade from black after a boot of the player is drawn last, over the HUD, as the original's is.
        if let Some(rgba) = ss2_game::spawn_fade::color_at(self.boot_age) {
            self.frame.cmds.push(HudCmd::Quad {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    w: window.0 as f32,
                    h: window.1 as f32,
                },
                color: Color(rgba),
            });
        }
        if let Some(canvas) = crate::window_canvas(window.0, window.1) {
            assets.fill_frame(&self.frame, &canvas, &mut self.ui);
        }
    }

    /// Draw `overlay` (window pixels: the touch controls, T03-009) over this frame's HUD, after [`HudView::build`], with the
    /// pictures `image_of` knows.
    pub(crate) fn add_overlay(
        &mut self,
        overlay: &HudFrame,
        window: (u32, u32),
        image_of: &dyn Fn(HudImage) -> Option<ImageHandle>,
    ) {
        if let Some(canvas) = crate::window_canvas(window.0, window.1) {
            ss2_render::push_hud_frame(overlay, &canvas, image_of, &mut self.ui);
        }
    }

    /// Keep the HUD out of the window's edges, `insets` deep, from the next [`HudView::build`] on.
    pub(crate) fn set_insets(&mut self, insets: Insets) {
        self.insets = insets;
    }

    /// The display's system scale factor, which sets the smallest text (T10-057b).
    pub(crate) fn set_system_scale(&mut self, scale: f32) {
        self.min_text_px = ss2_ui::scale::min_text_px(scale);
    }

    /// The player's UI size (T10-080), from the next [`HudView::build`] on.
    pub(crate) fn set_user_scale(&mut self, scale: f32) {
        self.user_scale = scale;
    }

    /// Whether the HUD keeps to the 16:9 middle of a wider window (T10-057) instead of spreading to 21:9.
    pub(crate) fn set_narrow(&mut self, narrow: bool) {
        self.narrow = narrow;
    }

    /// The renderer's commands for this frame (empty when the HUD is hidden).
    pub(crate) fn frame(&self) -> &UiFrame {
        &self.ui
    }
}

/// What a dead player waiting to come back reads (`ETRSGamePlayerRespawn`). The original's text says "fire" where the
/// key goes; here that word is replaced by the key the player bound. **Stand-in:** the original shows the word itself.
/// A line of ours in another language (T10-195) has `{key}` where the key goes.
pub(crate) fn respawn_prompt(strings: &StringTable, fire: &str) -> String {
    put_key(&strings.translate(RESPAWN_PROMPT), fire, "fire")
}

/// `text` with the key named `key` where it is meant to stand: at `{key}` (a line of ours in German or Russian, whose word order is not the
/// English one), else in place of the first `word` of the English text.
fn put_key(text: &str, key: &str, word: &str) -> String {
    if text.contains("{key}") {
        text.replace("{key}", key)
    } else {
        text.replacen(word, key, 1)
    }
}
/// The respawn prompt as the original's own string (`ETRSGamePlayerRespawn`).
pub(crate) const RESPAWN_PROMPT: &str = "ETRSGamePlayerRespawn=Press fire to respawn";
/// What the pickup line says in place of the amount when the player can take no more of the item
/// (`ETRSHudElement.PickedItem.MaxLimit`).
pub(crate) const PICKED_ITEM_FULL: &str = "ETRSHudElement.PickedItem.MaxLimit=full";
/// What is written while the left hand's weapon is chosen, and when the sprint switch is set, off and on (T10-196: they have keys of our
/// own, with a line in German and in Russian).
pub(crate) const CHOOSE_LEFT_TEXT: &str = "SS2RSHud.ChooseLeft=Choose left weapon";
pub(crate) const SPRINT_ALWAYS_TEXT: [&str; 2] = [
    "SS2RSHud.SprintOff=Sprint always: OFF",
    "SS2RSHud.SprintOn=Sprint always: ON",
];
/// The text of the saving element (`ETRSSavingHudElement.Saving`).
pub(crate) const SAVING_MESSAGE: &str = "ETRSSavingHudElement.Saving=Saving...";

/// The line the extra life shows when it is picked up (`ETRSExtraLifeHudElement.Message`).
pub(crate) const EXTRA_LIFE_MESSAGE: &str = "ETRSExtraLifeHudElement.Message=EXTRA LIFE!";
/// What the player with no lives left reads (`ETRSGameGameOver`) and the line under it (`ETRSGameOver.PressEsc`), as strings of the original's own form.
pub(crate) const GAME_OVER: &str = "ETRSGameGameOver=Game over";
pub(crate) const GAME_OVER_HINT: &str = "ETRSGameOver.PressEsc=Please press 'Esc'";

/// The line under "Game over", which names the key that goes on, the pad's button or the one on the screen.
fn game_over_hint(strings: &StringTable, hand: InHand) -> String {
    let hint = strings.translate(GAME_OVER_HINT);
    match hand {
        InHand::Keys => put_key(&hint, "Esc", "Esc"),
        InHand::Pad => put_key(&hint, &ss2_ui::pad_words::shown("Start"), "Esc"),
        InHand::Finger => put_key(&hint, &ss2_ui::key_words::word("PAUSE"), "Esc"),
    }
}

/// T09-020g: what shows while the campaign's end sequence runs.
pub(crate) const THE_END: &str = "SS2RSHUD.TheEnd=THE END";

/// The prompt over a ride the player can get into (`ETRSObjectActionMessage.UseButtonToEnter`, `docs/re/puppet-carry-rides.md` 1.2), the use command
/// being whatever key the player bound.
pub(crate) fn ride_prompt(strings: &StringTable, use_key: &str) -> String {
    strings.translate_with(
        "ETRSObjectActionMessage.UseButtonToEnter=Press {plcmdUse} to enter",
        &[("plcmdUse", use_key)],
    )
}
/// The prompt over a ride that is tilted too far to get into (`ETRSObjectActionMessage.UseButtonToFix`, T09-245).
pub(crate) fn fix_prompt(strings: &StringTable, use_key: &str) -> String {
    strings.translate_with(
        "ETRSObjectActionMessage.UseButtonToFix=Press {plcmdUse} to fix",
        &[("plcmdUse", use_key)],
    )
}
/// The prompt over a prop the player can take (`ETRSObjectActionMessage.UseButtonToTake`).
pub(crate) fn take_prompt(strings: &StringTable, use_key: &str) -> String {
    strings.translate_with(
        "ETRSObjectActionMessage.UseButtonToTake=Press {plcmdUse} to take",
        &[("plcmdUse", use_key)],
    )
}
/// The prompt over anything else the player can use (`ETRSObjectActionMessage.UseButtonToUse`: a switch, a door that
/// can be used, a person).
pub(crate) fn use_prompt(strings: &StringTable, use_key: &str) -> String {
    strings.translate_with(
        "ETRSObjectActionMessage.UseButtonToUse=Press {plcmdUse} to use",
        &[("plcmdUse", use_key)],
    )
}
/// The prompt over a cutscene (T10-021): the original has none, so the text is ours; a mod or a translation can
/// give `ETRSCutscene.PressToSkip`.
pub(crate) fn skip_prompt(strings: &StringTable, fire_key: &str) -> String {
    strings.translate_with(
        "ETRSCutscene.PressToSkip=Press {plcmdFire} to skip",
        &[("plcmdFire", fire_key)],
    )
}
/// The same for a finger, whose first tap asked for it (T03-112).
pub(crate) fn tap_to_skip_prompt(strings: &StringTable) -> String {
    strings
        .translate("SS2RSCutscene.TapToSkip=Tap again to skip")
        .into_owned()
}
fn votes(strings: &StringTable, text: &str, have: u8, need: u8, key: &str) -> String {
    let (have, need) = (have.to_string(), need.to_string());
    let holes = [
        ("have", have.as_str()),
        ("need", need.as_str()),
        ("plcmdFire", key),
    ];
    strings.translate_with(text, &holes)
}
/// T08-171: the line of a movie the whole team watches: how many want to skip it (`mine`: this player does), or that
/// his is over (`through`) and he waits. `None` while there is nothing to say.
pub(crate) fn team_note(
    strings: &StringTable,
    have: u8,
    need: u8,
    mine: bool,
    through: bool,
) -> Option<String> {
    let text = match (have, mine) {
        (0, _) if through => "SS2RSCutscene.WaitForTeam=Waiting for the other players...",
        (0, _) => return None,
        (_, true) => "SS2RSCutscene.Votes=Skip the movie: {have} of {need} votes",
        (_, false) => {
            "SS2RSCutscene.VotesAgree=Skip the movie: {have} of {need} votes. Space, a click or a tap is yours"
        }
    };
    Some(votes(strings, text, have, need, ""))
}
/// T08-171: over a scene that some of the players want to skip.
pub(crate) fn scene_votes(
    strings: &StringTable,
    have: u8,
    need: u8,
    fire_key: Option<&str>,
) -> String {
    let text = if fire_key.is_some() {
        "SS2RSCutscene.SceneVotes=Skip: {have} of {need} votes. Press {plcmdFire} to agree"
    } else {
        "SS2RSCutscene.SceneVotesTap=Skip: {have} of {need} votes. Tap twice to agree"
    };
    votes(strings, text, have, need, fire_key.unwrap_or_default())
}
/// The prompt over a locked door (`ETRSObjectActionMessage.TheDoorIsLocked`).
pub(crate) fn door_locked_prompt(strings: &StringTable) -> String {
    strings
        .translate("ETRSObjectActionMessage.TheDoorIsLocked=The door is locked")
        .into_owned()
}

/// A way point marker: the picture grows and comes in once a second, the distance stays written in its middle (T10-154).
fn way_mark(
    frame: &mut HudFrame,
    m: &HudMetrics,
    res: &HudResources<'_>,
    mark: &WayMark,
    pulse: f32,
) {
    let centre = Vec2 {
        x: mark.at.0 * m.window.0,
        y: mark.at.1 * m.window.1,
    };
    let side = WAY_MARK_PIXELS * pulse;
    let [r, g, b, a] = mark.color.0;
    // From a clear white at the start of a pulse to the marker's own colour at its top.
    let towards = |c: f32| 1.0 + (c - 1.0) * pulse;
    let rect = Rect {
        x: centre.x - side / 2.0,
        y: centre.y - side / 2.0,
        w: side,
        h: side,
    };
    let tint = Color([towards(r), towards(g), towards(b), a * pulse]);
    frame.image(HudImage::WayPoint, rect, tint);
    overlays::distance(m, res, frame, i64::from(mark.metres), centre, mark.color);
}

/// The game's weapon list as the HUD draws it; `vertical` is the profile option "weapons list" set to `VERTICAL`
/// (T09-186), which lists the owned weapons in one column, strongest first.
pub(crate) fn weapon_list(selection: &WeaponSelection, vertical: bool) -> WeaponListShown {
    let listed = |w: &ss2_game::weapon_slots::SlotWeapon| ListedWeapon {
        weapon: w.weapon as u8,
        usable: w.usable,
        ammo: w.ammo,
    };
    let vertical = vertical.then(|| {
        let mut owned: Vec<_> = selection.slots.iter().flatten().flatten().collect();
        owned.sort_by_key(|w| std::cmp::Reverse(strength_rank(w.weapon)));
        let mut rows = [None; VERTICAL_ROWS];
        for (row, w) in rows.iter_mut().zip(owned) {
            *row = Some(listed(w));
        }
        rows
    });
    WeaponListShown {
        columns: selection
            .slots
            .map(|slot| slot.map(|entry| entry.as_ref().map(listed))),
        selected: selection.selected as u8,
        pressed: selection.pressed,
        vertical,
    }
}

/// The active power-ups (`PlaySession::active_power_ups`) as the HUD's elements (single player durations).
pub(crate) fn power_ups(active: &[(PowerUpIndex, f32)]) -> Vec<PowerUpShown> {
    active
        .iter()
        .map(|&(index, left)| PowerUpShown {
            index: index as u8,
            left,
            duration: duration_seconds(index, false),
        })
        .collect()
}

/// The icon of an ammunition kind.
pub(crate) fn ammo_icon(kind: AmmoKind) -> AmmoIcon {
    match kind {
        AmmoKind::Bullets => AmmoIcon::Bullets,
        AmmoKind::Shells => AmmoIcon::Shells,
        AmmoKind::Rockets => AmmoIcon::Rockets,
        AmmoKind::Grenades => AmmoIcon::Grenades,
        AmmoKind::Plasma => AmmoIcon::Plasma,
        AmmoKind::Klodovik => AmmoIcon::Klodovik,
        AmmoKind::CannonBalls => AmmoIcon::CannonBalls,
        AmmoKind::SeriousBombs => AmmoIcon::SeriousBomb,
        AmmoKind::SniperBullets => AmmoIcon::SniperBullets,
        AmmoKind::Napalm => AmmoIcon::Napalm,
        AmmoKind::HandGrenades => AmmoIcon::HandGrenades,
    }
}

/// The name and amount the "picked up" line shows for an effect (a treasure shows its money, T09-491). The names of health, armour, ammunition, the ammunition pack, a weapon and the extra life are the
/// original's own strings (`ETRS<Item>Item.Name`, `ETRSExtraLifeHudElement.Message`, T10-011 and T10-085). A power-up, a
/// key and a repair item have no name in the original, and an item without a name writes no line (T09-321).
pub(crate) fn pickup_label(strings: &StringTable, effect: &ItemEffect) -> Option<(String, i64)> {
    Some(match effect {
        ItemEffect::Health { amount, .. } => (
            strings.translate("ETRSHealthItem.Name=Health").into_owned(),
            amount.round() as i64,
        ),
        ItemEffect::Armor { amount, .. } => (
            strings.translate("ETRSArmorItem.Name=Armor").into_owned(),
            amount.round() as i64,
        ),
        ItemEffect::Treasure { score } => (
            strings
                .translate("ETRSTreasureItem.Name=Treasure")
                .into_owned(),
            i64::from(*score),
        ),
        // T10-099: a life has its own message ([`HudView::extra_life`]), not a pickup line.
        ItemEffect::Life
        | ItemEffect::PowerUp(_)
        | ItemEffect::Key
        | ItemEffect::Repair { .. }
        | ItemEffect::ComboWeapons { .. } => {
            return None;
        }
        ItemEffect::Ammo { kind, amount } => (
            strings.translate(ammo_name(*kind)).into_owned(),
            i64::from(*amount),
        ),
        ItemEffect::Weapon { index, .. } => (weapon_name(strings, *index), 0),
        ItemEffect::AmmoPack { .. } => (
            strings
                .translate("ETRSAmmoPackItem.Name=Ammo pack")
                .into_owned(),
            0,
        ),
    })
}

/// The item name of a weapon by its index: the `ETRS<Weapon>Item.Name` of the weapon's item class (the indices of
/// `ss2_game::weapon_data::WEAPON_STEMS`, and the combo weapons at 14). **Stand-in:** any other index reads "Weapon".
fn weapon_name(strings: &StringTable, index: u16) -> String {
    let tagged = match index {
        0 => "ETRSCircularSawItem.Name=circular saw",
        1 => "ETRSZapGunItem.Name=Zap gun",
        2 => "ETRSAutoShotgunItem.Name=Auto shotgun",
        3 => "ETRSDoubleShotgunItem.Name=Double shotgun",
        4 => "ETRSUziItem.Name=Uzi",
        5 => "ETRSMiniGunItem.Name=Minigun",
        6 => "ETRSRocketLauncherItem.Name=Rocket launcher",
        7 => "ETRSGrenadeLauncherItem.Name=Grenade launcher",
        8 => "ETRSPlasmaRifleItem.Name=Plasma rifle",
        9 => "ETRSKlodovikItem.Name=Klodovik",
        10 => "ETRSCannonItem.Name=Cannon",
        11 => "ETRSSeriousBombItem.Name=Serious bombs",
        12 => "ETRSColtItem.Name=Colt",
        13 => "ETRSSniperItem.Name=Sniper",
        14 => "ETRSComboWeaponsItem.Name=Combo weapons",
        15 => "ETRSBeamGunItem.Name=Beam gun",
        _ => return "Weapon".to_owned(),
    };
    strings.translate(tagged).into_owned()
}

/// The item name of an ammunition kind, as the original's own string (`ETRS<Item>Item.Name`).
fn ammo_name(kind: AmmoKind) -> &'static str {
    match kind {
        AmmoKind::Bullets => "ETRSBulletsItem.Name=Bullets",
        AmmoKind::Shells => "ETRSShellsItem.Name=Shells",
        AmmoKind::Rockets => "ETRSRocketsItem.Name=Rockets",
        AmmoKind::Grenades => "ETRSGrenadesItem.Name=Grenades",
        AmmoKind::Plasma => "ETRSPlasmaItem.Name=Plasma",
        AmmoKind::Klodovik => "ETRSKlodovikItem.Name=Klodovik",
        AmmoKind::CannonBalls => "ETRSCannonBallsItem.Name=Cannon balls",
        AmmoKind::SeriousBombs => "ETRSSeriousBombItem.Name=Serious bombs",
        AmmoKind::SniperBullets => "ETRSSniperBulletsItem.Name=Sniper bullets",
        AmmoKind::Napalm => "ETRSNapalmItem.Name=Napalm",
        AmmoKind::HandGrenades => "ETRSHandGrenadesItem.Name=Hand grenades",
    }
}

/// Whether a script's line is written and whether it is heard: a player who is not alive gets neither
/// (`SayNetricsaInternal` and its two siblings), else the options of its speaker decide.
pub(crate) fn line_reaches(alive: bool, subtitles: bool, voice: bool) -> (bool, bool) {
    (alive && subtitles, alive && voice)
}

/// The ammunition the left hand's element shows: the left weapon's kind when it is another than the right's,
/// also when the right weapon (the Colt) has none (`CAmmoHudElement::PrepareRenderingParameters`).
pub(crate) fn left_ammo_kind(right: Option<AmmoKind>, left: Option<AmmoKind>) -> Option<AmmoKind> {
    left.filter(|&kind| Some(kind) != right)
}

/// A speaker of `ss2_game` as the HUD's talker.
pub(crate) fn talker_of(speaker: ss2_game::entities::Speaker) -> Talker {
    match speaker {
        ss2_game::entities::Speaker::Netricsa => Talker::Netricsa,
        ss2_game::entities::Speaker::Player => Talker::Player,
        ss2_game::entities::Speaker::Puppet => Talker::Puppet,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_format_ep::ParamValue;
    use ss2_format_rsc::ResourceDatabase;
    use ss2_vfs::VfsPath;

    fn pair(value: &ParamValue) -> Option<(f32, f32)> {
        let o = value.as_object()?;
        Some((o.find("1")?.as_f64()? as f32, o.find("2")?.as_f64()? as f32))
    }

    #[test]
    fn a_mini_boss_bar_looks_smaller_the_farther_it_is() {
        let camera = Camera::default();
        let at = |metres: f32| {
            let bar = MiniBossBar {
                entity: ss2_game::entities::player_entity_id(0),
                centre: camera.position + camera.forward() * metres,
                width: 2.0,
                cull: 1000.0,
                ratio: 0.5,
            };
            world_bars(&camera, 1.5, &[bar])
        };
        let (near, far) = (at(10.0), at(40.0));
        assert!((near[0].width / far[0].width - 4.0).abs() < 1e-3);
        assert!((near[0].at.0 - 0.5).abs() < 1e-3 && near[0].ratio == 0.5);
        assert!(at(-10.0).is_empty(), "behind the viewer");
    }

    #[test]
    fn the_pickup_line_names_the_item_and_its_amount_or_says_full() {
        let mut view = HudView::new();
        let health = ItemEffect::Health {
            amount: 25.0,
            fills_above_half: false,
        };
        view.picked(&health, false);
        assert_eq!(view.hud.pickup.shown().map(|(t, _)| t), Some("Health 25"));
        // The player can take no more of it: the name and the word, no amount.
        view.picked(&health, true);
        assert_eq!(view.hud.pickup.shown().map(|(t, _)| t), Some("Health full"));
        // A treasure is named and shows its money (T09-491).
        let mut view = HudView::new();
        view.picked(&ItemEffect::Treasure { score: 1_000 }, false);
        assert_eq!(
            view.hud.pickup.shown().map(|(t, _)| t),
            Some("Treasure 1000")
        );
        // What has no name in the original writes no line (T09-321).
        for unnamed in [
            ItemEffect::Key,
            ItemEffect::PowerUp(PowerUpIndex::Speed),
            ItemEffect::Repair { amount: 250.0 },
        ] {
            let mut view = HudView::new();
            view.picked(&unnamed, false);
            assert_eq!(view.hud.pickup.shown(), None, "{unnamed:?}");
        }
    }

    #[test]
    fn the_view_comes_out_of_black_after_every_boot_of_the_player() {
        let mut view = HudView::new();
        assert_eq!(view.boot_age, 0.0, "a level starts from black");
        view.update(1.0, &HudState::default());
        assert!(ss2_game::spawn_fade::color_at(view.boot_age).is_none());
        view.restart_fade();
        assert!(ss2_game::spawn_fade::color_at(view.boot_age).is_some());
        view.reset();
        assert_eq!(view.boot_age, 0.0);
    }

    #[test]
    fn a_respawn_fades_from_black_and_forgets_the_damage_flashes() {
        let alive = HudState {
            health: 100.0,
            ..HudState::default()
        };
        let dead = HudState {
            health: 0.0,
            ..HudState::default()
        };
        let mut view = HudView::new();
        view.update(1.0, &alive);
        view.hit(30.0, None);
        view.update(0.1, &alive);
        assert!(view.hud.damage.any(), "being hurt is no respawn");
        assert!(ss2_game::spawn_fade::color_at(view.boot_age).is_none());
        view.hit(100.0, None);
        view.update(0.1, &dead);
        assert!(ss2_game::spawn_fade::color_at(view.boot_age).is_none());
        view.update(0.1, &alive);
        assert!(ss2_game::spawn_fade::color_at(view.boot_age).is_some());
        assert!(!view.hud.damage.any());
        // A new level does not remember a death in the one before.
        view.update(0.1, &dead);
        view.reset();
        view.hit(5.0, None);
        view.update(0.1, &alive);
        assert!(view.hud.damage.any());
    }

    /// T10-160: the dead are told nothing, and what was on the screen for them is gone when they are back.
    #[test]
    fn a_dead_player_hears_no_lines_and_returns_to_an_empty_screen() {
        assert_eq!(line_reaches(true, true, false), (true, false));
        assert_eq!(line_reaches(false, true, true), (false, false));
        let alive = HudState::default();
        let dead = HudState {
            health: 0.0,
            ..HudState::default()
        };
        let mut view = HudView::new();
        view.say(Talker::Netricsa, "Watch the plane", 30.0);
        view.picked(&ItemEffect::Treasure { score: 10 }, false);
        view.update(0.1, &alive);
        assert!(view.hud.messages.shown().is_some());
        view.update(0.1, &dead);
        assert!(view.hud.messages.shown().is_none());
        view.update(0.1, &alive);
        assert!(view.hud.pickup.shown().is_none());
    }

    #[test]
    fn the_left_hand_shows_its_ammunition_beside_a_weapon_without_any() {
        let bullets = Some(AmmoKind::Bullets);
        assert_eq!(left_ammo_kind(None, bullets), bullets);
        assert_eq!(left_ammo_kind(Some(AmmoKind::Shells), bullets), bullets);
        assert_eq!(left_ammo_kind(bullets, bullets), None);
        assert_eq!(left_ammo_kind(bullets, None), None);
    }

    #[test]
    fn netricsas_icon_goes_with_her_subtitles() {
        let mut view = HudView::new();
        view.set_netricsa(true, false);
        assert!(!view.netricsa);
        view.set_netricsa(true, true);
        assert!(view.netricsa);
    }

    #[test]
    fn the_prompts_name_the_bound_keys() {
        use crate::controls::{FIRE, KeyMap, USE};
        assert_eq!(ride_prompt(&StringTable::new(), "F"), "Press F to enter");
        assert_eq!(skip_prompt(&StringTable::new(), "RT"), "Press RT to skip");
        assert_eq!(
            take_prompt(&StringTable::new(), "Enter"),
            "Press Enter to take"
        );
        let mut german = StringTable::new();
        german.add_table("ObjectActionMessage.UseButtonToTake=Mit {plcmdUse} nehmen\n");
        assert_eq!(take_prompt(&german, "E"), "Mit E nehmen");
        assert_eq!(door_locked_prompt(&german), "The door is locked");
        let standard = KeyMap::standard();
        assert_eq!(standard.first_name(USE, "?"), "E");
        assert_eq!(
            respawn_prompt(&StringTable::new(), &standard.first_name(FIRE, "?")),
            "Press Mouse Button 1 to respawn"
        );
        let mut hud = HudView::new();
        hud.set_announcements(true, false, "Space");
        assert_eq!(hud.respawn_text, "Press Space to respawn");
        let mut german = StringTable::new();
        german.add_table("GamePlayerRespawn=Drücke fire zum Wiederbeleben\n");
        assert_eq!(
            respawn_prompt(&german, "Space"),
            "Drücke Space zum Wiederbeleben"
        );
    }

    /// T10-195: our own lines for the two prompts put the key where their word order wants it (`{key}`), whatever key the player bound.
    #[test]
    fn the_prompts_of_ours_in_german_and_russian_name_the_key_of_the_player() {
        for folder in ["deu", "rus"] {
            let table = ss2_ui::l10n::own_table(folder);
            let respawn = respawn_prompt(&table, "Space");
            assert!(
                respawn.contains("Space") && !respawn.contains("{key}"),
                "{respawn}"
            );
            assert!(!respawn.contains("respawn"), "{folder}: {respawn}");
            for (hand, key) in [
                (InHand::Keys, "Esc"),
                (InHand::Pad, "Start"),
                (InHand::Finger, "PAUSE"),
            ] {
                let hint = game_over_hint(&table, hand);
                assert!(hint.contains(key) && !hint.contains("{key}"), "{hint}");
                assert!(!hint.contains("Please"), "{folder}: {hint}");
            }
        }
    }

    /// T10-166: the pause menu that follows "Game over" is Start's on a pad, in the install's own words.
    #[test]
    fn game_over_names_the_button_of_a_pad() {
        let mut german = StringTable::new();
        german.add_table("GameOver.PressEsc=Bitte 'Esc' druecken\n");
        assert_eq!(
            game_over_hint(&german, InHand::Keys),
            "Bitte 'Esc' druecken"
        );
        assert_eq!(
            game_over_hint(&german, InHand::Pad),
            "Bitte 'Start' druecken"
        );
        // T03-112: a phone has no Esc; the button on the screen opens the same menu.
        assert_eq!(
            game_over_hint(&german, InHand::Finger),
            "Bitte 'PAUSE' druecken"
        );
    }

    #[test]
    fn the_health_colour_goes_from_green_over_yellow_to_red() {
        assert_eq!(health_color(1.0), Color([0.0, 1.0, 0.0, 1.0]));
        assert_eq!(health_color(0.75), Color([0.0, 1.0, 0.0, 1.0]));
        assert_eq!(health_color(0.5), Color([1.0, 1.0, 0.0, 1.0]));
        assert_eq!(health_color(0.2), Color([1.0, 0.0, 0.0, 1.0]));
    }

    #[test]
    fn the_marker_sits_on_the_enemy_ahead_and_stays_within_its_sizes() {
        let camera = Camera::default();
        let target = AimedPuppet {
            entity: EntityId::new(1, 0),
            health_ratio: 1.0,
            marked: true,
            centre: camera.position + camera.rotation * ss2_core::math::Vec3::new(0.0, 0.0, -10.0),
            diagonal: 2.0,
            shoot_point: ss2_core::math::Vec3::ZERO,
        };
        let marker = target_marker(&camera, 16.0 / 9.0, &target).expect("ahead");
        assert!((marker.at.0 - 0.5).abs() < 1e-4 && (marker.at.1 - 0.5).abs() < 1e-4);
        assert!(marker.diagonal > 0.0 && marker.diagonal < 1.0);
        assert!((marker_side(5.0, 0.0) - 28.0).abs() < 1e-4);
        assert!((marker_side(900.0, 0.0) - 140.0).abs() < 1e-4);
    }

    /// The layout numbers of `ss2_ui::hud` are those of the install's `Databases/HudParams.rsc` (the spec,
    /// `docs/re/hud-classes-params.md`, and the file agree; this checks the file, not the spec).
    #[test]
    fn the_hud_positions_are_those_of_hudparams_rsc() {
        let dir = ss2_testkit::require_game_data!();
        let game = crate::level_session::GameData::open(&dir).expect("the install mounts");
        let path = VfsPath::new("content/serioussam2/databases/hudparams.rsc").unwrap();
        let db = ResourceDatabase::from_bytes(&game.vfs().read(&path).unwrap()).unwrap();
        let entries = db
            .root
            .get("CHudElementsParamsDatabase", "1")
            .and_then(ParamValue::as_list)
            .expect("the list of 44 entries");
        assert_eq!(entries.len(), 44);
        for (class, want) in ss2_ui::hud::element_positions() {
            let entry = entries
                .iter()
                .filter_map(ParamValue::as_object)
                .find(|o| o.class == class)
                .unwrap_or_else(|| panic!("no entry of class {class}"));
            let at = entry
                .get("SHudElementParams", "1")
                .and_then(pair)
                .unwrap_or_else(|| panic!("{class} has no position"));
            assert_eq!(at, want, "{class}");
        }
        // The ammunition entry: icon 40 left and 20 above the position, right aligned (2), stretch 0.2.
        let ammo = entries
            .iter()
            .filter_map(ParamValue::as_object)
            .find(|o| o.class == "SRightAmmoHudElementParams")
            .unwrap();
        assert_eq!(
            ammo.get("SAmmoHudElementParams", "1").and_then(pair),
            Some((-40.0, -20.0))
        );
        assert_eq!(
            ammo.get("SAmmoHudElementParams", "ahep_haHorizontalAlign")
                .and_then(ParamValue::as_i64),
            Some(2)
        );
    }

    /// Every picture and both fonts the HUD names are in the install and decode.
    #[test]
    fn the_hud_assets_load_from_the_install() {
        let _gpu = crate::test_frames::gpu_guard();
        let dir = ss2_testkit::require_game_data!();
        let game = crate::level_session::GameData::open(&dir).expect("the install mounts");
        let mut renderer = match Renderer::new_offscreen((64, 64)) {
            Ok(r) => r,
            Err(ss2_render::RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let mut assets = HudAssets::load(&mut renderer, game.vfs());
        assert!(
            assets.numbers.is_some() && assets.messages.is_some(),
            "both fonts"
        );
        use ss2_ui::hud::HudImage as I;
        for image in [
            I::Health,
            I::Armor,
            I::Lives,
            I::BarFillTile,
            I::BarFillCorner,
            I::BarTile,
            I::BarCorner,
            I::BarFillBoxCorner,
            I::BarFillTile2,
            I::BarFillCorner2,
            I::BarHolder,
            I::BarHolderTile,
            I::BarHighlight,
            I::DamageSide,
            I::DamageFlat,
            I::ArrowSide,
            I::ArrowFlat,
            I::FrostSprite,
            I::NumberFont,
            I::MessageFont,
            I::WeaponBarCorner,
            I::WeaponBarTile,
            I::WeaponBarCornerGlow,
            I::WeaponBarTileGlow,
            I::WeaponNumberCorner,
            I::WeaponNumberTile,
            I::WeaponNumberCornerGlow,
            I::WeaponNumberTileGlow,
            I::WeaponQuantityBack,
            I::WeaponQuantityFill,
            I::WeaponNoAmmo,
            I::AutoAimTarget,
        ] {
            assert!(assets.image_size(image).is_some(), "{image:?}");
        }
        for icon in AmmoIcon::ALL {
            assert!(assets.image_size(I::Ammo(icon)).is_some(), "{icon:?}");
        }
        for weapon in 0..17 {
            assert!(
                assets.image_size(I::WeaponIcon(weapon)).is_some(),
                "weapon {weapon}"
            );
        }
        // T09-230: the vehicle element's pictures.
        for n in 0..crate::hud_assets::VEHICLE_FILES.len() as u8 {
            assert!(assets.image_size(I::Vehicle(n)).is_some(), "vehicle {n}");
        }
        // T09-246: the vehicle ammunition element's pictures.
        for n in 0..crate::hud_assets::RIDE_AMMO_FILES.len() as u8 {
            assert!(assets.image_size(I::RideAmmo(n)).is_some(), "ride ammo {n}");
        }
        // The damage band is 16 by 64 and its turned copy 64 by 16.
        assert_eq!(assets.image_size(I::DamageSide), Some((16, 64)));
        assert_eq!(assets.image_size(I::DamageFlat), Some((64, 16)));
        assert!(assets.crosshair_loadable(0));
        assets.ensure_crosshair(&mut renderer, game.vfs(), 0);
        assert!(assets.image_size(I::Crosshair(0)).is_some());
    }

    /// The cost of a full HUD frame with the real pictures and fonts: draw calls (consecutive commands on one
    /// picture are one call), commands, and that a warm frame needs no growth of its buffers.
    #[test]
    fn a_full_hud_frame_is_a_few_draw_calls_and_does_not_grow() {
        let _gpu = crate::test_frames::gpu_guard();
        use ss2_ui::hud::{AmmoShown, CrosshairShown, DEFAULT_CROSSHAIR_SIZE};
        let dir = ss2_testkit::require_game_data!();
        let game = crate::level_session::GameData::open(&dir).expect("the install mounts");
        let mut renderer = match Renderer::new_offscreen((1280, 720)) {
            Ok(r) => r,
            Err(ss2_render::RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let state = HudState {
            health: 150.0,
            armor: 60.0,
            ammo: Some(AmmoShown {
                icon: AmmoIcon::Rockets,
                count: Some(24),
            }),
            lives: Some(3),
            score: Some(12_500),
            crosshair: Some(CrosshairShown {
                index: 0,
                size: DEFAULT_CROSSHAIR_SIZE,
                color: ss2_ui::Color([1.0; 4]),
            }),
            ..HudState::default()
        };
        let mut view = HudView::new();
        view.say(
            Talker::Netricsa,
            "TTRS:1=A line of the level's script that wraps over two lines of the box.",
            60.0,
        );
        view.hit(30.0, Some([-1.0, 0.0, 0.0]));
        view.update(0.0, &state);
        view.update(0.5, &state);
        view.build(Some(&mut renderer), Some(game.vfs()), (1280, 720), &state);
        let commands = view.frame().commands().len();
        let canvas = ss2_ui::Canvas::fit(1280, 720).unwrap();
        let calls = view
            .frame()
            .draw_call_count(&canvas, (1280, 720), &|h| renderer.image_size(h));
        eprintln!("HUD frame: {commands} commands, {calls} draw calls");
        assert!(commands > 100 && commands <= 400, "{commands}");
        assert!(calls <= 60, "{calls} draw calls");
        let capacity = view.frame.cmds.capacity();
        let started = std::time::Instant::now();
        for _ in 0..2000 {
            view.update(0.016, &state);
            view.build(Some(&mut renderer), Some(game.vfs()), (1280, 720), &state);
        }
        eprintln!(
            "HUD update + build: {:.1} us per frame (CPU, includes the move into renderer commands)",
            started.elapsed().as_secs_f64() * 1e6 / 2000.0
        );
        assert_eq!(
            view.frame.cmds.capacity(),
            capacity,
            "the HUD frame does not grow"
        );
    }

    /// T10-109: the boss bar writes the script's name, else the character's own, translated; never a file name.
    #[test]
    fn the_boss_bar_name_is_the_scripts_or_the_characters_own_translated() {
        let mut view = HudView::new();
        // No script name and no file read: nothing is invented.
        assert_eq!(
            HudView::boss_text(&view.strings, view.boss_own_name.as_deref(), ""),
            ""
        );
        view.boss_own_name = Some("ETRSB111F83C=Kwongo".to_string());
        assert_eq!(
            HudView::boss_text(&view.strings, view.boss_own_name.as_deref(), ""),
            "Kwongo"
        );
        // A script's tagged name wins and is cut to its text.
        assert_eq!(
            HudView::boss_text(
                &view.strings,
                view.boss_own_name.as_deref(),
                "ETRSBoss.Chan=Prince Chan"
            ),
            "Prince Chan"
        );
        // The table's text is preferred where it has the key.
        let mut strings = StringTable::new();
        strings.add_table("B111F83C=Kwongo the Great\n");
        view.set_strings(strings);
        assert_eq!(
            HudView::boss_text(&view.strings, view.boss_own_name.as_deref(), ""),
            "Kwongo the Great"
        );
    }
}
#[cfg(test)]
mod access_tests {
    use super::*;
    use ss2_ui::accessibility::ColorblindMode;

    #[test]
    fn the_status_colours_and_the_glare_follow_the_options() {
        let mut access = AccessibilitySettings::default();
        assert_eq!(status_palette(&access), None, "the original's colours");
        assert_eq!(status_color(health_color(0.1), None), health_color(0.1));
        access.colorblind = ColorblindMode::Protanopia;
        let palette = status_palette(&access);
        let p = access.status_palette();
        for (ratio, want) in [(0.1, p.danger), (0.5, p.caution), (1.0, p.good)] {
            let c = status_color(health_color(ratio), palette);
            assert_eq!(c.0, [want[0], want[1], want[2], 1.0]);
        }
        let own = Color([0.2, 0.4, 0.6, 1.0]);
        assert_eq!(status_color(own, palette), own);
        assert_eq!(soft_glare([1.0, 1.0, 1.0, 0.8], 1.0), [1.0, 1.0, 1.0, 0.8]);
        assert_eq!(soft_glare([1.0, 1.0, 1.0, 0.8], 0.25), [1.0, 1.0, 1.0, 0.2]);
    }
}

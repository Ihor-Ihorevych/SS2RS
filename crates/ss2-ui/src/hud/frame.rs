//! What the HUD draws, independent of any renderer: quads, pictures and text in **window pixels**, back to front.

use std::borrow::Cow;

use crate::accessibility::TEXT_SCALE_RANGE;
use crate::draw::Color;
use crate::geometry::{Rect, Vec2};

use super::text::HAlign;

/// The ammunition icons (`Textures/Interface/AmmoIcons`, one per `AmmoIndex` caption).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AmmoIcon {
    /// `Bullets`.
    Bullets,
    /// `Shells`.
    Shells,
    /// `Rockets`.
    Rockets,
    /// `Grenades`.
    Grenades,
    /// `Plasma`.
    Plasma,
    /// `Klodovik`.
    Klodovik,
    /// `Cannon balls`.
    CannonBalls,
    /// `Serious bomb`.
    SeriousBomb,
    /// `Sniper bullets`.
    SniperBullets,
    /// `Napalm`.
    Napalm,
    /// `Hand grenades`.
    HandGrenades,
    /// `Blades`.
    Blades,
}

impl AmmoIcon {
    /// Every icon.
    pub const ALL: [AmmoIcon; 12] = [
        AmmoIcon::Bullets,
        AmmoIcon::Shells,
        AmmoIcon::Rockets,
        AmmoIcon::Grenades,
        AmmoIcon::Plasma,
        AmmoIcon::Klodovik,
        AmmoIcon::CannonBalls,
        AmmoIcon::SeriousBomb,
        AmmoIcon::SniperBullets,
        AmmoIcon::Napalm,
        AmmoIcon::HandGrenades,
        AmmoIcon::Blades,
    ];
}

/// A button of the pad the original has a picture of (`Menu/A_button` and the others), and the four that a PlayStation pad
/// has in place of the first four (T10-207; ours).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)] // the buttons of a pad
pub enum PadPicture {
    A,
    B,
    X,
    Y,
    Up,
    Down,
    Left,
    Right,
    Cross,
    Circle,
    Square,
    Triangle,
}

/// A picture the HUD draws, named by its role. The app maps each to a texture (`ss2-app`'s `hud_assets`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HudImage {
    /// The health heart (`Hud/Health`).
    Health,
    /// The armour icon (`Hud/Armor`).
    Armor,
    /// The air bar's icon (`Hud/Oxygen`).
    Oxygen,
    /// The frozen bar's icon (`Hud/Frost`).
    Frost,
    /// The time bar's icon (`Hud/Clock`).
    Clock,
    /// The counter element's icon (`Hud/Counter`).
    Counter,
    /// The picture of boss number `n` of the app's list (`Hud/Boss_Kwongo`, ...; `mpp_ptxBossIcon`).
    BossIcon(u8),
    /// The lives icon (`Hud/Sam_life`).
    Lives,
    /// The hand grenade counter's icon (`Hud/grenade`).
    Grenade,
    /// The fill of a bar, a 4 by 32 strip stretched along it.
    BarFillTile,
    /// The rounded end of a bar's fill.
    BarFillCorner,
    /// The outline strip of a bar's holder.
    BarTile,
    /// The rounded end of a bar's holder.
    BarCorner,
    /// `BarFillBoxCorner.tex`: the tip of a fill that is not full.
    BarFillBoxCorner,
    /// `BarFillTile2.tex`: the second fill.
    BarFillTile2,
    /// `BarFillCorner2.tex`: the second fill's tip.
    BarFillCorner2,
    /// `BarHolder.tex`: the holder between its front piece and the fill.
    BarHolder,
    /// `BarHolderTile.tex`: the holder's front piece.
    BarHolderTile,
    /// `BarHighlight.tex`: the gloss on the bar's upper half.
    BarHighlight,
    /// The icon of an ammunition kind.
    Ammo(AmmoIcon),
    /// Crosshair number `n` of the player's choice (`PlayerCrosshairs.rsc`, 0 to 19); 20 is the sight of a ride.
    Crosshair(u8),
    /// The ring on the enemy under the crosshair (`Crosshairs/AutoAimTarget`).
    AutoAimTarget,
    /// The marker of a navigation beacon or an objective (`Menu/sniper`, `ggp_ptxNavBeaconCrosshair`).
    WayPoint,
    /// The radar's dial (`Hud/Scanner`, T09-291).
    RadarDial,
    /// The radar's rim (`Hud/ScannerOutline`).
    RadarOutline,
    /// A mark on the radar (`Hud/ScannerPoint`).
    RadarPoint,
    /// The pointer at the top of the radar (`Hud/ScannerDirection`).
    RadarPointer,
    /// An arrow at the radar's rim (`Hud/ScannerArrow`).
    RadarArrow,
    /// Netricsa's "new message" icon (`Hud/netricsa`).
    NetricsaIcon,
    /// `Hud/Damage` as it is: brightest at its left edge, for the left and right screen edges.
    DamageSide,
    /// `Hud/Damage` turned a quarter (rows and columns swapped): brightest at its top edge, for the top and the
    /// bottom of the screen.
    DamageFlat,
    /// `Hud/DamageDirection` as it is: the arrow points left.
    ArrowSide,
    /// `Hud/DamageDirection` turned a quarter: the arrow points up.
    ArrowFlat,
    /// One sprite of the frost over a freezing player's screen (`Effects/Frost/Frost_003`, T10-161).
    FrostSprite,
    /// The atlas of the counters' font (`SeriousZurich_HD`).
    NumberFont,
    /// The atlas of the message font (`SeriousVerdana_HD`).
    MessageFont,
    /// The end of a weapon frame of the weapon list (`Hud/WeaponBarCorner`).
    WeaponBarCorner,
    /// The middle of a weapon frame (`Hud/WeaponBarTile`).
    WeaponBarTile,
    /// The end of the chosen weapon's glow (`Hud/WeaponBarCornerGlow`).
    WeaponBarCornerGlow,
    /// The middle of the chosen weapon's glow (`Hud/WeaponBarTileGlow`).
    WeaponBarTileGlow,
    /// The end of a number strip (`Hud/WeaponNumberBarCorner`).
    WeaponNumberCorner,
    /// The middle of a number strip (`Hud/WeaponNumberBarTile`).
    WeaponNumberTile,
    /// The end of the pressed number's glow (`Hud/WeaponNumberBarCornerGlow`).
    WeaponNumberCornerGlow,
    /// The middle of the pressed number's glow (`Hud/WeaponNumberBarTileGlow`).
    WeaponNumberTileGlow,
    /// The back of the ammunition gauge (`Hud/WeaponBarQuantityBack`).
    WeaponQuantityBack,
    /// The fill of the ammunition gauge (`Hud/WeaponScreenFill`).
    WeaponQuantityFill,
    /// The sign of an empty gauge (`Hud/WeaponScreenNoAmmo`).
    WeaponNoAmmo,
    /// The icon of `WeaponIndex` `n` (`Interface/WeaponIcons`).
    WeaponIcon(u8),
    /// The vehicle element's picture number `n` (`Hud/vehicles_ATV`, `Hud/Vehicles_Raptor`, ...: the app's list,
    /// T09-230).
    Vehicle(u8),
    /// The vehicle ammunition element's picture number `n` (`AmmoIcons/Copter_Rockets`, `Crossbow_Arrows`: the app's
    /// list, T09-246).
    RideAmmo(u8),
    /// The icon of `PowerUpIndex` `n` (`Hud/SeriousStrength`, ..., `Hud/Invisibility`).
    PowerUp(u8),
    /// The rounded left side of Netricsa's panel, mirrored for the right one (`Netricsa/Netricsa_Menu_corner`).
    NetricsaPanelCorner,
    /// The middle of Netricsa's panel (`Netricsa/Netricsa_Menu_tile`).
    NetricsaPanelTile,
    /// The rounded corner of a text box, for its top left (`Netricsa/Netricsa_TextBox_corner`).
    NetricsaBoxCorner,
    /// A picture of the menus ([`crate::menu_skin`]).
    Menu(crate::menu_skin::MenuImage),
    /// The edge of a text box on Netricsa's page, a strip 32 across with the line along its left side
    /// (`Netricsa/Netricsa_TextBox_Tile`).
    NetricsaBoxTile,
    /// The same strip turned a quarter (rows and columns swapped), for the top and bottom edges: the line is along
    /// its top; the picture mirrored upside down has it along the bottom.
    NetricsaBoxTileFlat,
    /// The still ring behind Netricsa's letter (`Netricsa/BackgroundRing_netricsa`).
    NetricsaRing,
    /// The ring that turns one way (`Netricsa/LeftRotation_Ring`).
    NetricsaLeftRing,
    /// The glow that turns the other way (`Netricsa/RightRotation_Glow`).
    NetricsaRightGlow,
    /// The letter N that spins in the ring (`Netricsa/N_netricsa`).
    NetricsaN,
    /// The rest of the name (`Netricsa/Etricsa`).
    NetricsaEtricsa,
    /// The grid behind the left box (`Netricsa/Net`).
    NetricsaNet,
    /// The lines behind the objective box (`Netricsa/Bars`).
    NetricsaBars,
    /// The dark band under the page's header (`Netricsa/Shadow`).
    NetricsaShadow,
    /// The game's logo on Netricsa's page (`Menu/SeriousSam2Logo`).
    NetricsaLogo,
    /// The scroll arrow turned a quarter so that it points up (`Menu/arrow_selected`); mirrored upside down it
    /// points down.
    NetricsaArrowUp,
    /// The Tab key of the button bar (`Menu/PC_Tab`).
    NetricsaKeyTab,
    /// The Enter key of the button bar (`Menu/PC_Enter`).
    NetricsaKeyEnter,
    /// The strip of the button bar (`Menu/select_button_bar`).
    NetricsaButtonBar,
    /// A pad button of the button bar, while a pad is in use.
    NetricsaPad(PadPicture),
    /// The sniper scope's mask, a quarter of the dark rim (`Sniper/Textures/SniperMask`, T09-015m).
    SniperMask,
    /// The scope's wheel at the centre (`SniperWheel`).
    SniperWheel,
    /// The scope's eye piece (`SniperEye`).
    SniperEye,
    /// The scope's arrow (`SniperArrow`).
    SniperArrow,
    /// The scope's ready light (`SniperLed`).
    SniperLed,
    /// The picture of touch control number `n` (the app's own drawings, T03-094).
    Touch(u8),
}

/// One drawing command, in window pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum HudCmd {
    /// A filled rectangle.
    Quad {
        /// Where.
        rect: Rect,
        /// Fill.
        color: Color,
    },
    /// Part of a picture.
    Image {
        /// Which picture.
        image: HudImage,
        /// Where.
        rect: Rect,
        /// `[u0, v0, u1, v1]`, 0 to 1 from the top left; `u0 > u1` or `v0 > v1` mirror the picture.
        uv: [f32; 4],
        /// Multiplied with every texel.
        tint: Color,
    },
    /// Part of a picture turned about the middle of `rect` (clockwise, radians).
    RotatedImage {
        /// Which picture.
        image: HudImage,
        /// Where, before the turn.
        rect: Rect,
        /// As in [`HudCmd::Image`].
        uv: [f32; 4],
        /// The turn.
        angle: f32,
        /// Multiplied with every texel.
        tint: Color,
    },
    /// A line of text in the fallback font (when a bitmap font could not be loaded).
    Text {
        /// Top edge of the line; the horizontal meaning is `align`.
        pos: Vec2,
        /// The text.
        text: Cow<'static, str>,
        /// Size in pixels.
        px: f32,
        /// Colour.
        color: Color,
        /// Anchoring.
        align: HAlign,
    },
}

/// The most the text size makes a line of the menus bigger: their rows are where the original put them.
const MAX_MENU_TEXT: f32 = 1.25;

/// The HUD of one frame. [`HudFrame::clear`] keeps the capacity, so filling it again every frame does not
/// allocate (`docs/UI_BUDGET.md`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HudFrame {
    /// The commands, back to front.
    pub cmds: Vec<HudCmd>,
    /// How many times as big the menus' letters are drawn into this frame (the accessibility option, T10-010b); 0, the
    /// default, is as authored.
    pub text_scale: f32,
    /// The lowest line of text the menus draw into this frame, in their canvas units (T10-057b); 0 is none.
    pub min_text: f32,
}

impl HudFrame {
    /// A line of the menus' text `height` canvas units high, as this frame draws it: its new height, and how far up
    /// it moves so that its middle stays. A row has room for a quarter more, no further.
    pub fn menu_line(&self, height: f32) -> (f32, f32) {
        let grow = if self.text_scale > 0.0 {
            self.text_scale.clamp(TEXT_SCALE_RANGE.0, MAX_MENU_TEXT)
        } else {
            1.0
        };
        let new = (height * grow).max(self.min_text);
        (new, (new - height) / 2.0)
    }

    /// How many times as wide and high the letters of a line `height` canvas units high come out: what text broken into
    /// lines before it is drawn has to leave room for.
    pub fn menu_grow(&self, height: f32) -> f32 {
        if height > 0.0 {
            self.menu_line(height).0 / height
        } else {
            1.0
        }
    }

    /// Empty the frame, keeping its capacity.
    pub fn clear(&mut self) {
        self.cmds.clear();
    }

    /// Whether nothing is drawn.
    pub fn is_empty(&self) -> bool {
        self.cmds.is_empty()
    }

    /// A picture stretched over `rect`, whole.
    pub fn image(&mut self, image: HudImage, rect: Rect, tint: Color) {
        self.image_uv(image, rect, [0.0, 0.0, 1.0, 1.0], tint);
    }

    /// Part of a picture.
    pub fn image_uv(&mut self, image: HudImage, rect: Rect, uv: [f32; 4], tint: Color) {
        self.cmds.push(HudCmd::Image {
            image,
            rect,
            uv,
            tint,
        });
    }

    /// A picture turned about the middle of `rect` by `angle` radians, clockwise.
    pub fn image_rotated(&mut self, image: HudImage, rect: Rect, angle: f32, tint: Color) {
        self.cmds.push(HudCmd::RotatedImage {
            image,
            rect,
            uv: [0.0, 0.0, 1.0, 1.0],
            angle,
            tint,
        });
    }

    /// A filled rectangle.
    pub fn quad(&mut self, rect: Rect, color: Color) {
        self.cmds.push(HudCmd::Quad { rect, color });
    }
}

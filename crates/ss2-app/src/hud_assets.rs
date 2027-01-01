//! The HUD's pictures and fonts, loaded through the VFS and uploaded to the renderer (T10-003).
//!
//! `ss2-ui`'s HUD names a picture by its role ([`HudImage`]); this module knows which of the install's textures
//! that is, decodes it (`ss2_format_tex`), uploads it (`Renderer::create_image`) and remembers its size, and
//! turns the HUD's pixel-space frame into the renderer's own `UiFrame`. Nothing here runs per frame except
//! [`HudAssets::fill_frame`], which allocates nothing once the frame has its capacity: every file is read once, in
//! [`HudAssets::load`] (and [`HudAssets::ensure_crosshair`], the first frame a crosshair is wanted).
//!
//! A texture that cannot be read or decoded is logged and left out: the HUD skips what it has no size for, so a
//! missing file never stops the frame.

use std::collections::HashMap;

use crate::crosshair::{RIDE_SIGHT, RideSight};
use ss2_format_fnt::Font;
use ss2_format_rsc::ResourceDatabase;
use ss2_format_tex::Texture;
use ss2_render::{ImageHandle, ImageRgba8, Renderer, UiFrame, push_hud_frame};
use ss2_ui::Canvas;
use ss2_ui::hud::{AmmoIcon, BitmapFont, GlyphRect, HudFrame, HudImage, HudResources, PadPicture};
use ss2_vfs::{Vfs, VfsPath};

const HUD: &str = "content/serioussam2/textures/interface/hud";
/// The frost over a freezing player's screen (`fhep_ptxTexture`, T10-161).
const FROST_SPRITE: &str = "content/serioussam2/textures/effects/frost/frost_003.tex";
const MENU: &str = "content/serioussam2/textures/menu";
/// Netricsa's own pictures (T10-008).
const NETRICSA: &str = "content/serioussam2/textures/interface/netricsa";
const AMMO: &str = "content/serioussam2/textures/interface/ammoicons";
const WEAPONS: &str = "content/serioussam2/textures/interface/weaponicons";
pub(crate) const NUMBER_FONT: FontFile = FontFile {
    path: "content/serioussam2/fonts/seriouszurich_hd.fnt",
    older: "content/serioussam2/fonts/seriouszurich.fnt",
    line: 100,
};
pub(crate) const MESSAGE_FONT: FontFile = FontFile {
    path: "content/serioussam2/fonts/seriousverdana_hd.fnt",
    older: "content/serioussam2/fonts/seriousverdana.fnt",
    line: 102,
};
const AUTO_AIM_TARGET: &str = "content/serioussam2/textures/interface/crosshairs/autoaimtarget.tex";
const WAY_POINT: &str = "content/serioussam2/textures/menu/sniper.tex";
/// The sniper scope's pictures (T09-015m), by role; they live with the weapon's model.
const SNIPER_SCOPE: [(HudImage, &str); 5] = [
    (HudImage::SniperMask, "snipermask"),
    (HudImage::SniperWheel, "sniperwheel"),
    (HudImage::SniperEye, "snipereye"),
    (HudImage::SniperArrow, "sniperarrow"),
    (HudImage::SniperLed, "sniperled"),
];
const SNIPER_TEXTURES: &str = "content/serioussam2/models/weapons/sniper/textures";
const CROSSHAIRS: &str = "content/serioussam2/databases/playercrosshairs.rsc";

/// A font of the interface. The large ones came with patch 2.090; a game without it has the same letters in a smaller
/// file, which then stands in for the large one (T10-220).
#[derive(Clone, Copy, Debug)]
pub(crate) struct FontFile {
    /// The font the layouts are made for.
    pub(crate) path: &'static str,
    /// The same letters in the game before the patch.
    pub(crate) older: &'static str,
    /// The height of a line of `path`, texels.
    pub(crate) line: i32,
}

/// Whether the install has `path`.
fn has_file(vfs: &dyn Vfs, path: &str) -> bool {
    VfsPath::new(path).is_ok_and(|p| vfs.exists(&p))
}

/// Whether the interface's pictures and fonts are those from before patch 2.090, which made them larger.
fn is_older(vfs: &dyn Vfs) -> bool {
    !has_file(vfs, NUMBER_FONT.path) && has_file(vfs, NUMBER_FONT.older)
}

/// How many times as large, each way, patch 2.090 made the picture at `path`. The HUD draws a picture by its size in
/// texels, so one from before the patch is given the size the patched one has.
fn grown_by_the_patch(path: &str) -> u32 {
    let Some((folder, file)) = path.rsplit_once('/') else {
        return 1;
    };
    let name = file.strip_suffix(".tex").unwrap_or(file);
    let hud_twice = [
        "barcorner",
        "barfillboxcorner",
        "barfillcorner",
        "barfilltile",
        "barhighlight",
        "barholder",
        "barholdertile",
        "bartile",
        "scanner",
        "scannerarrow",
        "scannerdirection",
        "scanneroutline",
        "scannerpoint",
        "weaponscreennoammo",
    ];
    let hud_four = [
        "armor",
        "clock",
        "comboweapons",
        "frost",
        "grenade",
        "health",
        "netricsa",
        "oxygen",
        "sam_life",
        "seriousdamage",
        "seriousjump",
        "seriousscore",
        "seriousstrength",
        "turret_machinegun",
        "turret_piratecannon",
        "turret_plasmacannon",
        "vehicles_airfighter",
        "vehicles_helicopter",
        "vehicles_hoverfighter",
        "vehicles_hoversaucer",
        "vehicles_raptor",
        "vehicles_rollerball",
    ];
    let netricsa_four = [
        "backgroundring_netricsa",
        "etricsa",
        "leftrotation_ring",
        "n_netricsa",
        "netricsa_menu_corner",
        "netricsa_menu_tile",
        "rightrotation_glow",
    ];
    let menu_four = [
        "a_button",
        "b_button",
        "x_button",
        "y_button",
        "arrow_selected",
        "select_button_bar",
        "serioussam2logo",
    ];
    match folder {
        // The blades' and hand grenades' pictures are not of the HUD's ammunition element.
        AMMO if !matches!(name, "blades" | "hand_grenades") => 4,
        WEAPONS => 2,
        HUD if hud_twice.contains(&name) => 2,
        HUD if hud_four.contains(&name) => 4,
        // The spaceship's and Ughzan's pictures are as large without the patch.
        HUD if name.starts_with("boss_") && !matches!(name, "boss_spaceship" | "boss_ughzan") => 4,
        NETRICSA if netricsa_four.contains(&name) => 4,
        MENU if menu_four.contains(&name) => 4,
        MENU if name == "pc_enter" => 2,
        SNIPER_TEXTURES if name == "sniperwheel" => 2,
        _ => 1,
    }
}

/// The texture file of an ammunition icon (`AmmoIndex` caption, blanks as underscores).
fn ammo_file(icon: AmmoIcon) -> &'static str {
    match icon {
        AmmoIcon::Bullets => "bullets",
        AmmoIcon::Shells => "shells",
        AmmoIcon::Rockets => "rockets",
        AmmoIcon::Grenades => "grenades",
        AmmoIcon::Plasma => "plasma",
        AmmoIcon::Klodovik => "klodovik",
        AmmoIcon::CannonBalls => "cannon_balls",
        AmmoIcon::SeriousBomb => "serious_bomb",
        AmmoIcon::SniperBullets => "sniper_bullets",
        AmmoIcon::Napalm => "napalm",
        AmmoIcon::HandGrenades => "hand_grenades",
        AmmoIcon::Blades => "blades",
    }
}

/// The texture file of each weapon's icon by `WeaponIndex` (the enumeration caption, blanks as underscores).
pub(crate) const WEAPON_FILES: [&str; 17] = [
    "circular_saw",
    "zap_gun",
    "auto_shotgun",
    "double_shotgun",
    "uzi",
    "mini_gun",
    "rocket_launcher",
    "grenade_launcher",
    "plasma_rifle",
    "klodovik_gun",
    "cannon",
    "serious_bomb",
    "colt",
    "sniper",
    "combo_weapons",
    "beam_gun",
    "flamer",
];

/// Decode a `.tex` of the install to RGBA8.
pub(crate) fn read_texture(vfs: &dyn Vfs, path: &str) -> Result<ImageRgba8, String> {
    let vpath = VfsPath::new(path).map_err(|e| format!("{path}: {e}"))?;
    let bytes = vfs.read(&vpath).map_err(|e| format!("{path}: {e}"))?;
    let tex = Texture::from_bytes(&bytes).map_err(|e| format!("{path}: {e}"))?;
    to_image(&tex)
}

/// Set (to anything) to have the renderer keep the pixels of the interface's pictures, as it did before T03-110 (a diagnostic, to
/// measure what that saves).
pub(crate) const KEEP_IMAGE_PIXELS_ENV: &str = "SS2_KEEP_IMAGE_PIXELS";

/// The name under which a texture file's picture is made, so that the renderer can ask for it again ([`reread_image`]).
pub(crate) fn texture_name(path: &str) -> String {
    format!("tex:{path}")
}

/// The picture a name made by [`texture_name`] (or by [`load_font`]) stands for, read from the install again (T03-110): a
/// new device is filled from this, so that the renderer keeps no copy of the pixels of the interface's pictures.
pub(crate) fn reread_image(vfs: &dyn Vfs, name: &str) -> Option<ImageRgba8> {
    if let Some(path) = name.strip_prefix("tex:") {
        return read_texture(vfs, path).ok();
    }
    let path = name.strip_prefix("font:")?;
    let vpath = VfsPath::new(path).ok()?;
    let font = Font::from_bytes(&vfs.read(&vpath).ok()?).ok()?;
    to_image(&font.atlas).ok()
}

fn to_image(tex: &Texture) -> Result<ImageRgba8, String> {
    let rgba = tex.decode_level(0).map_err(|e| e.to_string())?;
    Ok(ImageRgba8 {
        width: rgba.width,
        height: rgba.height,
        pixels: rgba.pixels,
    })
}

/// `image` with rows and columns swapped: pixel `(x, y)` goes to `(y, x)`.
pub(crate) fn transpose(image: &ImageRgba8) -> ImageRgba8 {
    let (w, h) = (image.width as usize, image.height as usize);
    let mut pixels = vec![0u8; image.pixels.len()];
    for y in 0..h {
        for x in 0..w {
            let from = (y * w + x) * 4;
            let to = (x * h + y) * 4;
            pixels[to..to + 4].copy_from_slice(&image.pixels[from..from + 4]);
        }
    }
    ImageRgba8 {
        width: image.height,
        height: image.width,
        pixels,
    }
}

/// Make a [`BitmapFont`] of a `.fnt` file and upload its atlas as `role`.
pub(crate) fn load_font(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    path: &str,
    role: HudImage,
) -> Result<(BitmapFont, ImageHandle, (u32, u32)), String> {
    let vpath = VfsPath::new(path).map_err(|e| format!("{path}: {e}"))?;
    let bytes = vfs.read(&vpath).map_err(|e| format!("{path}: {e}"))?;
    let font = Font::from_bytes(&bytes).map_err(|e| format!("{path}: {e}"))?;
    let atlas = to_image(&font.atlas)?;
    let size = (atlas.width, atlas.height);
    let handle = renderer
        .create_image_named(&atlas, &format!("font:{path}"))
        .map_err(|e| e.to_string())?;
    let glyphs = font
        .glyphs
        .iter()
        .map(|g| GlyphRect {
            x: g.x,
            y: g.y,
            w: g.width,
            h: g.height,
            x_offset: g.x_offset,
            advance: g.advance,
        })
        .collect();
    let bitmap = BitmapFont::new(
        role,
        size,
        glyphs,
        font.code_table.clone(),
        font.line_height,
    )
    .ok_or_else(|| format!("{path}: no glyphs"))?;
    Ok((bitmap, handle, size))
}

/// [`load_font`] of `font`, or of the older file with the same letters when the install has only that one.
pub(crate) fn load_font_or_older(
    renderer: &mut Renderer,
    vfs: &dyn Vfs,
    font: FontFile,
    role: HudImage,
) -> Result<(BitmapFont, ImageHandle, (u32, u32)), String> {
    if has_file(vfs, font.path) || !has_file(vfs, font.older) {
        return load_font(renderer, vfs, font.path, role);
    }
    tracing::info!("{} is not there: {} stands in", font.path, font.older);
    load_font(renderer, vfs, font.older, role)
        .map(|(f, handle, size)| (f.standing_in_for(font.line), handle, size))
}

/// The height of a line of the font file `path`, texels.
pub(crate) fn font_line(vfs: &dyn Vfs, path: &str) -> Option<i32> {
    let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
    let line = Font::from_bytes(&bytes).ok()?.line_height;
    (line > 0).then_some(line)
}

/// The power-up elements' pictures, [`HudImage::PowerUp`] by `PowerUpIndex`.
pub(crate) const POWER_UP_FILES: [&str; 7] = [
    "seriousstrength",
    "seriousspeed",
    "seriousjump",
    "seriousdamage",
    "seriousscore",
    "invulnerability",
    "invisibility",
];

/// The vehicle element's pictures (T09-230), [`HudImage::Vehicle`] by position: the element's own (`vehicles_ATV`,
/// shown for a ride without a picture of its own) and the rides' `mpp_ptxRideIcon` pictures.
pub(crate) const VEHICLE_FILES: [&str; 11] = [
    "vehicles_atv",
    "vehicles_raptor",
    "vehicles_hoverfighter",
    "vehicles_rollerball",
    "vehicles_hoversaucer",
    "vehicles_helicopter",
    "vehicles_airfighter",
    "turret_machinegun",
    "turret_piratecannon",
    "turret_plasmacannon",
    "turret_crossbow",
];

/// The [`HudImage::Vehicle`] number of a ride's picture (`mpp_ptxRideIcon`, a texture path): its place in
/// [`VEHICLE_FILES`], and 0 (the element's own picture) for none or another file.
pub(crate) fn vehicle_icon(path: Option<&str>) -> u8 {
    let Some(stem) = path.and_then(|p| p.rsplit(['/', '\\']).next()) else {
        return 0;
    };
    let stem = stem.rsplit_once('.').map_or(stem, |(s, _)| s);
    (0u8..)
        .zip(VEHICLE_FILES)
        .find(|(_, f)| f.eq_ignore_ascii_case(stem))
        .map_or(0, |(i, _)| i)
}

/// The boss element's pictures (T10-039), [`HudImage::BossIcon`] by position: the `mpp_ptxBossIcon` pictures.
pub(crate) const BOSS_FILES: [&str; 9] = [
    "boss_chan",
    "boss_dragon",
    "boss_kleerofski",
    "boss_kwongo",
    "boss_pyramid",
    "boss_spaceship",
    "boss_transformer",
    "boss_ughzan",
    "boss_zumzum",
];

/// The [`HudImage::BossIcon`] number of a boss's picture (`mpp_ptxBossIcon`, a texture path): its place in
/// [`BOSS_FILES`]; `None` for none or another file (the element then shows no picture).
pub(crate) fn boss_icon(path: Option<&str>) -> Option<u8> {
    let stem = path?.rsplit(['/', '\\']).next()?;
    let stem = stem.rsplit_once('.').map_or(stem, |(s, _)| s);
    (0u8..)
        .zip(BOSS_FILES)
        .find(|(_, f)| f.eq_ignore_ascii_case(stem))
        .map(|(i, _)| i)
}

/// The vehicle ammunition element's pictures (T09-246), [`HudImage::RideAmmo`] by position: the rides'
/// `mpp_ptxRideAmmoIcon` pictures, in the ammunition icons' folder.
pub(crate) const RIDE_AMMO_FILES: [&str; 2] = ["copter_rockets", "crossbow_arrows"];

/// The [`HudImage::RideAmmo`] number of a ride's ammunition picture (`mpp_ptxRideAmmoIcon`, a texture path): its
/// place in [`RIDE_AMMO_FILES`]; `None` for none or another file (the element then shows the count alone).
pub(crate) fn ride_ammo_icon(path: Option<&str>) -> Option<u8> {
    let stem = path?.rsplit(['/', '\\']).next()?;
    let stem = stem.rsplit_once('.').map_or(stem, |(s, _)| s);
    (0u8..)
        .zip(RIDE_AMMO_FILES)
        .find(|(_, f)| f.eq_ignore_ascii_case(stem))
        .map(|(i, _)| i)
}

/// The HUD's loaded pictures and fonts.
pub(crate) struct HudAssets {
    images: HashMap<HudImage, (ImageHandle, (u32, u32))>,
    /// The counters' font.
    pub(crate) numbers: Option<BitmapFont>,
    /// The messages' font.
    pub(crate) messages: Option<BitmapFont>,
    /// Whether the fall back to the default crosshair was told (once, T10-196).
    crosshair_fallback_told: bool,
    /// Whether the pictures are those from before patch 2.090 ([`grown_by_the_patch`]).
    older: bool,
    /// The 20 crosshair files of `PlayerCrosshairs.rsc`, in order, and then the ride's sight.
    crosshair_files: Vec<String>,
    /// The sight of a ride (T10-218); its picture is the last of `crosshair_files`.
    pub(crate) ride_sight: Option<RideSight>,
    /// The text effects of the message and pickup lines (T10-058).
    pub(crate) text_effects: ss2_ui::hud::TextEffects,
}

impl HudAssets {
    /// Give the renderer every picture back (the fonts' atlases are among them).
    pub(crate) fn destroy(self, renderer: &mut Renderer) {
        for (handle, _) in self.images.into_values() {
            renderer.destroy_image(handle);
        }
    }

    /// Load every picture and both fonts the HUD uses (everything but the crosshairs, which load when wanted).
    pub(crate) fn load(renderer: &mut Renderer, vfs: &dyn Vfs) -> Self {
        let ride_sight = RideSight::load(vfs);
        let mut crosshair_files = crosshair_files(vfs);
        // The player's own choice of a crosshair came with a patch. Before it, the sight of a ride was everybody's.
        if let (true, Some(sight)) = (crosshair_files.is_empty(), &ride_sight) {
            crosshair_files.push(sight.picture.clone());
        }
        crosshair_files.resize(usize::from(RIDE_SIGHT), String::new());
        crosshair_files.push(
            ride_sight
                .as_ref()
                .map_or_else(String::new, |s| s.picture.clone()),
        );
        let mut assets = Self {
            images: HashMap::new(),
            numbers: None,
            messages: None,
            crosshair_fallback_told: false,
            older: is_older(vfs),
            crosshair_files,
            ride_sight,
            text_effects: crate::hud_text_fx::load(vfs),
        };
        let hud = |name: &str| format!("{HUD}/{name}.tex");
        let simple = [
            (HudImage::Health, hud("health")),
            (HudImage::Armor, hud("armor")),
            (HudImage::Oxygen, hud("oxygen")),
            (HudImage::Lives, hud("sam_life")),
            (HudImage::Frost, hud("frost")),
            (HudImage::Clock, hud("clock")),
            (HudImage::Counter, hud("counter")),
            (HudImage::Grenade, hud("grenade")),
            (HudImage::NetricsaIcon, hud("netricsa")),
            (HudImage::RadarDial, hud("scanner")),
            (HudImage::RadarOutline, hud("scanneroutline")),
            (HudImage::RadarPoint, hud("scannerpoint")),
            (HudImage::RadarPointer, hud("scannerdirection")),
            (HudImage::RadarArrow, hud("scannerarrow")),
            (HudImage::BarFillTile, hud("barfilltile")),
            (HudImage::BarFillCorner, hud("barfillcorner")),
            (HudImage::BarTile, hud("bartile")),
            (HudImage::BarCorner, hud("barcorner")),
            (HudImage::BarFillBoxCorner, hud("barfillboxcorner")),
            (HudImage::BarFillTile2, hud("barfilltile2")),
            (HudImage::BarFillCorner2, hud("barfillcorner2")),
            (HudImage::BarHolder, hud("barholder")),
            (HudImage::BarHolderTile, hud("barholdertile")),
            (HudImage::BarHighlight, hud("barhighlight")),
            (HudImage::WeaponBarCorner, hud("weaponbarcorner")),
            (HudImage::WeaponBarTile, hud("weaponbartile")),
            (HudImage::WeaponBarCornerGlow, hud("weaponbarcornerglow")),
            (HudImage::WeaponBarTileGlow, hud("weaponbartileglow")),
            (HudImage::WeaponNumberCorner, hud("weaponnumberbarcorner")),
            (HudImage::WeaponNumberTile, hud("weaponnumberbartile")),
            (
                HudImage::WeaponNumberCornerGlow,
                hud("weaponnumberbarcornerglow"),
            ),
            (
                HudImage::WeaponNumberTileGlow,
                hud("weaponnumberbartileglow"),
            ),
            (HudImage::WeaponQuantityBack, hud("weaponbarquantityback")),
            (HudImage::WeaponQuantityFill, hud("weaponscreenfill")),
            (HudImage::WeaponNoAmmo, hud("weaponscreennoammo")),
        ];
        for (role, path) in simple {
            assets.add_texture(renderer, vfs, role, &path);
        }
        for (role, name) in [
            (HudImage::NetricsaPanelCorner, "netricsa_menu_corner"),
            (HudImage::NetricsaPanelTile, "netricsa_menu_tile"),
            (HudImage::NetricsaBoxCorner, "netricsa_textbox_corner"),
            (HudImage::NetricsaBoxTile, "netricsa_textbox_tile"),
            (HudImage::NetricsaRing, "backgroundring_netricsa"),
            (HudImage::NetricsaLeftRing, "leftrotation_ring"),
            (HudImage::NetricsaRightGlow, "rightrotation_glow"),
            (HudImage::NetricsaN, "n_netricsa"),
            (HudImage::NetricsaEtricsa, "etricsa"),
            (HudImage::NetricsaNet, "net"),
            (HudImage::NetricsaBars, "bars"),
            (HudImage::NetricsaShadow, "shadow"),
        ] {
            assets.add_texture(renderer, vfs, role, &format!("{NETRICSA}/{name}.tex"));
        }
        // T10-052: the pictures of Netricsa's page that come from the menus' folder.
        for (role, name) in [
            (HudImage::NetricsaLogo, "serioussam2logo"),
            (HudImage::NetricsaKeyTab, "pc_tab"),
            (HudImage::NetricsaKeyEnter, "pc_enter"),
            (HudImage::NetricsaButtonBar, "select_button_bar"),
        ] {
            let path = format!("content/serioussam2/textures/menu/{name}.tex");
            assets.add_texture(renderer, vfs, role, &path);
        }
        // The pad's buttons, shown instead of the keys while a pad is in use (T10-054).
        for (button, name) in [
            (PadPicture::A, "a_button"),
            (PadPicture::B, "b_button"),
            (PadPicture::X, "x_button"),
            (PadPicture::Y, "y_button"),
            (PadPicture::Up, "dpad_button_up"),
            (PadPicture::Down, "dpad_button_down"),
            (PadPicture::Left, "dpad_button_left"),
            (PadPicture::Right, "dpad_button_right"),
        ] {
            let path = format!("content/serioussam2/textures/menu/{name}.tex");
            assets.add_texture(renderer, vfs, HudImage::NetricsaPad(button), &path);
        }
        // As large as the ones they stand for: the page draws a picture by its size.
        if let Some((size, _)) = assets.image_size(HudImage::NetricsaPad(PadPicture::A)) {
            for (button, image) in crate::pad_art::pictures(size) {
                assets.add_image(renderer, HudImage::NetricsaPad(button), &image);
            }
        }
        // The strip of the text boxes and the scroll arrow also turned a quarter, because the renderer's turn would
        // not follow the HUD's stretch to the window (as the damage band below).
        for (flat, name, path) in [
            (
                HudImage::NetricsaBoxTileFlat,
                "box tile",
                format!("{NETRICSA}/netricsa_textbox_tile.tex"),
            ),
            (
                HudImage::NetricsaArrowUp,
                "arrow",
                "content/serioussam2/textures/menu/arrow_selected.tex".to_string(),
            ),
        ] {
            match read_texture(vfs, &path) {
                Ok(image) => {
                    assets.add_image(renderer, flat, &transpose(&image));
                    assets.grow(flat, &path);
                }
                Err(e) => tracing::warn!("HUD picture {name} not loaded: {e}"),
            }
        }
        assets.add_texture(renderer, vfs, HudImage::AutoAimTarget, AUTO_AIM_TARGET);
        assets.add_texture(renderer, vfs, HudImage::WayPoint, WAY_POINT);
        for (role, name) in SNIPER_SCOPE {
            assets.add_texture(
                renderer,
                vfs,
                role,
                &format!("{SNIPER_TEXTURES}/{name}.tex"),
            );
        }
        for icon in AmmoIcon::ALL {
            let path = format!("{AMMO}/{}.tex", ammo_file(icon));
            assets.add_texture(renderer, vfs, HudImage::Ammo(icon), &path);
        }
        for (index, name) in (0u8..).zip(WEAPON_FILES) {
            let path = format!("{WEAPONS}/{name}.tex");
            assets.add_texture(renderer, vfs, HudImage::WeaponIcon(index), &path);
        }
        for (index, name) in (0u8..).zip(POWER_UP_FILES) {
            assets.add_texture(renderer, vfs, HudImage::PowerUp(index), &hud(name));
        }
        for (index, name) in (0u8..).zip(VEHICLE_FILES) {
            assets.add_texture(renderer, vfs, HudImage::Vehicle(index), &hud(name));
        }
        for (index, name) in (0u8..).zip(BOSS_FILES) {
            assets.add_texture(renderer, vfs, HudImage::BossIcon(index), &hud(name));
        }
        for (index, name) in (0u8..).zip(RIDE_AMMO_FILES) {
            let path = format!("{AMMO}/{name}.tex");
            assets.add_texture(renderer, vfs, HudImage::RideAmmo(index), &path);
        }
        assets.add_texture(renderer, vfs, HudImage::FrostSprite, FROST_SPRITE);
        // The damage band and arrow: the file as it is (left and right edges) and turned a quarter (top and
        // bottom), because the renderer draws no rotated pictures.
        for (side, flat, name) in [
            (HudImage::DamageSide, HudImage::DamageFlat, "damage"),
            (HudImage::ArrowSide, HudImage::ArrowFlat, "damagedirection"),
        ] {
            match read_texture(vfs, &hud(name)) {
                Ok(image) => {
                    assets.add_image(renderer, side, &image);
                    assets.add_image(renderer, flat, &transpose(&image));
                }
                Err(e) => tracing::warn!("HUD picture not loaded: {e}"),
            }
        }
        for (file, role, slot) in [
            (NUMBER_FONT, HudImage::NumberFont, true),
            (MESSAGE_FONT, HudImage::MessageFont, false),
        ] {
            match load_font_or_older(renderer, vfs, file, role) {
                Ok((font, handle, size)) => {
                    assets.images.insert(role, (handle, size));
                    if slot {
                        assets.numbers = Some(font);
                    } else {
                        assets.messages = Some(font);
                    }
                }
                Err(e) => tracing::warn!("HUD font not loaded, the fallback text is used: {e}"),
            }
        }
        tracing::info!(
            images = assets.images.len(),
            numbers = assets.numbers.is_some(),
            messages = assets.messages.is_some(),
            crosshairs = assets.crosshair_files.len(),
            "HUD assets loaded"
        );
        assets
    }

    fn add_texture(&mut self, renderer: &mut Renderer, vfs: &dyn Vfs, role: HudImage, path: &str) {
        match read_texture(vfs, path) {
            Ok(image) => {
                self.add_image_named(renderer, role, &image, Some(&texture_name(path)));
                self.grow(role, path);
            }
            Err(e) => tracing::warn!("HUD picture not loaded: {e}"),
        }
    }

    /// Give the picture of `role`, made of the file `path`, the size the layouts are made for.
    fn grow(&mut self, role: HudImage, path: &str) {
        if let (true, Some((_, size))) = (self.older, self.images.get_mut(&role)) {
            let times = grown_by_the_patch(path);
            *size = (size.0 * times, size.1 * times);
        }
    }

    fn add_image(&mut self, renderer: &mut Renderer, role: HudImage, image: &ImageRgba8) {
        self.add_image_named(renderer, role, image, None);
    }

    /// `image`, which `name` (a [`texture_name`]) can read again, as `role`.
    fn add_image_named(
        &mut self,
        renderer: &mut Renderer,
        role: HudImage,
        image: &ImageRgba8,
        name: Option<&str>,
    ) {
        let made = match name {
            Some(name) => renderer.create_image_named(image, name),
            None => renderer.create_image(image),
        };
        match made {
            Ok(handle) => {
                self.images
                    .insert(role, (handle, (image.width, image.height)));
            }
            Err(e) => tracing::warn!(error = %e, "HUD picture not uploaded"),
        }
    }

    /// Load crosshair number `index` if it is not yet (a file that cannot be read is logged once and left out).
    pub(crate) fn ensure_crosshair(&mut self, renderer: &mut Renderer, vfs: &dyn Vfs, index: u8) {
        let role = HudImage::Crosshair(index);
        if self.images.contains_key(&role) {
            return;
        }
        let Some(path) = self.crosshair_files.get(usize::from(index)).cloned() else {
            return;
        };
        // Insert a placeholder-less marker by trying once: on failure the key stays absent and the next frame
        // would try again, so remember the failure by an empty path.
        match read_texture(vfs, &path) {
            Ok(image) => {
                self.add_image_named(renderer, role, &image, Some(&texture_name(&path)));
                // A picture that was read but could not be uploaded is not tried again every frame.
                if !self.images.contains_key(&role) {
                    self.crosshair_files[usize::from(index)].clear();
                }
            }
            Err(e) => {
                tracing::warn!("crosshair {index} not loaded: {e}");
                self.crosshair_files[usize::from(index)].clear();
            }
        }
    }

    /// The crosshair to draw for the one chosen, `index`: it, if its picture is there, else the default one (number 0), else
    /// none (the HUD then draws a plain cross). Told once when it falls back (T10-196).
    pub(crate) fn usable_crosshair(
        &mut self,
        renderer: &mut Renderer,
        vfs: &dyn Vfs,
        index: u8,
    ) -> Option<u8> {
        for candidate in [index, 0] {
            if !self.crosshair_loadable(candidate) {
                continue;
            }
            self.ensure_crosshair(renderer, vfs, candidate);
            if self.images.contains_key(&HudImage::Crosshair(candidate)) {
                if candidate != index && !self.crosshair_fallback_told {
                    self.crosshair_fallback_told = true;
                    tracing::warn!("crosshair {index} has no picture: the default one is drawn");
                }
                return Some(candidate);
            }
        }
        if !self.crosshair_fallback_told {
            self.crosshair_fallback_told = true;
            tracing::warn!("no crosshair picture could be read: a plain cross is drawn");
        }
        None
    }

    /// Whether crosshair `index` could still be loaded (it has a file that has not failed).
    pub(crate) fn crosshair_loadable(&self, index: u8) -> bool {
        self.crosshair_files
            .get(usize::from(index))
            .is_some_and(|p| !p.is_empty())
    }

    /// The size in texels of a picture; `None` when it did not load.
    pub(crate) fn image_size(&self, image: HudImage) -> Option<(u32, u32)> {
        self.images.get(&image).map(|(_, size)| *size)
    }

    /// The HUD's view of the assets, to hand to `Hud::draw` with `size_of` as the size lookup.
    pub(crate) fn resources<'a>(
        &'a self,
        size_of: &'a dyn Fn(HudImage) -> Option<(u32, u32)>,
    ) -> HudResources<'a> {
        HudResources {
            numbers: self.numbers.as_ref(),
            messages: self.messages.as_ref(),
            image_size: size_of,
        }
    }

    /// Turn the HUD's frame (window pixels) into the renderer's commands (canvas units), appending to `out`.
    /// A command whose picture did not load is skipped.
    pub(crate) fn fill_frame(&self, hud: &HudFrame, canvas: &Canvas, out: &mut UiFrame) {
        push_hud_frame(
            hud,
            canvas,
            &|image| self.images.get(&image).map(|(handle, _)| *handle),
            out,
        );
    }
}

/// The 20 crosshair texture paths of `PlayerCrosshairs.rsc`, in the order the file lists them (empty when it
/// cannot be read).
fn crosshair_files(vfs: &dyn Vfs) -> Vec<String> {
    let Ok(path) = VfsPath::new(CROSSHAIRS) else {
        return Vec::new();
    };
    let Ok(bytes) = vfs.read(&path) else {
        return Vec::new();
    };
    match ResourceDatabase::from_bytes(&bytes) {
        Ok(db) => db
            .referenced_files()
            .into_iter()
            .filter(|f| f.to_ascii_lowercase().ends_with(".tex"))
            .map(str::to_owned)
            .collect(),
        Err(e) => {
            tracing::warn!(error = %e, "PlayerCrosshairs.rsc not read");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod vehicle_icon_tests {
    use super::vehicle_icon;

    /// T09-230: a ride's `mpp_ptxRideIcon` picks its picture by the file's name, whatever the case; a ride
    /// without one, or with another file, shows the element's own picture.
    #[test]
    fn a_ride_icon_is_found_by_its_file_name() {
        let raptor = "Content/SeriousSam2/Textures/Interface/Hud/Vehicles_Raptor.tex";
        assert_eq!(vehicle_icon(Some(raptor)), 1);
        let turret = "Content/SeriousSam2/Textures/Interface/Hud/Turret_MachineGun.tex";
        assert_eq!(vehicle_icon(Some(turret)), 7);
        assert_eq!(vehicle_icon(Some("Textures/Other.tex")), 0);
        assert_eq!(vehicle_icon(None), 0);
    }

    /// T10-039: a boss's `mpp_ptxBossIcon` picks its picture by the file's name; none or another file shows none.
    #[test]
    fn a_boss_picks_its_picture_by_the_files_name() {
        use super::boss_icon;
        let kwongo = "Content/SeriousSam2/Textures/Interface/Hud/Boss_Kwongo.tex";
        assert_eq!(boss_icon(Some(kwongo)), Some(3));
        assert_eq!(boss_icon(Some("Textures/Other.tex")), None);
        assert_eq!(boss_icon(None), None);
    }

    /// T09-246: a ride's `mpp_ptxRideAmmoIcon` picks its picture by the file's name; none or another file shows none.
    #[test]
    fn a_ride_ammunition_icon_is_found_by_its_file_name() {
        use super::ride_ammo_icon;
        let rockets = "Content/SeriousSam2/Textures/Interface/AmmoIcons/Copter_Rockets.tex";
        assert_eq!(ride_ammo_icon(Some(rockets)), Some(0));
        let arrows = "Content/SeriousSam2/Textures/Interface/AmmoIcons/Crossbow_Arrows.tex";
        assert_eq!(ride_ammo_icon(Some(arrows)), Some(1));
        assert_eq!(ride_ammo_icon(Some("Textures/Other.tex")), None);
        assert_eq!(ride_ammo_icon(None), None);
    }
}

#[cfg(test)]
mod older_game_tests {
    use super::*;
    use crate::level_session::GameData;
    use ss2_ui::hud::textfx::FxFont;

    /// The install as it was before its patches: a folder with links to the first archives.
    fn without_patches(dir: &std::path::Path) -> tempfile::TempDir {
        let older = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.to_ascii_lowercase().starts_with("all_pc_") {
                let to = older.path().join(&name);
                std::fs::hard_link(entry.path(), &to)
                    .or_else(|_| std::fs::copy(entry.path(), &to).map(|_| ()))
                    .unwrap();
            }
        }
        older
    }

    /// Data-gated (T10-220): a game without its patches has fonts, a sight and every picture of the HUD in the size the
    /// layouts are made for.
    #[test]
    fn a_game_without_patches_has_the_same_interface() {
        let dir = ss2_testkit::require_game_data!();
        let (full, folder) = (GameData::open(&dir).unwrap(), without_patches(&dir));
        let older = GameData::open(folder.path()).unwrap();
        assert!(is_older(older.vfs()) && !is_older(full.vfs()));

        let mut renderer = match Renderer::new_offscreen((64, 64)) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("skipped: no adapter: {e}");
                return;
            }
        };
        let of_full = HudAssets::load(&mut renderer, full.vfs());
        let mut of_older = HudAssets::load(&mut renderer, older.vfs());
        for (a, b) in [
            (&of_full.numbers, &of_older.numbers),
            (&of_full.messages, &of_older.messages),
        ] {
            let (a, b) = (a.as_ref().unwrap(), b.as_ref().unwrap());
            assert_eq!(a.line_height(), b.line_height());
            let (wide, narrow) = (a.width("New Game 0123"), b.width("New Game 0123"));
            let share = narrow as f32 / wide as f32;
            assert!((0.8..1.1).contains(&share), "{narrow} against {wide}");
        }
        let fonts = [HudImage::NumberFont, HudImage::MessageFont];
        let (mut compared, mut wrong) = (0, Vec::new());
        for (image, (_, size)) in &of_older.images {
            // Of the heads and the highlight the patch changed the shape as well: their height counts.
            if let Some(patched) = of_full
                .image_size(*image)
                .filter(|_| !fonts.contains(image))
            {
                compared += 1;
                if size.1 != patched.1 {
                    wrong.push((image, size, patched));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
        assert!(compared > 80, "{compared} pictures compared");
        let sight = of_older.usable_crosshair(&mut renderer, older.vfs(), 7);
        assert_eq!(sight, Some(0), "the one sight, whatever was chosen");
    }

    /// Data-gated (T08-191): the patches put a force field into `1_2` and only saved `1_1` again, so a guest without them can
    /// play the one with a patched host and not the other.
    #[test]
    fn the_mark_of_a_level_tells_the_versions_apart() {
        let dir = ss2_testkit::require_game_data!();
        let folder = without_patches(&dir);
        let mark = |dir: &std::path::Path, level: &str| {
            let game = GameData::open(dir).unwrap();
            let path = format!("content/serioussam2/levels/01_mdigbo/{level}/{level}.wld");
            let bytes = game.vfs().read(&VfsPath::new(&path).unwrap()).unwrap();
            let mut world = ss2_game::entities::GameplayWorld::new();
            world.spawn_level(&bytes).unwrap();
            world.level_mark()
        };
        let both = |level| (mark(&dir, level), mark(folder.path(), level));
        let (full, older) = both("1_1_jungle");
        assert_eq!(full, older);
        let (full, older) = both("1_2_approachingvillage");
        assert_ne!(full, older);
    }

    /// Data-gated (T10-220): the scale in a text effect's file is for the font the file names.
    #[test]
    fn a_line_is_as_large_as_its_own_font_makes_it() {
        let dir = ss2_testkit::require_game_data!();
        let folder = without_patches(&dir);
        let older = GameData::open(folder.path()).unwrap();
        let fx = crate::hud_text_fx::load(older.vfs()).choose_left.unwrap();
        assert_eq!(fx.font, FxFont::Messages);
        let height = fx.scale * MESSAGE_FONT.line as f32;
        assert!((height - 16.0).abs() < 0.01, "half of 32 texels: {height}");
    }
}

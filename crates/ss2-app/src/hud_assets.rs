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
/// Netricsa's own pictures (T10-008).
const NETRICSA: &str = "content/serioussam2/textures/interface/netricsa";
const AMMO: &str = "content/serioussam2/textures/interface/ammoicons";
const WEAPONS: &str = "content/serioussam2/textures/interface/weaponicons";
const NUMBER_FONT: &str = "content/serioussam2/fonts/seriouszurich_hd.fnt";
const MESSAGE_FONT: &str = "content/serioussam2/fonts/seriousverdana_hd.fnt";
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
                Ok(image) => assets.add_image(renderer, flat, &transpose(&image)),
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
        for (path, role, slot) in [
            (NUMBER_FONT, HudImage::NumberFont, true),
            (MESSAGE_FONT, HudImage::MessageFont, false),
        ] {
            match load_font(renderer, vfs, path, role) {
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
            Ok(image) => self.add_image_named(renderer, role, &image, Some(&texture_name(path))),
            Err(e) => tracing::warn!("HUD picture not loaded: {e}"),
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

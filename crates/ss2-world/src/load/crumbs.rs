//! Ground crumbs (T04-064, RFC 0013 amendment 14): the grass tufts and pebbles a crumbs entity scatters over a
//! model (`docs/re/projectile-classes.md` section 7.2 describes the classes; no spec describes the scatter yet, so
//! it is ported from the behaviour of the original's procedural renderer).
//!
//! The scatter, as the original does it:
//!
//! - The field's grid has the entity's **gap** as its step, on whole multiples of the gap in the target model's
//!   own frame (the layout's box, stretched by the model's stretch). Every grid point gets three random numbers
//!   `r0, r1, r2` in `[0, 1)`. The original takes them from its fixed random table by a number made from the
//!   point; here they come from a hash of the point's grid indices, so a level always scatters the same way.
//! - The point moves by `(2 r0 - 1) a` along x and `(2 r2 - 1) a` along z, `a = max(gap / 2 - margin, 0)`, and is
//!   dropped outside the layout. Its cell coordinates are taken half a cell back and clamped, so the four cells
//!   around it blend: the ground height (the cell's high 16 bits as a share of the box's height above its floor)
//!   and the shade (bits 8 to 15) are interpolated in both directions. A cell of height 0 has no ground: of a
//!   pair, the other cell's value stands in for it; where all four are 0 nothing grows.
//! - The bag is that of one of the four cells, picked by `r2` with the cells' bilinear weights; bag 255 (or one
//!   the configuration does not have) grows nothing. The kind is the first of the bag whose running sum of
//!   probabilities passes `r0`; past the sum (the bag's density) nothing grows.
//! - The crumb stands at the interpolated height plus the kind's offset, turned by `r1` of a full turn about the
//!   world's vertical axis (the target's own turn is not applied to it), stretched by the kind's size range at
//!   `r2`, coloured by the kind's gradient at `r0` times the shade (`colour × shade / 255`, the original's halved
//!   shade times its doubling colour multiply).
//!
//! The player's settings change both ([`CrumbSettings`], the original's crumbs level in its video options): the gap
//! is divided by the density bias (kept at least 0.01 m; the random margin is not scaled), and the draw distance and
//! fade length are multiplied by the distance bias.
//!
//! Which crumbs are drawn is the renderer's matter (distance, fade, the view's own factor on both); the crumbs are
//! grouped into square tiles here so it can skip far ones quickly.

use std::collections::BTreeMap;
use std::ops::Range;

use ss2_core::crew::{KEPT, in_order};
use ss2_core::math::Vec3;
use ss2_format_wld::{CrumbKind, Crumbs};
use ss2_render_api::Aabb;
use ss2_vfs::{Vfs, VfsPath};

use super::sky::srgb_to_linear;
use crate::scene::{Crumb, CrumbField, CrumbLight};

/// Where the original keeps the player's settings (the install's own `Sam2.ini`).
const SETTINGS_FILE: &str = "Content/SeriousSam2/Sam2.ini";

/// How many rows of a field's grid are scattered at a time.
const ROWS: usize = 16;

/// What the player's settings say about crumbs: the original's console variables, which its video options write
/// from the crumbs level (the highest level is a distance bias of 3 and a density bias of 1.25).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CrumbSettings {
    /// `crm_bAllowRendering`: whether crumbs are shown at all.
    pub rendering: bool,
    /// `crm_fDistanceBias`: multiplies the draw distance and the fade length.
    pub distance_bias: f32,
    /// `crm_fDensityBias`: divides the gap.
    pub density_bias: f32,
}

impl Default for CrumbSettings {
    /// The engine's own values, for an install without a settings file.
    fn default() -> Self {
        Self {
            rendering: true,
            distance_bias: 1.0,
            density_bias: 1.0,
        }
    }
}

impl CrumbSettings {
    /// The player's crumbs level where one is chosen, else what the options file says; on a phone the engine's own values, as the file
    /// is a PC's choice.
    pub(super) fn chosen(level: Option<u8>, vfs: &dyn Vfs) -> Self {
        Self::chosen_on(cfg!(target_os = "android"), level, vfs)
    }

    fn chosen_on(phone: bool, level: Option<u8>, vfs: &dyn Vfs) -> Self {
        match level {
            Some(level) => Self::for_level(level),
            None if phone => Self::default(),
            None => Self::read(vfs),
        }
    }

    /// What the original's video options write for their crumbs level: 0 none, 1 low, 2 optimal, 3 high, 4 and above
    /// maximum.
    pub(super) fn for_level(level: u8) -> Self {
        let (rendering, distance_bias, density_bias) = match level {
            0 => (false, 0.5, 0.5),
            1 => (true, 0.75, 0.666),
            2 => (true, 1.0, 1.0),
            3 => (true, 2.0, 1.1),
            _ => (true, 3.0, 1.25),
        };
        Self {
            rendering,
            distance_bias,
            density_bias,
        }
    }

    /// The settings in `vfs`'s options file; the defaults where it is missing or says nothing.
    pub(super) fn read(vfs: &dyn Vfs) -> Self {
        VfsPath::new(SETTINGS_FILE)
            .ok()
            .and_then(|path| vfs.read(&path).ok())
            .map_or_else(Self::default, |bytes| {
                Self::from_ini(&String::from_utf8_lossy(&bytes))
            })
    }

    fn from_ini(text: &str) -> Self {
        let value = |name| super::ini_number(text, name).filter(|v| v.is_finite());
        // The original keeps both biases in 0.2 to 5.
        let bias = |name| value(name).map_or(1.0, |v| v.clamp(0.2, 5.0));
        Self {
            rendering: value("crm_bAllowRendering").is_none_or(|v| v != 0.0),
            distance_bias: bias("crm_fDistanceBias"),
            density_bias: bias("crm_fDensityBias"),
        }
    }
}

/// The three random numbers of the grid point `(x, z)`, each in `[0, 1)`.
pub(super) fn random3(x: i64, z: i64) -> [f32; 3] {
    // SplitMix64 over the two indices: stable, well spread and cheap.
    let mut state = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (z as u64).rotate_left(32);
    let mut next = || {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut v = state;
        v = (v ^ (v >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        v = (v ^ (v >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        v ^= v >> 31;
        // 24 bits: exactly representable, always below 1.
        (v >> 40) as f32 / (1u64 << 24) as f32
    };
    [next(), next(), next()]
}

/// The colour of a gradient at `t` as `[r, g, b]` bytes: linear between the keys, the end keys' colours outside
/// them; white without keys.
pub(super) fn gradient_at(keys: &[(f32, u32)], t: f32) -> [f32; 3] {
    let rgb = |c: u32| {
        [
            ((c >> 16) & 0xFF) as f32,
            ((c >> 8) & 0xFF) as f32,
            (c & 0xFF) as f32,
        ]
    };
    let mut sorted: Vec<(f32, u32)> = keys.iter().copied().filter(|k| k.0.is_finite()).collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (Some(first), Some(last)) = (sorted.first(), sorted.last()) else {
        return [255.0; 3];
    };
    if t <= first.0 {
        return rgb(first.1);
    }
    if t >= last.0 {
        return rgb(last.1);
    }
    for w in sorted.windows(2) {
        let (a, b) = (w[0], w[1]);
        if t >= a.0 && t <= b.0 {
            let s = if b.0 > a.0 {
                (t - a.0) / (b.0 - a.0)
            } else {
                0.0
            };
            let (ca, cb) = (rgb(a.1), rgb(b.1));
            return [0, 1, 2].map(|i| ca[i] + (cb[i] - ca[i]) * s);
        }
    }
    rgb(last.1)
}

/// The light of a field: the stored colours as 0 to 1 and the direction it travels (the light's -Z).
fn light_of(c: &Crumbs) -> Option<CrumbLight> {
    let l = c.light?;
    let channels = |v: u32| [16, 8, 0].map(|s| ((v >> s) & 0xFF) as f32 / 255.0);
    let length = l.rotation.length();
    if !(length.is_finite() && length > 1e-6) {
        return None;
    }
    let direction = (l.rotation / length) * Vec3::NEG_Z;
    Some(CrumbLight {
        colour: channels(l.color),
        ambient: channels(l.ambient),
        direction: direction.normalize(),
    })
}

/// Of a pair of cell values whose ground heights are `ha` and `hb`: the value of each, the other's standing in
/// for one without ground.
fn stand_in(ha: f32, hb: f32, a: f32, b: f32) -> (f32, f32) {
    match (ha > 0.0, hb > 0.0) {
        (false, true) => (b, b),
        (true, false) => (a, a),
        _ => (a, b),
    }
}

/// Scatter one crumb field. `models[bag][kind]` is the scene model of each kind (`None`: not drawn) and
/// `radius[model]` the distance from a model's origin to the farthest corner of its bounds (for the tiles).
/// `None` (with the reason) when the field cannot be scattered: no layout, target or bags, a bad gap or a layout
/// whose cell count is not its width times its height.
pub(super) fn scatter(
    c: &Crumbs,
    settings: &CrumbSettings,
    models: &[Vec<Option<u32>>],
    radius: &[f32],
) -> Result<CrumbField, String> {
    let layout = c.layout.as_ref().ok_or("no layout")?;
    let target = c.target.ok_or("no target model")?;
    if c.bags.is_empty() {
        return Err("no bags".into());
    }
    let (w, h) = (layout.width as usize, layout.height as usize);
    if w == 0 || h == 0 || layout.cells.len() != w * h {
        return Err(format!(
            "a {}x{} layout with {} cells",
            layout.width,
            layout.height,
            layout.cells.len()
        ));
    }
    if !(c.gap.is_finite() && c.gap > 0.0) {
        return Err(format!("gap {}", c.gap));
    }
    let length = target.rotation.length();
    if !(length.is_finite() && length > 1e-6) || !target.translation.is_finite() {
        return Err("the target's placement is not usable".into());
    }
    let rotation = target.rotation / length;
    let a = layout.min * target.stretch;
    let b = layout.max * target.stretch;
    let (min, max) = (a.min(b), a.max(b));
    let size = max - min;
    if !(size.is_finite() && size.x > 0.0 && size.z > 0.0) {
        return Err(format!("a layout box of size {size}"));
    }
    let gap = (c.gap / settings.density_bias).max(0.01);
    let jitter = (gap * 0.5 - c.random_margin.max(0.0)).max(0.0);
    let (wf, hf) = (w as f32, h as f32);
    let cell = |i: usize, j: usize| layout.cells[j * w + i];
    let height_of = |v: u32| (v >> 16) as f32 / 65535.0 * size.y;
    let shade_of = |v: u32| ((v >> 8) & 0xFF) as f32;
    let tile_size = (c.max_distance * 0.5).clamp(8.0, 64.0);

    let x_range = (min.x / gap).floor() as i64 - 1..=(max.x / gap).ceil() as i64;
    let z_range = (min.z / gap).floor() as i64 - 1..=(max.z / gap).ceil() as i64;
    // Every grid point is on its own, so the threads of the load share the rows (T02-048); a large field took longer
    // than all the level's textures.
    let grow = |rows: &Range<i64>| {
        let mut crumbs: Vec<(i64, i64, Crumb)> = Vec::new();
        for (kz, kx) in rows
            .clone()
            .flat_map(|kz| x_range.clone().map(move |kx| (kz, kx)))
        {
            let [r0, r1, r2] = random3(kx, kz);
            let x = kx as f32 * gap + (2.0 * r0 - 1.0) * jitter;
            let z = kz as f32 * gap + (2.0 * r2 - 1.0) * jitter;
            let fx = (x - min.x) / size.x * wf;
            let fz = (z - min.z) / size.z * hf;
            if !(fx >= 0.0 && fx < wf && fz >= 0.0 && fz < hf) {
                continue;
            }
            let dx = (fx - 0.5).clamp(0.0, wf - 1.0);
            let dz = (fz - 0.5).clamp(0.0, hf - 1.0);
            let (i, j) = (dx.floor() as usize, dz.floor() as usize);
            let (i1, j1) = ((i + 1).min(w - 1), (j + 1).min(h - 1));
            let (tx, tz) = (dx - i as f32, dz - j as f32);
            let cells = [cell(i, j), cell(i1, j), cell(i, j1), cell(i1, j1)];
            let hs = cells.map(height_of);
            if hs.iter().all(|v| *v <= 0.0) {
                continue;
            }
            let ss = cells.map(shade_of);
            // Along x on both rows, then along z, a cell without ground taking its neighbour's values.
            let row = |p: usize, q: usize| {
                let (ha, hb) = stand_in(hs[p], hs[q], hs[p], hs[q]);
                let (sa, sb) = stand_in(hs[p], hs[q], ss[p], ss[q]);
                (ha + (hb - ha) * tx, sa + (sb - sa) * tx)
            };
            let (h0, s0) = row(0, 1);
            let (h1, s1) = row(2, 3);
            let (ga, gb) = stand_in(h0, h1, h0, h1);
            let (sa, sb) = stand_in(h0, h1, s0, s1);
            let ground = ga + (gb - ga) * tz;
            let shade = sa + (sb - sa) * tz;
            let weights = [
                (1.0 - tx) * (1.0 - tz),
                tx * (1.0 - tz),
                (1.0 - tx) * tz,
                tx * tz,
            ];
            let mut sum = 0.0;
            let pick = weights
                .iter()
                .position(|wgt| {
                    sum += wgt;
                    r2 < sum
                })
                .unwrap_or(3);
            let bag = (cells[pick] & 0xFF) as usize;
            let (Some(bag_kinds), Some(bag_models)) = (c.bags.get(bag), models.get(bag)) else {
                continue;
            };
            let mut sum = 0.0;
            let Some(k) = bag_kinds.kinds.iter().position(|k: &CrumbKind| {
                sum += k.probability;
                r0 < sum
            }) else {
                continue;
            };
            let kind = &bag_kinds.kinds[k];
            let Some(model) = bag_models.get(k).copied().flatten() else {
                continue;
            };
            let local = Vec3::new(x, min.y + ground + kind.height_offset, z);
            let position = rotation * local + target.translation;
            let scale = kind.size.0 + (kind.size.1 - kind.size.0) * r2;
            let tint = gradient_at(&kind.gradient, r0);
            let colour = tint.map(|t| srgb_to_linear((t * shade / 255.0 / 255.0).min(1.0)));
            if !(position.is_finite() && scale.is_finite() && scale != 0.0) {
                continue;
            }
            let tile = (
                (position.x / tile_size).floor() as i64,
                (position.z / tile_size).floor() as i64,
            );
            crumbs.push((
                tile.0,
                tile.1,
                Crumb {
                    model,
                    tile: 0,
                    position,
                    yaw: r1 * std::f32::consts::TAU,
                    scale,
                    colour,
                },
            ));
        }
        crumbs
    };
    let end = *z_range.end() + 1;
    let rows: Vec<Range<i64>> = z_range
        .step_by(ROWS)
        .map(|first| first..end.min(first + ROWS as i64))
        .collect();
    let mut crumbs = Vec::new();
    in_order(&rows, KEPT, grow, |_, mut grown| crumbs.append(&mut grown));
    crumbs.sort_by_key(|a| (a.0, a.1, a.2.model));
    let mut tile_ids: BTreeMap<(i64, i64), u32> = BTreeMap::new();
    let mut tiles: Vec<Aabb> = Vec::new();
    let mut out = Vec::with_capacity(crumbs.len());
    for (tx, tz, mut crumb) in crumbs {
        let reach = radius.get(crumb.model as usize).copied().unwrap_or(0.0) * crumb.scale.abs();
        let lo = crumb.position - Vec3::splat(reach);
        let hi = crumb.position + Vec3::splat(reach);
        let id = *tile_ids.entry((tx, tz)).or_insert_with(|| {
            tiles.push(Aabb { min: lo, max: hi });
            u32::try_from(tiles.len() - 1).unwrap_or(u32::MAX)
        });
        let t = &mut tiles[id as usize];
        t.min = t.min.min(lo);
        t.max = t.max.max(hi);
        crumb.tile = id;
        out.push(crumb);
    }
    let distance = c.max_distance.max(0.0);
    Ok(CrumbField {
        max_distance: distance * settings.distance_bias,
        fade_length: c.fade_length.clamp(0.0, distance) * settings.distance_bias,
        light: light_of(c),
        vis_box: c.vis_box,
        tiles,
        crumbs: out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_core::math::Quat;
    use ss2_format_wld::{CrumbBag, CrumbLayout, CrumbTarget};

    fn kind(probability: f32) -> CrumbKind {
        CrumbKind {
            weight: probability,
            probability,
            height_offset: 0.0,
            color: 0xFFFF_FFFF,
            size: (1.0, 2.0),
            gradient: vec![(0.0, 0xFF80_8080), (1.0, 0xFF80_8080)],
            model: Some("a.mdl".into()),
        }
    }

    /// A 2x2 m layout of 4x4 cells at height share `height`, shade 255, all in bag 0 of density 1.
    fn field(height: u16, gap: f32) -> Crumbs {
        let cell = u32::from(height) << 16 | 0xFF << 8;
        Crumbs {
            vis_box: None,
            serial: 1,
            name: String::new(),
            gap,
            random_margin: 0.0,
            max_distance: 30.0,
            fade_length: 5.0,
            bags: vec![CrumbBag {
                value_1: 4,
                density: 1.0,
                kinds: vec![kind(1.0)],
            }],
            layout: Some(CrumbLayout {
                min: Vec3::new(0.0, 0.0, 0.0),
                max: Vec3::new(2.0, 10.0, 2.0),
                width: 4,
                height: 4,
                tiles: (1, 1),
                cells: vec![cell; 16],
            }),
            target: Some(CrumbTarget {
                rotation: Quat::IDENTITY,
                translation: Vec3::new(100.0, 5.0, 0.0),
                stretch: Vec3::ONE,
            }),
            light: None,
        }
    }

    fn plain(
        c: &Crumbs,
        models: &[Vec<Option<u32>>],
        radius: &[f32],
    ) -> Result<CrumbField, String> {
        scatter(c, &CrumbSettings::default(), models, radius)
    }

    #[test]
    fn the_settings_come_from_the_options_file() {
        let ini =
            "crm_fDistanceBias = 3;\r\ncrm_fDensityBias = 1.25;\r\ncrm_bAllowRendering = 1;\r\n";
        assert_eq!(
            CrumbSettings::from_ini(ini),
            CrumbSettings {
                rendering: true,
                distance_bias: 3.0,
                density_bias: 1.25,
            }
        );
        // The engine's defaults without them; the biases are kept in 0.2 to 5.
        assert_eq!(CrumbSettings::from_ini(""), CrumbSettings::default());
        // The five levels of the video options.
        assert!(!CrumbSettings::for_level(0).rendering);
        assert_eq!(CrumbSettings::for_level(2), CrumbSettings::default());
        let most = CrumbSettings::for_level(4);
        assert_eq!((most.distance_bias, most.density_bias), (3.0, 1.25));
        assert_eq!(CrumbSettings::for_level(9), most);
        let biases = |s: CrumbSettings| (s.distance_bias, s.density_bias);
        assert_eq!(biases(CrumbSettings::for_level(1)), (0.75, 0.666));
        assert_eq!(biases(CrumbSettings::for_level(3)), (2.0, 1.1));
        // A chosen level beats the install's file; without one the file decides.
        let mut vfs = ss2_vfs::MemoryVfs::new();
        vfs.insert(SETTINGS_FILE, b"crm_fDistanceBias = 3;".to_vec())
            .unwrap();
        assert_eq!(CrumbSettings::chosen(None, &vfs).distance_bias, 3.0);
        assert_eq!(CrumbSettings::chosen(Some(2), &vfs).distance_bias, 1.0);
        // T04-194: a phone that plays in place reads the folder of a PC; what the player chose on it counts.
        let on_a_phone = |level| CrumbSettings::chosen_on(true, level, &vfs);
        assert_eq!(on_a_phone(None), CrumbSettings::default());
        assert_eq!(on_a_phone(Some(4)).distance_bias, 3.0);
        let out = CrumbSettings::from_ini(
            "crm_fDistanceBias=10;\ncrm_fDensityBias=0.01;\ncrm_bAllowRendering=0;",
        );
        assert_eq!((out.distance_bias, out.density_bias), (5.0, 0.2));
        assert!(!out.rendering);
    }

    #[test]
    fn the_biases_scale_the_gap_and_the_draw_distance() {
        let models = [vec![Some(0)]];
        let one = plain(&field(100, 0.2), &models, &[0.0]).unwrap();
        let settings = CrumbSettings {
            rendering: true,
            distance_bias: 3.0,
            density_bias: 2.0,
        };
        let two = scatter(&field(100, 0.2), &settings, &models, &[0.0]).unwrap();
        // Half the gap: about four times as many in the same box.
        let ratio = two.crumbs.len() as f32 / one.crumbs.len() as f32;
        assert!((ratio - 4.0).abs() < 0.5, "{ratio}");
        assert_eq!(two.max_distance, 90.0);
        assert_eq!(two.fade_length, 15.0);
    }

    #[test]
    fn random_numbers_are_stable_and_in_range() {
        assert_eq!(random3(3, -7), random3(3, -7));
        assert_ne!(random3(3, -7), random3(-7, 3));
        let mut sum = 0.0;
        for x in -50..50 {
            for z in -50..50 {
                for r in random3(x, z) {
                    assert!((0.0..1.0).contains(&r));
                    sum += f64::from(r);
                }
            }
        }
        let mean = sum / 30_000.0;
        assert!((mean - 0.5).abs() < 0.01, "{mean}");
    }

    #[test]
    fn crumbs_stand_on_the_layout_in_the_targets_frame() {
        let f = plain(&field(32768, 0.25), &[vec![Some(7)]], &[0.0; 8]).unwrap();
        // 8x8 grid points fall in the 2x2 m box with a 0.25 m gap (the jitter keeps them in it or drops them).
        assert!(
            f.crumbs.len() > 40 && f.crumbs.len() <= 81,
            "{}",
            f.crumbs.len()
        );
        for c in &f.crumbs {
            assert_eq!(c.model, 7);
            assert!((c.position.y - (5.0 + 10.0 * 32768.0 / 65535.0)).abs() < 1e-3);
            assert!(c.position.x >= 100.0 && c.position.x < 102.0);
            assert!((1.0..=2.0).contains(&c.scale));
            // Grey 128 times full shade, made linear.
            assert!((c.colour[0] - srgb_to_linear(128.0 / 255.0)).abs() < 1e-3);
        }
        assert_eq!(f.max_distance, 30.0);
        assert_eq!(f.fade_length, 5.0);
    }

    #[test]
    fn no_ground_no_bag_or_no_model_grows_nothing() {
        assert!(
            plain(&field(0, 0.25), &[vec![Some(0)]], &[0.0])
                .unwrap()
                .crumbs
                .is_empty()
        );
        let mut none = field(100, 0.25);
        if let Some(l) = none.layout.as_mut() {
            l.cells.iter_mut().for_each(|c| *c |= 0xFF);
        }
        assert!(
            plain(&none, &[vec![Some(0)]], &[0.0])
                .unwrap()
                .crumbs
                .is_empty()
        );
        assert!(
            plain(&field(100, 0.25), &[vec![None]], &[0.0])
                .unwrap()
                .crumbs
                .is_empty()
        );
    }

    #[test]
    fn a_bag_grows_by_its_density() {
        let mut half = field(100, 0.05);
        half.bags[0].kinds = vec![kind(0.25), kind(0.25)];
        let f = plain(&half, &[vec![Some(0), Some(1)]], &[0.0, 0.0]).unwrap();
        let points = 40.0 * 40.0;
        let share = f.crumbs.len() as f32 / points;
        assert!((share - 0.5).abs() < 0.05, "{share}");
        let first = f.crumbs.iter().filter(|c| c.model == 0).count() as f32;
        assert!((first / f.crumbs.len() as f32 - 0.5).abs() < 0.06);
    }

    #[test]
    fn crumbs_are_sorted_by_tile_and_tiles_hold_them() {
        let mut big = field(100, 0.5);
        if let Some(l) = big.layout.as_mut() {
            l.max = Vec3::new(60.0, 10.0, 60.0);
        }
        let f = plain(&big, &[vec![Some(0)]], &[0.5]).unwrap();
        assert!(f.tiles.len() > 1);
        assert!(f.crumbs.windows(2).all(|w| w[0].tile <= w[1].tile));
        for c in &f.crumbs {
            let t = f.tiles[c.tile as usize];
            assert!(c.position.cmpge(t.min).all() && c.position.cmple(t.max).all());
        }
    }

    #[test]
    fn a_gradient_is_interpolated_and_held_at_its_ends() {
        let keys = [(0.5, 0xFF00_0000), (0.0, 0xFF00_00FF)];
        assert_eq!(gradient_at(&keys, -1.0), [0.0, 0.0, 255.0]);
        assert_eq!(gradient_at(&keys, 0.25), [0.0, 0.0, 127.5]);
        assert_eq!(gradient_at(&keys, 0.9), [0.0, 0.0, 0.0]);
        assert_eq!(gradient_at(&[], 0.3), [255.0; 3]);
    }

    #[test]
    fn a_field_without_layout_or_target_is_refused() {
        let mut f = field(100, 0.5);
        f.layout = None;
        assert!(plain(&f, &[vec![Some(0)]], &[0.0]).is_err());
        let mut f = field(100, 0.5);
        f.target = None;
        assert!(plain(&f, &[vec![Some(0)]], &[0.0]).is_err());
    }
}

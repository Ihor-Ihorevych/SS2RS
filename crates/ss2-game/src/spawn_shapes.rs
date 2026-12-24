//! Where and how a spawner's spawnees appear (roadmap T09-075; spec `docs/re/spawner-spawn-side.md`
//! sections 3, 4, 9 and 10): the formations that place spawnee number `index` of `count`, the
//! launchers that give it a velocity, the multi-spawner's weighted template choice and the upright
//! placement, as pure functions on plain numbers. `entities_spawners` resolves a level's objects
//! into these types and calls them.
//!
//! **The random table.** The original draws its "random" numbers (the perturbed slot order, the
//! cone launcher, the ring of a pie slice or rectangle formation) from a table of 1,024 entries of
//! three floats that it fills **differently on every start of the game** (the seed is the CPU's time
//! stamp, spec section 10). Nothing the table feeds is reproducible between runs there; here the
//! table is [`SpawnTable::new`] with a fixed seed, a stream of its own that nothing else draws
//! from, so the same level always places its spawnees the same way (simulation determinism). The
//! formations the table does not feed (line, V, markers without the randomise flag) are exact.

use ss2_core::math::{Quat, Vec3};
use ss2_sim::EntityId;

/// The seed of the world's [`SpawnTable`] (**Chosen**: any constant; the original's is the CPU time
/// stamp).
pub const SPAWN_TABLE_SEED: u32 = 0x2F6E_2B15;

/// The entries of the random table (`rtGetCountOfRandomTableEntries` is 1,023: the index is masked).
const TABLE_ENTRIES: usize = 1024;

/// A position and orientation: the spawn origin, a marker, a formation's result.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Placement {
    /// The orientation.
    pub rotation: Quat,
    /// The position.
    pub position: Vec3,
}

impl Placement {
    /// A point with no rotation.
    #[must_use]
    pub fn at(position: Vec3) -> Self {
        Self {
            rotation: Quat::IDENTITY,
            position,
        }
    }

    /// `offset` in this placement's own frame (x right, y up, **forward is -z**) as a world point.
    #[must_use]
    pub fn local_point(&self, offset: Vec3) -> Vec3 {
        self.position + self.rotation * offset
    }
}

/// The table of random numbers (module docs): 1,024 entries of three fractions in `[0, 1)`.
#[derive(Default, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SpawnTable {
    entries: Vec<[f32; 3]>,
}

/// A small 32-bit generator (xorshift): the table's own and the "fresh random" stream's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SpawnRng(u32);

impl SpawnRng {
    /// A generator from `seed` (0 is replaced: xorshift never leaves 0).
    #[must_use]
    pub const fn new(seed: u32) -> Self {
        Self(if seed == 0 { 0x9E37_79B9 } else { seed })
    }

    /// The next fraction in `[0, 1)` (24 bits, so an `f32` holds it exactly).
    pub fn next_fraction(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x >> 8) as f32 / 16_777_216.0
    }
}

impl SpawnTable {
    /// The table the generator `seed` fills.
    #[must_use]
    pub fn new(seed: u32) -> Self {
        let mut rng = SpawnRng::new(seed);
        let entries = (0..TABLE_ENTRIES)
            .map(|_| {
                [
                    rng.next_fraction(),
                    rng.next_fraction(),
                    rng.next_fraction(),
                ]
            })
            .collect();
        Self { entries }
    }

    /// Entry `index` (masked to the table).
    #[must_use]
    pub fn entry(&self, index: usize) -> [f32; 3] {
        self.entries[index & (TABLE_ENTRIES - 1)]
    }

    /// The entry a formation or launcher reads for spawnee `index` of a spawner with random base
    /// `rnd`: `round(1023 * rnd) + index`, wrapped.
    #[must_use]
    pub fn entry_for(&self, rnd: f32, index: usize) -> [f32; 3] {
        self.entry(base_of(rnd) + index)
    }

    /// `PERTURB(seed, i, n)` (`rtGetPerturbedIndex`, spec section 10): the `i`-th of the list
    /// `0..n` after a seeded shuffle, so a slot order that depends on `(seed, n)` only. `i` at or
    /// past `n` is returned unchanged.
    #[must_use]
    pub fn perturbed_index(&self, seed: f32, i: usize, n: usize) -> usize {
        if n == 0 || i >= n {
            return i;
        }
        let base = base_of(seed);
        let mut list: Vec<usize> = (0..n).collect();
        for k in 0..n.saturating_sub(1) {
            let r = self.entry(base + k)[0];
            let j = (k + 1 + (r * (n - k) as f32).round() as usize).min(n - 1);
            list.swap(k, j);
        }
        list[i]
    }
}

/// `round(1023 * rnd)`, with `rnd` clamped to `[0, 1]`.
fn base_of(rnd: f32) -> usize {
    (1023.0 * rnd.clamp(0.0, 1.0)).round() as usize
}

/// What a placement or a launch reads besides its own numbers: the world's random table, the
/// spawner's random base (`ep_fRndBase`), the position of the player nearest the spawner and the
/// world's gravity.
#[derive(Clone, Copy, Debug)]
pub struct SpawnCtx<'a> {
    /// The random table.
    pub table: &'a SpawnTable,
    /// The spawner's random base, in `[0, 1)`.
    pub rnd: f32,
    /// The player nearest the spawner (`samGetClosestPlayer`, any distance), if any.
    pub closest: Option<Vec3>,
    /// The world's gravity, metres per second squared.
    pub gravity: f32,
}

/// A formation's shape (spec section 3). Lengths and radii in metres, angles in degrees.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Shape {
    /// `CLineFormation`: along local x, `length` long, centred on the origin.
    Line {
        /// `.1`.
        length: f32,
    },
    /// `CVFormation`: a V whose apex is the origin, arms of `length` opening forwards.
    V {
        /// `.1`.
        length: f32,
        /// `.2`: the opening angle.
        angle: f32,
    },
    /// `CPieSliceFormation`: an arc of a ring.
    PieSlice {
        /// `.1`.
        inner: f32,
        /// `.2`.
        outer: f32,
        /// `.3`: the angle of the slice.
        width: f32,
    },
    /// `CRectFormation`: the perimeter of rectangle A, pulled towards rectangle B by a table value.
    Rect {
        /// `.1`: rectangle A's width (x).
        width_a: f32,
        /// `.2`: rectangle B's width.
        width_b: f32,
        /// `.3`: rectangle A's depth (z).
        depth_a: f32,
        /// `.4`: rectangle B's depth.
        depth_b: f32,
    },
    /// `CMarkersFormation`: the placements of marker entities.
    Markers(MarkerList),
}

/// `CWeightedFormationMarkers`: the markers of a formation or markers launcher.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MarkerList {
    /// The markers that exist, in list order, with their weights (a marker whose entity is missing
    /// is not here: the original skips it too). The placement is where the level put the marker.
    pub items: Vec<(Placement, u32)>,
    /// For each item, the marker entity when the data parents it to a mover (T09-691): the
    /// marker goes where the mover carries it, so its placement is read from the entity when a
    /// spawnee is placed ([`Self::moved`]). Empty (or shorter than `items`) for a list whose
    /// markers stand still.
    pub follow: Vec<Option<EntityId>>,
    /// For each item, the marker's own formation (T09-114; `CFormationMarkerEntity.2`, 70 markers):
    /// the spawnees that picked the marker are spread by it ([`Self::spread`]). Empty (or shorter
    /// than `items`) for a list whose markers have none.
    pub own: Vec<Option<Box<Formation>>>,
    /// `.2`: permute the slot order.
    pub randomise: bool,
    /// `wfm_bClosestToPlayer`.
    pub closest_to_player: bool,
}

impl MarkerList {
    /// This list with the markers a mover carries ([`Self::follow`]) at the placement `now` gives
    /// for their entities (a marker that `now` does not know stays where it was), or `None` when
    /// no marker of the list follows anything.
    #[must_use]
    pub fn moved(&self, now: &dyn Fn(EntityId) -> Option<Placement>) -> Option<Self> {
        if self.follow.iter().all(Option::is_none) {
            return None;
        }
        let mut list = self.clone();
        for (item, entity) in list.items.iter_mut().zip(&self.follow) {
            if let Some(at) = entity.and_then(now) {
                item.0 = at;
            }
        }
        Some(list)
    }

    /// `PickItem(RND, index, count)`: the item for spawnee `index` of `count`, or `None` with no
    /// marker. The slots are the weights laid end to end, at most `count` of them: **with fewer
    /// than the total weight only the first `count` slots are reachable**.
    #[must_use]
    pub fn pick(&self, table: &SpawnTable, rnd: f32, index: usize, count: usize) -> Option<usize> {
        let total: u32 = self.items.iter().map(|(_, w)| *w).sum();
        if total == 0 {
            return None;
        }
        let n = (total as usize).min(count).max(1);
        let mut slot = index % n;
        if self.randomise {
            slot = table.perturbed_index(rnd, slot, n);
        }
        let mut running = 0usize;
        for (i, (_, w)) in self.items.iter().enumerate() {
            running += *w as usize;
            if running > slot {
                return Some(i);
            }
        }
        None
    }

    /// The marker spawnee `index` of `count` is placed at, `closest` being the position of the
    /// player nearest the spawner (used by the closest-to-player flag: the marker nearest to them
    /// whatever the index).
    #[must_use]
    pub fn placement(
        &self,
        table: &SpawnTable,
        rnd: f32,
        index: usize,
        count: usize,
        closest: Option<Vec3>,
    ) -> Option<Placement> {
        if self.closest_to_player
            && let Some(player) = closest
        {
            return self.items.iter().map(|(p, _)| *p).min_by(|a, b| {
                (a.position - player)
                    .length_squared()
                    .total_cmp(&(b.position - player).length_squared())
            });
        }
        self.pick(table, rnd, index, count).map(|i| self.items[i].0)
    }

    /// [`Self::placement`] with the picked marker's own formation (T09-114): the spawnees that
    /// picked the same marker are spread by it, around the marker's placement, in the order of
    /// their indices (`group`: how many of the `count` indices picked the marker, `rank`: this
    /// one's position among them). A marker without a formation gives its own placement.
    pub fn spread(
        &self,
        ctx: &SpawnCtx,
        fresh: &mut SpawnRng,
        index: usize,
        count: usize,
    ) -> Option<Placement> {
        let pick = |i: usize| {
            if self.closest_to_player
                && let Some(player) = ctx.closest
            {
                return self
                    .items
                    .iter()
                    .enumerate()
                    .min_by(|a, b| {
                        (a.1.0.position - player)
                            .length_squared()
                            .total_cmp(&(b.1.0.position - player).length_squared())
                    })
                    .map(|(n, _)| n);
            }
            self.pick(ctx.table, ctx.rnd, i, count)
        };
        let item = pick(index)?;
        let at = self.items[item].0;
        let Some(Some(own)) = self.own.get(item) else {
            return Some(at);
        };
        let group = (0..count).filter(|&j| pick(j) == Some(item)).count().max(1);
        let rank = (0..index.min(count))
            .filter(|&j| pick(j) == Some(item))
            .count();
        Some(own.placement(ctx, fresh, at, rank, group))
    }
}

/// A formation: a [`Shape`] and the flags of `CFormation` (spec section 3).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Formation {
    /// The shape.
    pub shape: Shape,
    /// `CFormation.1`: reverse the order.
    pub reverse: bool,
    /// `CFormation.3`: turn the spawnee by half a turn; its position is unchanged.
    #[serde(default)]
    pub turned: bool,
    /// `CFormation.2`: permute the index (not for markers, which permute inside their list).
    pub permute: bool,
    /// `CFormation.5`: ignore the index and take fresh random numbers.
    pub random: bool,
}

/// The distance between two places of a group for an enemy of each size class (`mpp_esEnemySize`, 0
/// to 5), metres, and the one for any other value.
const PLACE_SPACING: ([f32; 6], f32) = ([1.0, 3.0, 5.0, 10.0, 20.0, 50.0], 10.0);
/// The most places one side or arc of a formation counts.
const MOST_PLACES: i32 = 100;

impl Shape {
    /// How many places the shape has for enemies of size class `size`: the group a multiplied spawner
    /// makes into it (T09-817, `docs/re/mechanism-classes-spawners.md` section 6).
    #[must_use]
    pub fn places(&self, size: u8) -> u32 {
        let spacing = *PLACE_SPACING
            .0
            .get(usize::from(size))
            .unwrap_or(&PLACE_SPACING.1);
        // The original cuts the fraction off and holds every count to 1..=100.
        let fit = |share: f32| (share as i32).clamp(1, MOST_PLACES) as u32;
        match self {
            Self::Line { length } => fit(length / spacing) + 1,
            Self::V { length, .. } => 2 * fit(length / spacing) + 1,
            Self::PieSlice {
                inner,
                outer,
                width,
            } => fit((outer - inner) / spacing * (width * 0.05)) + 1,
            // The second rectangle's sides.
            Self::Rect {
                width_b, depth_b, ..
            } => 2 * (fit(width_b / spacing) + fit(depth_b / spacing)),
            Self::Markers(list) => list.items.len() as u32,
        }
    }
}

impl Formation {
    /// This formation with its markers at the placements `now` gives ([`MarkerList::moved`]), or
    /// `None` when it has no marker that follows a mover.
    #[must_use]
    pub fn moved(&self, now: &dyn Fn(EntityId) -> Option<Placement>) -> Option<Self> {
        let Shape::Markers(list) = &self.shape else {
            return None;
        };
        Some(Self {
            shape: Shape::Markers(list.moved(now)?),
            ..self.clone()
        })
    }

    /// The placement of spawnee `index` of `count` around `base` (the spawner's origin), for a
    /// spawner with random base `rnd`. `closest` is the position of the player nearest the
    /// spawner, `fresh` the generator behind the "random" flag. The orientation is the base's,
    /// turned by half a turn with [`Self::turned`]; the position is the base's plus the shape's
    /// offset turned by the base orientation.
    pub fn placement(
        &self,
        ctx: &SpawnCtx,
        fresh: &mut SpawnRng,
        base: Placement,
        index: usize,
        count: usize,
    ) -> Placement {
        let (table, rnd) = (ctx.table, ctx.rnd);
        let count = count.max(1);
        if let Shape::Markers(list) = &self.shape {
            let mut i = index % count;
            if self.reverse {
                i = count - 1 - i;
            }
            return list.spread(ctx, fresh, i, count).unwrap_or(base);
        }
        let mut i = index % count;
        if self.reverse {
            i = count - 1 - i;
        }
        if self.permute {
            i = table.perturbed_index(rnd, i, count);
        }
        let line_s = if self.random {
            fresh.next_fraction()
        } else if count == 1 {
            0.5
        } else {
            i as f32 / (count - 1) as f32
        };
        let ring_u = if self.random {
            fresh.next_fraction()
        } else {
            table.entry_for(rnd, i)[0]
        };
        let offset = match self.shape {
            Shape::Line { length } => Vec3::new((line_s - 0.5) * length, 0.0, 0.0),
            Shape::V { length, angle } => {
                let a = (angle * 0.5).to_radians();
                let (sin, cos) = a.sin_cos();
                if line_s < 0.5 {
                    (1.0 - 2.0 * line_s) * length * Vec3::new(-sin, 0.0, -cos)
                } else {
                    (2.0 * line_s - 1.0) * length * Vec3::new(sin, 0.0, -cos)
                }
            }
            Shape::PieSlice {
                inner,
                outer,
                width,
            } => {
                let radius = inner + (outer - inner) * ring_u;
                let angle = ((line_s - 0.5) * width).to_radians();
                Vec3::new(angle.sin() * radius, 0.0, -angle.cos() * radius)
            }
            Shape::Rect {
                width_a,
                width_b,
                depth_a,
                depth_b,
            } => {
                let s = if self.random {
                    line_s
                } else {
                    i as f32 / count as f32
                };
                let (ax, az) = perimeter(s, depth_a, width_a);
                let (bx, bz) = perimeter(s, depth_b, width_b);
                Vec3::new(ax + ring_u * (bx - ax), 0.0, az + ring_u * (bz - az))
            }
            Shape::Markers(_) => Vec3::ZERO,
        };
        let rotation = if self.turned {
            base.rotation * Quat::from_rotation_y(std::f32::consts::PI)
        } else {
            base.rotation
        };
        Placement {
            rotation,
            position: base.local_point(offset),
        }
    }
}

/// `Perim(s, depth, width)` of the rectangle formation: a point on the perimeter of a rectangle
/// centred on the origin, walked from the middle of the rear edge (z = +depth/2) towards -x, each
/// quarter of `s` on one edge whatever its length (spec section 3).
fn perimeter(s: f32, depth: f32, width: f32) -> (f32, f32) {
    let s = s.rem_euclid(1.0);
    if s < 0.125 {
        (-4.0 * s * width, depth * 0.5)
    } else if s < 0.375 {
        (-width * 0.5, depth * 0.5 - 4.0 * (s - 0.125) * depth)
    } else if s < 0.625 {
        (-width * 0.5 + 4.0 * (s - 0.375) * width, -depth * 0.5)
    } else if s < 0.875 {
        (width * 0.5, -depth * 0.5 + 4.0 * (s - 0.625) * depth)
    } else {
        (width * 0.5 - 4.0 * (s - 0.875) * width, depth * 0.5)
    }
}

/// A launcher (spec section 4): what velocity a spawnee leaves the origin with.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Launcher {
    /// `SRelativeRandomConeLauncher`: a random heading, pitch and speed from one table entry,
    /// turned by the origin's orientation.
    Cone {
        /// `.1`, degrees.
        min_pitch: f32,
        /// `.2`, degrees.
        max_pitch: f32,
        /// `.3`: the heading varies by +-half of it, degrees.
        angle_h: f32,
        /// `.4`.
        min_velocity: f32,
        /// `.5`.
        max_velocity: f32,
    },
    /// `SMarkersLauncher`: a free-fall throw to the marker its list picks.
    Markers {
        /// `ml_fLaunchPower`.
        power: f32,
        /// The markers.
        list: MarkerList,
    },
}

impl Launcher {
    /// This launcher with its markers at the placements `now` gives ([`MarkerList::moved`]), or
    /// `None` when it has no marker that follows a mover.
    #[must_use]
    pub fn moved(&self, now: &dyn Fn(EntityId) -> Option<Placement>) -> Option<Self> {
        match self {
            Self::Markers { power, list } => Some(Self::Markers {
                power: *power,
                list: list.moved(now)?,
            }),
            Self::Cone { .. } => None,
        }
    }

    /// The launch velocity of spawnee `index` of `count` from `origin`, at `pitch` radians for a
    /// markers launcher. Zero when a markers launcher has no marker
    /// or no throw reaches it.
    #[must_use]
    pub fn velocity(
        &self,
        ctx: &SpawnCtx,
        origin: Placement,
        pitch: f32,
        index: usize,
        count: usize,
    ) -> Vec3 {
        let (table, rnd, closest, gravity) = (ctx.table, ctx.rnd, ctx.closest, ctx.gravity);
        match self {
            Self::Cone {
                min_pitch,
                max_pitch,
                angle_h,
                min_velocity,
                max_velocity,
            } => {
                let [r1, r2, r3] = table.entry_for(rnd, index);
                let heading = ((r1 - 0.5) * angle_h).to_radians();
                let pitch = (min_pitch + (max_pitch - min_pitch) * r2).to_radians();
                let speed = min_velocity + (max_velocity - min_velocity) * r3;
                let local =
                    Quat::from_rotation_y(heading) * Quat::from_rotation_x(pitch) * Vec3::NEG_Z;
                origin.rotation * local * speed
            }
            Self::Markers { power, list } => {
                let Some(target) = list.placement(table, rnd, index, count, closest) else {
                    return Vec3::ZERO;
                };
                throw_to(origin.position, target.position, pitch, gravity) * *power
            }
        }
    }
}

/// The velocity of a free-fall throw from `from` that lands on `to`, launched at `pitch` above the
/// horizontal; zero when none exists (target too close, or above the throw's reach).
#[must_use]
pub fn throw_to(from: Vec3, to: Vec3, pitch: f32, gravity: f32) -> Vec3 {
    let flat = Vec3::new(to.x - from.x, 0.0, to.z - from.z);
    let d = flat.length();
    let h = to.y - from.y;
    let (sin, cos) = pitch.sin_cos();
    let denominator = 2.0 * cos * cos * (d * (sin / cos) - h);
    if d < 1e-4 || denominator <= 1e-6 || gravity <= 0.0 {
        return Vec3::ZERO;
    }
    let speed = (gravity * d * d / denominator).sqrt();
    let direction = flat / d;
    direction * (speed * cos) + Vec3::Y * (speed * sin)
}

/// `GetPropertiesToSpawn(index, count)`: the index of the template spawnee `index` of `count`
/// takes (spec section 10). `weights` are those of the templates that exist and are marked as
/// multi-spawner templates, in list order; `randomise` is `ep_bRandomizeTemplateOrder` and `rnd`
/// the multi-spawner's own `ep_fRndBase`. With `count` below the total weight only the first
/// templates are reachable.
#[must_use]
pub fn choose_template(
    table: &SpawnTable,
    weights: &[u32],
    randomise: bool,
    rnd: f32,
    index: usize,
    count: usize,
) -> Option<usize> {
    let total: u32 = weights.iter().sum();
    if total == 0 {
        return None;
    }
    let n = (total as usize).min(count).max(1);
    let mut slot = index % n;
    if randomise {
        slot = table.perturbed_index(rnd, slot, n);
    }
    let mut running = 0usize;
    for (i, w) in weights.iter().enumerate() {
        running += *w as usize;
        if running > slot {
            return Some(i);
        }
    }
    None
}

/// The upright placement of a spawnee (spec section 9): the orientation reduced to its heading, so
/// a spawnee always stands upright facing where the origin faces. A forward axis that points
/// straight up or down has no heading, which counts as 0.
#[must_use]
pub fn upright(rotation: Quat) -> Quat {
    let forward = rotation * Vec3::NEG_Z;
    if forward.x.abs() + forward.z.abs() < 1e-5 {
        return Quat::IDENTITY;
    }
    Quat::from_rotation_y((-forward.x).atan2(-forward.z))
}

#[cfg(test)]
#[path = "spawn_shapes_tests.rs"]
mod tests;

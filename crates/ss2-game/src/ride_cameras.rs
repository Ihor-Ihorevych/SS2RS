//! The cameras behind a ride and behind the player (`Databases/Cameras.rsc`, `docs/re/camera-tables.md`).
//!
//! T13-003d: they are read from the file, so that a mod's cameras are used (Renovation's camera behind the player
//! comes nearer as they look up or down). The game's own table is in code too ([`RideCamera::named`]): for a session
//! without the file, and because a saved game holds the graphs. Those of the game's own file differ from the table's
//! in the last digits only, and [`Cameras::read`] gives the table's then, so a build that knows only the table reads
//! the save.

use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_format_rsc::{Camera, ResourceDatabase};
use ss2_vfs::{Vfs, VfsPath};

/// The file with the cameras.
pub const CAMERAS: &str = "Content/SeriousSam2/Databases/Cameras.rsc";

/// The most points a graph of a saved game may have (the longest in the game's file has 12).
const MOST_POINTS: usize = 256;

/// How far a value of the file may be from the table's and still be the same one, of its size: the table was
/// written down with six digits.
const SAME: f32 = 2e-5;

/// A distance over the pitch: points of (pitch in degrees, metres) joined by straight lines and held flat past the
/// ends (a constant graph has one point).
type Graph = Arc<[(f32, f32)]>;

/// A camera of `Databases/Cameras.rsc`: the pitch range (`cc_fMinPitch`/`cc_fMaxPitch`) and the distances behind and
/// above the target as graphs over the pitch.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RideCamera {
    /// Lowest look, radians.
    pub min_pitch: f32,
    /// Highest look, radians.
    pub max_pitch: f32,
    /// Metres behind the target, over the pitch.
    #[serde(deserialize_with = "saved_graph")]
    pub behind: Graph,
    /// Metres above the ride, over the pitch.
    #[serde(deserialize_with = "saved_graph")]
    pub above: Graph,
}

/// The graph of a saved game; one that no camera can have is an error.
fn saved_graph<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Graph, D::Error> {
    let saved = <Vec<(f32, f32)> as serde::Deserialize>::deserialize(deserializer)?;
    if is_graph(&saved) {
        Ok(saved.into())
    } else {
        Err(serde::de::Error::custom("not a camera's graph"))
    }
}

/// Whether `points` can be a camera's graph.
fn is_graph(points: &[(f32, f32)]) -> bool {
    (1..=MOST_POINTS).contains(&points.len())
        && points.iter().all(|(x, y)| x.is_finite() && y.is_finite())
}

/// The value of the graph `points` at `x`.
fn sample(points: &[(f32, f32)], x: f32) -> f32 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return 0.0;
    };
    if x <= first.0 {
        return first.1;
    }
    if x >= last.0 {
        return last.1;
    }
    for pair in points.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        if x <= x1 {
            let t = if x1 > x0 { (x - x0) / (x1 - x0) } else { 1.0 };
            return y0 + (y1 - y0) * t;
        }
    }
    last.1
}

/// The game's own camera `name`, in degrees and metres; `None` for a name the table lacks.
#[allow(clippy::type_complexity)]
fn in_table(name: &str) -> Option<(f32, f32, &'static [(f32, f32)], &'static [(f32, f32)])> {
    Some(match name {
        "3rdPersonRideCamera" => (-30.0, 35.0, &[(0.0, 5.85)], &[(0.0, 1.646)]),
        "HoverFighterCamera" => (-45.0, 45.0, &[(0.0, 5.0)], &[(0.0, 0.5)]),
        "HoverFighterCameraPyramid" => (
            -45.0,
            45.0,
            &[(0.0, 5.0), (34.9429, 4.63678)],
            &[(0.0, 0.5), (35.0426, 1.44661)],
        ),
        "RollingBallCamera" => (-45.0, 40.0, &[(0.0, 6.57)], &[(0.0, 2.3)]),
        "TurretsCamera" => (-30.0, 45.0, &[(0.0, 4.68)], &[(0.0, 2.066), (30.0, 2.3)]),
        "FlyingSaucer" => (-45.0, 45.0, &[(0.0, 5.72)], &[(0.0, 0.5)]),
        "HelicopterCamera" => (
            -45.0,
            45.0,
            &[(-2.09512, 23.0493), (84.1715, 22.2993)],
            &[(-0.92751, 8.50837), (88.0909, 8.10282)],
        ),
        "Dino_M_Camera" => (-30.0, 30.0, &[(0.0, 7.0)], &[(0.0, 3.0)]),
        "Dino_S_Camera" => (-30.0, 30.0, &[(0.0, 6.21001)], &[(0.0, 3.096)]),
        // T09-222: the two cameras of a puppet seen in the third person.
        "3rdPersonCamera" => (
            -90.0,
            70.0,
            &[
                (-90.0, 0.0),
                (-45.0, 0.05),
                (-30.0, 0.4),
                (-15.0, 0.8),
                (0.118_676, 1.026_98),
                (15.0, 0.8),
                (30.0, 0.4),
                (45.0, 0.05),
                (90.0, 0.0),
            ],
            &[(-90.0, 1.5), (-0.016_205, 1.870_33), (90.0, 1.5)],
        ),
        "3rdPersonCamera_Close" => (-90.0, 70.0, &[(0.0, 4.0)], &[(0.0, 1.424)]),
        _ => return None,
    })
}

impl RideCamera {
    /// The game's own camera `name`, `3rdPersonRideCamera` for a name the table lacks. The player's own third-person
    /// cameras (`3rdPersonCamera`, `3rdPersonCamera_Close`) are here too ([`crate::third_person`]).
    #[must_use]
    pub fn named(name: &str) -> Self {
        let (min, max, behind, above) = in_table(name)
            .or_else(|| in_table("3rdPersonRideCamera"))
            .unwrap_or_default();
        Self {
            min_pitch: min.to_radians(),
            max_pitch: max.to_radians(),
            behind: behind.into(),
            above: above.into(),
        }
    }

    /// The camera of a name the file lacks, as the original has it: 10 m behind and 1 m above, and every look.
    fn unnamed() -> Self {
        Self {
            min_pitch: -std::f32::consts::FRAC_PI_2,
            max_pitch: std::f32::consts::FRAC_PI_2,
            behind: [(0.0, 10.0)].into(),
            above: [(0.0, 1.0)].into(),
        }
    }

    /// The camera the file says `camera` is; `None` for one that cannot be used.
    fn of(camera: &Camera) -> Option<Self> {
        let graph = |points: &[[f32; 2]]| -> Option<Graph> {
            let points: Vec<(f32, f32)> = points.iter().map(|&[x, y]| (x, y)).collect();
            is_graph(&points).then(|| points.into())
        };
        let read = Self {
            min_pitch: camera.min_pitch.to_radians(),
            max_pitch: camera.max_pitch.to_radians(),
            behind: graph(&camera.behind_distance_over_pitch.points)?,
            above: graph(&camera.above_distance_over_pitch.points)?,
        };
        // A range that is no number is not in order either.
        read.min_pitch
            .partial_cmp(&read.max_pitch)
            .filter(|order| order.is_le())?;
        let table = in_table(&camera.name).map(|_| Self::named(&camera.name));
        Some(table.filter(|t| t.is_nearly(&read)).unwrap_or(read))
    }

    /// Whether `other` is this camera but for the last digits.
    fn is_nearly(&self, other: &Self) -> bool {
        let near = |a: f32, b: f32| (a - b).abs() <= SAME * a.abs().max(1.0);
        let same = |a: &Graph, b: &Graph| {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|(a, b)| near(a.0, b.0) && near(a.1, b.1))
        };
        near(self.min_pitch, other.min_pitch)
            && near(self.max_pitch, other.max_pitch)
            && same(&self.behind, &other.behind)
            && same(&self.above, &other.above)
    }

    /// How far behind the target the camera is at the pitch `pitch` (radians, up positive).
    #[must_use]
    pub fn behind_at(&self, pitch: f32) -> f32 {
        sample(&self.behind, pitch.to_degrees())
    }

    /// How far above the ride the target is at the pitch `pitch` (radians, up positive).
    #[must_use]
    pub fn above_at(&self, pitch: f32) -> f32 {
        sample(&self.above, pitch.to_degrees())
    }

    /// Where the camera looking along `forward` at the pitch `pitch` is put for a puppet whose
    /// eyes are at `eye` and whose `op_fCameraOriginOffsetY` is `origin`, and the point it is
    /// pulled back from (the original's third-person placement, read in its decompiled game
    /// code): the target is above the puppet's **eyes** (`GetViewOrigin`: `pbp_vViewOrigin` times
    /// the puppet's stretch above its placement, [`crate::entities::PuppetRuntime::eye_point`]) by
    /// the graph's height and the offset, neither stretched, and the camera is the graph's
    /// distance back from it along the whole look, so that it rises as the player looks down.
    /// The same placement serves a ride (the ride's eyes) and the player seen in the third person
    /// (their own).
    #[must_use]
    pub fn place(&self, eye: Vec3, origin: f32, forward: Vec3, pitch: f32) -> (Vec3, Vec3) {
        let target = eye + Vec3::Y * (self.above_at(pitch) + origin);
        (target, target - forward * self.behind_at(pitch))
    }
}

/// The cameras a level is played with.
#[derive(Clone, Debug, Default)]
pub struct Cameras {
    /// The file's cameras; `None` without the file.
    read: Option<Vec<(String, RideCamera)>>,
}

impl Cameras {
    /// The cameras of the file that `vfs` serves (a mod may bring its own); the game's own table when it has none.
    #[must_use]
    pub fn read(vfs: &dyn Vfs) -> Self {
        let Some(bytes) = VfsPath::new(CAMERAS).ok().and_then(|p| vfs.read(&p).ok()) else {
            return Self::default();
        };
        match ResourceDatabase::from_bytes(&bytes) {
            Ok(db) => Self::of(&db.cameras()),
            Err(e) => {
                tracing::warn!("{CAMERAS}: {e}: the game's own cameras are used");
                Self::default()
            }
        }
    }

    /// The cameras `cameras` of a file.
    fn of(cameras: &[Camera]) -> Self {
        if cameras.is_empty() {
            return Self::default();
        }
        let read = cameras
            .iter()
            .filter_map(|c| Some((c.name.clone(), RideCamera::of(c)?)))
            .collect();
        Self { read: Some(read) }
    }

    /// The camera `name`: the file's; for a name the file lacks, the original's rule (10 m behind and 1 m above, and
    /// no limit to the look). Without a file it is the table's ([`RideCamera::named`]).
    #[must_use]
    pub fn named(&self, name: &str) -> RideCamera {
        let Some(read) = &self.read else {
            return RideCamera::named(name);
        };
        read.iter()
            .find(|(n, _)| n == name)
            .map_or_else(RideCamera::unnamed, |(_, camera)| camera.clone())
    }
}

#[cfg(test)]
#[path = "ride_cameras_tests.rs"]
mod tests;

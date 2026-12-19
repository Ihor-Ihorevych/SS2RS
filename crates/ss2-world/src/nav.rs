//! Pathfinding over a level's authored navigation mesh (roadmap T07-051, slice (b) of T07-013's
//! split; `ss2_format_wld::NavMesh`, T07-050; the straight-line test and the unsmoothed path of
//! the navigation mover are T09-045).
//!
//! [`NavGraph::find_path`] is an A* search over the mesh's nodes and links, per
//! `docs/re/behavior-navigation-mover.md` section 3.4: entry costs are the sum of the absolute
//! per-axis differences between node centres (a 3-D "Manhattan" distance), the heuristic is the
//! square of that same sum to the end point (so the search is strongly goal-directed, not a true
//! shortest path, exactly as the spec describes), and a node's own outgoing links are its
//! `wld-navigation.md` link chain. The returned waypoints are the link centres of the route
//! (each pushed slightly into the next node, section 3.4's own push table), smoothed by a
//! simple string-pull (module docs on [`NavGraph::find_path`]: not the exact funnel/straight-line
//! test the original uses).
//!
//! The navigation mover of the brain (`ss2_game::navigation`) uses the other two entry points:
//! [`NavGraph::find_waypoints`] (the same search with the puppet's step limits, **unsmoothed**: the
//! mover's own look-ahead does the smoothing) and [`NavGraph::can_move`] (the exact node-by-node
//! straight-line test of section 3.5, which is also what a mover's "is the line to the foe free"
//! question asks: it is a test against the mesh, not against collision geometry).
//!
//! Sim-safe (`AGENTS.md` §2): no `HashMap`/`HashSet`, deterministic — the A* sets are plain
//! `Vec`s indexed by node, and ties in the open list are broken by the lower node index.
//!
//! ```
//! use ss2_core::math::Vec3;
//! use ss2_format_wld::{NavDirection, NavLink, NavMesh, NavNode};
//! use ss2_world::nav::NavGraph;
//!
//! // Two 10x10 nodes side by side along +x, linked both ways at their shared edge.
//! let mesh = NavMesh {
//!     nodes: vec![
//!         NavNode {
//!             x: 0,
//!             z: 0,
//!             width: 10,
//!             depth: 10,
//!             plane: [0.0, 0.0, 0.0],
//!             links: vec![NavLink {
//!                 target: 1,
//!                 direction: NavDirection::PlusX,
//!                 height: 0.0,
//!                 point: Vec3::new(10.0, 0.0, 5.0),
//!             }],
//!         },
//!         NavNode {
//!             x: 10,
//!             z: 0,
//!             width: 10,
//!             depth: 10,
//!             plane: [0.0, 0.0, 0.0],
//!             links: vec![NavLink {
//!                 target: 0,
//!                 direction: NavDirection::MinusX,
//!                 height: 0.0,
//!                 point: Vec3::new(10.0, 0.0, 5.0),
//!             }],
//!         },
//!     ],
//! };
//! let graph = NavGraph::new(mesh);
//! let path = graph
//!     .find_path(Vec3::new(5.0, 0.0, 5.0), Vec3::new(15.0, 0.0, 5.0))
//!     .unwrap();
//! assert_eq!(path.first(), Some(&Vec3::new(5.0, 0.0, 5.0)));
//! assert_eq!(path.last(), Some(&Vec3::new(15.0, 0.0, 5.0)));
//! ```

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use ss2_core::Result;
use ss2_core::math::Vec3;
pub use ss2_format_wld::{NavDirection, NavLink, NavMesh, NavNode};

/// The tolerance with which a segment's exit point must lie on a link's own edge line
/// (`behavior-navigation-mover.md` section 3.5: "within 1e-5").
const LINK_EDGE_TOLERANCE: f64 = 1e-5;

/// How far past its own length a walked segment's exit may lie (section 3.5: "the segment length
/// plus 0.1").
const WALK_SLACK: f64 = 0.1;

/// The most cells the node-lookup grid may have; the cell size doubles until the mesh fits.
const MAX_GRID_CELLS: usize = 1 << 16;

/// A uniform grid over the mesh: the nodes overlapping each cell, in ascending node order (so a
/// lookup that picks "the first of equal height distance" agrees with a linear scan). It stands in
/// for the original's quadtree `CNavigationGrid` (`wld-navigation.md`), which is not read: a
/// lookup here is a bucket scan, not a mesh scan.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Grid {
    origin_x: i32,
    origin_z: i32,
    cell: i32,
    columns: usize,
    rows: usize,
    /// `start[c]..start[c + 1]` indexes `nodes` for cell `c`.
    start: Vec<u32>,
    nodes: Vec<u32>,
}

impl Grid {
    fn build(mesh: &NavMesh) -> Self {
        if mesh.nodes.is_empty() {
            return Self::default();
        }
        let min_x = mesh.nodes.iter().map(|n| n.x).min().unwrap_or(0);
        let min_z = mesh.nodes.iter().map(|n| n.z).min().unwrap_or(0);
        let max_x = mesh
            .nodes
            .iter()
            .map(|n| n.x + i32::from(n.width))
            .max()
            .unwrap_or(0);
        let max_z = mesh
            .nodes
            .iter()
            .map(|n| n.z + i32::from(n.depth))
            .max()
            .unwrap_or(0);
        let (width, depth) = (
            (max_x - min_x).max(1) as usize,
            (max_z - min_z).max(1) as usize,
        );
        let mut cell = 4_i32;
        while width.div_ceil(cell as usize) * depth.div_ceil(cell as usize) > MAX_GRID_CELLS {
            cell *= 2;
        }
        let columns = width.div_ceil(cell as usize);
        let rows = depth.div_ceil(cell as usize);
        let range = |lo: i32, size: u16, origin: i32, count: usize| {
            let first = ((lo - origin) / cell) as usize;
            let last = (((lo + i32::from(size) - 1 - origin) / cell) as usize).min(count - 1);
            first..=last
        };
        let mut counts = vec![0_u32; columns * rows + 1];
        for node in &mesh.nodes {
            for row in range(node.z, node.depth, min_z, rows) {
                for column in range(node.x, node.width, min_x, columns) {
                    counts[row * columns + column + 1] += 1;
                }
            }
        }
        for i in 1..counts.len() {
            counts[i] += counts[i - 1];
        }
        let mut fill = counts.clone();
        let mut nodes = vec![0_u32; counts[counts.len() - 1] as usize];
        for (index, node) in mesh.nodes.iter().enumerate() {
            for row in range(node.z, node.depth, min_z, rows) {
                for column in range(node.x, node.width, min_x, columns) {
                    let slot = &mut fill[row * columns + column];
                    nodes[*slot as usize] = index as u32;
                    *slot += 1;
                }
            }
        }
        Self {
            origin_x: min_x,
            origin_z: min_z,
            cell,
            columns,
            rows,
            start: counts,
            nodes,
        }
    }

    /// The nodes whose cell contains `(x, z)`.
    fn candidates(&self, x: f32, z: f32) -> &[u32] {
        if self.columns == 0 || !x.is_finite() || !z.is_finite() {
            return &[];
        }
        let cell = i64::from(self.cell);
        let column = ((x.floor() as i64) - i64::from(self.origin_x)).div_euclid(cell);
        let row = ((z.floor() as i64) - i64::from(self.origin_z)).div_euclid(cell);
        if column < 0 || row < 0 || column as usize >= self.columns || row as usize >= self.rows {
            return &[];
        }
        let cell = row as usize * self.columns + column as usize;
        &self.nodes[self.start[cell] as usize..self.start[cell + 1] as usize]
    }
}

/// How [`NavGraph::waypoints`] finds the nodes under its end points.
#[derive(Clone, Copy)]
enum Plan {
    /// The original's own single node under each point.
    Original,
    /// All of [`NavGraph::candidates`] (T09-126); a start whose floor is more than this over the
    /// first point is left out unless that leaves none (T09-673).
    Tolerant(f32),
}

/// The most nodes [`NavGraph::candidates`] returns for a point.
const MAX_CANDIDATES: usize = 4;

/// How far apart, metres, the planes of two nodes over one point may be for the nodes to be taken
/// for the same floor ([`NavGraph::candidates`]): the stub doorways of the retail meshes are within
/// a few centimetres of the large node they overlap, the raised nodes of a ramp or a doorstep up to
/// a metre and a third over theirs (`6_3_snow_base`), and a storey is 3 m or more above the next.
const SAME_FLOOR: f32 = 1.5;

/// The nodes a body at a point may be on (`NavGraph::candidates`), the original's own answer first.
#[derive(Clone, Copy, Debug, Default)]
struct Candidates {
    nodes: [u32; MAX_CANDIDATES],
    len: usize,
}

/// Whether the pair of nodes `a`, `b` is in `avoid` (either order).
fn is_avoided(avoid: &[(u32, u32)], a: u32, b: u32) -> bool {
    avoid
        .iter()
        .any(|&(x, y)| (x == a && y == b) || (x == b && y == a))
}

impl Candidates {
    fn push(&mut self, node: u32) {
        if self.len < MAX_CANDIDATES {
            self.nodes[self.len] = node;
            self.len += 1;
        }
    }

    fn as_slice(&self) -> &[u32] {
        &self.nodes[..self.len]
    }

    fn contains(&self, node: usize) -> bool {
        self.as_slice().contains(&(node as u32))
    }

    /// Whether the two sets share a node.
    fn meets(&self, other: &Self) -> bool {
        self.as_slice().iter().any(|&n| other.contains(n as usize))
    }
}

/// A pathfinding graph built from an authored [`NavMesh`] (T07-050).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct NavGraph {
    mesh: NavMesh,
    grid: Grid,
}

impl NavGraph {
    /// Build a graph from an already-read mesh.
    #[must_use]
    pub fn new(mesh: NavMesh) -> Self {
        let grid = Grid::build(&mesh);
        Self { mesh, grid }
    }

    /// Read `bytes` as a `.wld` world ([`ss2_format_wld::World::from_bytes`]) and build a graph
    /// from its authored navigation mesh, `None` when the level has no usable one (T07-050:
    /// `World::nav_mesh`).
    ///
    /// # Errors
    /// Whatever [`ss2_format_wld::World::from_bytes`] returns for a broken file.
    pub fn from_wld_bytes(bytes: &[u8]) -> Result<Option<Self>> {
        let world = ss2_format_wld::World::from_bytes(bytes)?;
        Ok(world.nav_mesh.map(Self::new))
    }

    /// The mesh's own node count.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.mesh.nodes.len()
    }

    /// The mesh this graph searches.
    #[must_use]
    pub fn mesh(&self) -> &NavMesh {
        &self.mesh
    }

    /// The node under `p` (`behavior-navigation-mover.md` section 3.2, the same rule as
    /// [`NavMesh::node_at`]): none, the only containing node, or of several stacked ones the one
    /// whose plane height is nearest `p.y`, the first of equal distance winning. Looked up through
    /// the cell grid, not a scan of the mesh.
    #[must_use]
    pub fn node_at(&self, p: Vec3) -> Option<usize> {
        let mut best: Option<(u32, f32)> = None;
        for &index in self.grid.candidates(p.x, p.z) {
            let node = &self.mesh.nodes[index as usize];
            if !node.contains_xz(p.x, p.z) {
                continue;
            }
            let dy = (node.height_at(p.x, p.z) - p.y).abs();
            if best.is_none_or(|(_, best_dy)| dy < best_dy) {
                best = Some((index, dy));
            }
        }
        best.map(|(index, _)| index as usize)
    }

    /// The nodes a body at `p` may be on for a path or a straight-line walk (T09-126): the
    /// containing node whose plane lies within the step limits of `p.y` (at most `step_up` above
    /// it, `step_down` below it) and is nearest to it, ties by node index (with no limit this is
    /// [`Self::node_at`], the original's answer: the containing node whose plane is nearest `p.y`,
    /// the first of equal distance winning), then the nodes over `p` whose planes are within
    /// [`SAME_FLOOR`] of that one, nearest first.
    ///
    /// Two differences from the original's lookup, both **stand-ins**. The retail meshes overlap a
    /// large node with 1x1 stub "doorway" nodes that have a link back and nothing else; a puppet
    /// or a waypoint at such a doorway is on the stub by the original's lookup and on the large
    /// node by every other measure, and a search or a walk that only knows the first refuses a line
    /// the second allows, so every node in reach is a candidate. And the original returns a lone
    /// containing node whatever its height; a node 20 m over a puppet's head (a roof, another
    /// storey) is not what the puppet stands on, so no node in reach is no node (a point off the
    /// mesh is free, `behavior-navigation-mover.md` 3.5). Nothing in the original's data says a
    /// puppet can be so far off its plane and still be on the mesh: its hull rests on the floor the
    /// mesh was built from.
    fn candidates(&self, p: Vec3, step_down: f32, step_up: f32) -> Candidates {
        let mut sorted: [(f32, u32); MAX_CANDIDATES] = [(f32::INFINITY, 0); MAX_CANDIDATES];
        for &index in self.grid.candidates(p.x, p.z) {
            let node = &self.mesh.nodes[index as usize];
            if !node.contains_xz(p.x, p.z) {
                continue;
            }
            let above = node.height_at(p.x, p.z) - p.y;
            if above > step_up || -above > step_down {
                continue;
            }
            // A short insertion sort keeps the nearest `MAX_CANDIDATES`, ties by node index.
            let entry = (above.abs(), index);
            let mut at = MAX_CANDIDATES - 1;
            if entry >= sorted[at] {
                continue;
            }
            sorted[at] = entry;
            while at > 0 && sorted[at] < sorted[at - 1] {
                sorted.swap(at, at - 1);
                at -= 1;
            }
        }
        // The nearest in reach, and the other nodes of its own floor: a plane within
        // [`SAME_FLOOR`] of it. (Floors a storey apart are not alternatives, whatever the step
        // limits reach: a puppet over a lower floor is not "on" it.)
        let mut found = Candidates::default();
        let nearest = sorted[0];
        if nearest.0.is_finite() {
            found.push(nearest.1);
            let plane = self.mesh.nodes[nearest.1 as usize].height_at(p.x, p.z);
            for &(distance, index) in &sorted[1..] {
                let other = self.mesh.nodes[index as usize].height_at(p.x, p.z);
                if distance.is_finite() && (other - plane).abs() <= SAME_FLOOR {
                    found.push(index);
                }
            }
        }
        found
    }

    /// The highest floor of the mesh under `(x, z)` whose height lies in `low..=high`: the plane
    /// of every node containing the point is a candidate (stub nodes overlap a larger node, and
    /// the storeys of a level stack), and the highest one within reach of a body at that height
    /// is the one it stands on. `None` when no node covers the point within the range. Looked up
    /// through the cell grid (T09-125: a puppet without a collision floor under it falls back on
    /// the mesh's own plane).
    #[must_use]
    pub fn floor_within(&self, x: f32, z: f32, low: f32, high: f32) -> Option<f32> {
        let mut best: Option<f32> = None;
        for &index in self.grid.candidates(x, z) {
            let node = &self.mesh.nodes[index as usize];
            if !node.contains_xz(x, z) {
                continue;
            }
            let height = node.height_at(x, z);
            if (low..=high).contains(&height) && best.is_none_or(|b| height > b) {
                best = Some(height);
            }
        }
        best
    }

    fn center(&self, i: usize) -> Vec3 {
        self.mesh.nodes[i].center()
    }

    /// The heuristic of node `i` to `end` (section 3.4): the square of the sum of the absolute
    /// per-axis differences between the node's centre and `end`.
    fn heuristic(&self, i: usize, end: Vec3) -> f32 {
        let c = self.center(i);
        let s = (c.x - end.x).abs() + (c.y - end.y).abs() + (c.z - end.z).abs();
        s * s
    }

    /// The cost of moving from node `a` to a linked neighbour `b` (section 3.4): the sum of the
    /// absolute per-axis differences between their centres.
    fn edge_cost(&self, a: usize, b: usize) -> f32 {
        let (ca, cb) = (self.center(a), self.center(b));
        (ca.x - cb.x).abs() + (ca.y - cb.y).abs() + (ca.z - cb.z).abs()
    }

    /// The length of the shared edge segment of `link` leaving `owner` (`wld-navigation.md`: "the
    /// segment of the link is the overlap of the two sides").
    fn link_length(&self, owner: usize, link: &NavLink) -> f64 {
        let (a, b) = (
            &self.mesh.nodes[owner],
            &self.mesh.nodes[link.target as usize],
        );
        let overlap =
            |a0: i32, a1: i32, b0: i32, b1: i32| f64::from((a1.min(b1) - a0.max(b0)).max(0));
        match link.direction {
            NavDirection::PlusX | NavDirection::MinusX => {
                overlap(a.z, a.z + i32::from(a.depth), b.z, b.z + i32::from(b.depth))
            }
            NavDirection::PlusZ | NavDirection::MinusZ => {
                overlap(a.x, a.x + i32::from(a.width), b.x, b.x + i32::from(b.width))
            }
        }
    }

    /// The height change when `link` of node `owner` is crossed: the height the neighbour's own
    /// reverse link has at the crossing minus this link's, or the neighbour's plane at the
    /// crossing when it has no reverse link. Positive is a climb.
    ///
    /// Which two heights the original compares is open (`behavior-navigation-mover.md` section
    /// 3.6); in the decompiled straight-line test it is the heights of two link points, read here
    /// as this link and its reverse.
    fn crossing_height_change(&self, owner: usize, link: &NavLink) -> f32 {
        let target = &self.mesh.nodes[link.target as usize];
        let reverse = target.links.iter().find(|l| {
            l.target as usize == owner
                && (l.point.x - link.point.x).abs() < 1e-3
                && (l.point.z - link.point.z).abs() < 1e-3
        });
        let far = reverse.map_or_else(
            || target.height_at(link.point.x, link.point.z),
            |l| l.height,
        );
        far - link.height
    }

    /// Whether `link` of `owner` may be crossed with these step limits (section 3.4: the height
    /// change is at most `step_up` upwards and at most `step_down` downwards).
    fn passable(&self, owner: usize, link: &NavLink, step_down: f32, step_up: f32) -> bool {
        let change = self.crossing_height_change(owner, link);
        !((change > 0.0 && change > step_up) || (change < 0.0 && -change > step_down))
    }

    /// A* from the nodes `starts` (all at cost 0) to the first of the nodes `ends` it reaches, as
    /// the list of `(node, link index used to enter it)` from the start used to that end; `None`
    /// with no route. Links a puppet with these step limits cannot cross are not followed. The
    /// heuristic aims at the centre of `ends[0]`. Deterministic: entries are ordered by `g + h` and
    /// then by the lower node index, never by insertion order (a heap of array-indexed entries,
    /// no hashing). With one start and one end this is the original's search; more starts or ends
    /// are the candidates of [`Self::candidates`].
    fn node_path(
        &self,
        starts: &[u32],
        ends: &[u32],
        step_down: f32,
        step_up: f32,
        avoid: &[(u32, u32)],
    ) -> Option<Vec<(usize, usize)>> {
        let is_end = |node: usize| ends.contains(&(node as u32));
        if let Some(&shared) = starts.iter().find(|&&s| is_end(s as usize)) {
            return Some(vec![(shared as usize, usize::MAX)]);
        }
        let n = self.node_count();
        let end_center = self.center(*ends.first()? as usize);
        let mut g = vec![f32::INFINITY; n];
        let mut came_from = vec![(usize::MAX, usize::MAX); n];
        let mut closed = vec![false; n];
        // `g + h` is never negative, so the bits of the float order like the float.
        let mut open: BinaryHeap<Reverse<(u32, u32)>> = BinaryHeap::new();
        for &start in starts {
            g[start as usize] = 0.0;
            open.push(Reverse((
                self.heuristic(start as usize, end_center).to_bits(),
                start,
            )));
        }
        while let Some(Reverse((_, node))) = open.pop() {
            let current = node as usize;
            if closed[current] {
                continue;
            }
            if is_end(current) {
                // Each entry carries the link that was taken *into* it, so the link that leaves
                // entry `i` is the one stored with entry `i + 1`, owned by entry `i`'s node.
                let mut route = vec![(current, came_from[current].1)];
                let mut at = current;
                while came_from[at].0 != usize::MAX {
                    at = came_from[at].0;
                    route.push((at, came_from[at].1));
                }
                route.reverse();
                return Some(route);
            }
            closed[current] = true;
            for (link_index, link) in self.mesh.nodes[current].links.iter().enumerate() {
                let neighbor = link.target as usize;
                if closed[neighbor]
                    || !self.passable(current, link, step_down, step_up)
                    || (!avoid.is_empty() && is_avoided(avoid, current as u32, link.target))
                {
                    continue;
                }
                let tentative = g[current] + self.edge_cost(current, neighbor);
                if tentative < g[neighbor] {
                    g[neighbor] = tentative;
                    came_from[neighbor] = (current, link_index);
                    open.push(Reverse((
                        (tentative + self.heuristic(neighbor, end_center)).to_bits(),
                        neighbor as u32,
                    )));
                }
            }
        }
        None
    }

    /// A path from `from` to `to`, as world-space waypoints (`from` first, `to` last), smoothed
    /// by a simple string-pull. Fallback (`behavior-navigation-mover.md` section 3.3): when
    /// either point has no containing node, or both resolve to the same node, the "path" is the
    /// straight line `[from, to]` (always `Some`: a missing mesh is a caller concern, not this
    /// function's — [`Self::node_count`] is `0` when the mesh had none). `None` only when both
    /// points are on the mesh but no route connects them.
    #[must_use]
    pub fn find_path(&self, from: Vec3, to: Vec3) -> Option<Vec<Vec3>> {
        let waypoints =
            self.waypoints(from, to, f32::INFINITY, f32::INFINITY, Plan::Original, &[])?;
        Some(self.smooth(waypoints))
    }

    /// The path service's `FindPath` (`behavior-navigation-mover.md` section 3.3 and 3.4): the
    /// waypoints from `from` to `to` **unsmoothed** — `from`, one point per node boundary crossed
    /// (the link's centre pushed 0.01 m into the next node), `to` — for a puppet that can climb
    /// `step_up` and drop `step_down`. The caller's own look-ahead does what a smoothing pass would
    /// (the navigation mover's `RecheckWaypoints`). A point with no node under it, or both points
    /// on one node, gives `[from, to]`; `None` when both are on the mesh but no route within the
    /// step limits connects them. **T09-126**: a point is on its floor's nodes, not only on the
    /// one the original's lookup gives: the node whose plane is nearest within the step limits and
    /// the other nodes over the point within 1.5 m of that plane (such as a stub doorway inside the
    /// large node it opens onto); a node out of the step limits is no node under the point. The
    /// search starts from all of them and ends on the first of the end point's it reaches, so a
    /// stub does not send a puppet back the way it came.
    #[must_use]
    pub fn find_waypoints(
        &self,
        from: Vec3,
        to: Vec3,
        step_down: f32,
        step_up: f32,
    ) -> Option<Vec<Vec3>> {
        self.waypoints(
            from,
            to,
            step_down,
            step_up,
            Plan::Tolerant(f32::INFINITY),
            &[],
        )
    }

    /// [`Self::find_waypoints`] that does not cross the node pairs in `avoid` (either way): the
    /// crossings a puppet found closed by the level's collision although the mesh says they can
    /// be walked (T09-135; the mesh is baked from rays and is not clear of a body's hull, so a
    /// link can lead through a fence or a wall). A pair names two nodes that touch; a crossing
    /// of the route is found with [`Self::crossing_at`]. No route that avoids them gives `None`.
    #[must_use]
    pub fn find_waypoints_avoiding(
        &self,
        from: Vec3,
        to: Vec3,
        step_down: f32,
        step_up: f32,
        avoid: &[(u32, u32)],
    ) -> Option<Vec<Vec3>> {
        self.waypoints(
            from,
            to,
            step_down,
            step_up,
            Plan::Tolerant(f32::INFINITY),
            avoid,
        )
    }

    /// [`Self::find_waypoints_avoiding`] for a body whose feet are known to be on a floor under
    /// the one the mesh puts it on: the search does not start from a node whose floor at `from`
    /// is more than `max_floor_above` over `from` (a slab over a ramp, T09-673: the puppet that
    /// walked through a crossing under the slab is on the ramp, not on the slab it overlaps),
    /// unless that leaves it no start at all.
    #[must_use]
    pub fn find_waypoints_avoiding_from_below(
        &self,
        from: Vec3,
        to: Vec3,
        step_down: f32,
        step_up: f32,
        avoid: &[(u32, u32)],
        max_floor_above: f32,
    ) -> Option<Vec<Vec3>> {
        self.waypoints(
            from,
            to,
            step_down,
            step_up,
            Plan::Tolerant(max_floor_above),
            avoid,
        )
    }

    /// The two nodes a route's waypoint crosses between: `waypoint` is one of the points
    /// [`Self::find_waypoints`] returns for a link (its centre pushed 0.01 m into the next node),
    /// the answer is `(node it leaves, node it enters)`. `None` for a point that is not a crossing
    /// (the start, the end).
    #[must_use]
    pub fn crossing_at(&self, waypoint: Vec3) -> Option<(u32, u32)> {
        let entered = self.node_at(waypoint)?;
        // The point sits 0.01 m inside the entered node, on the line of the link's own centre.
        let node = &self.mesh.nodes[entered];
        node.links
            .iter()
            .find(|l| {
                let d = l.direction.push();
                let (cx, cz) = (l.point.x - d.x, l.point.z - d.z);
                (cx - waypoint.x).abs() < 0.02 && (cz - waypoint.z).abs() < 0.02
            })
            .map(|l| (l.target, entered as u32))
    }

    /// The link that `waypoint` (a point [`Self::find_waypoints`] returns for a crossing) was made
    /// from: `(node it leaves, node it enters, the height of the entered node's floor at the
    /// point)`; `None` for a point that is not one. Unlike [`Self::crossing_at`] it does not take
    /// "the node under the point" (two floors over one another, a ramp under a slab, give the
    /// wrong one) but the link whose own point, direction and height make the waypoint (T09-673).
    #[must_use]
    pub fn crossing_floor(&self, waypoint: Vec3) -> Option<(u32, u32, f32)> {
        for &entered in self.grid.candidates(waypoint.x, waypoint.z) {
            let target = &self.mesh.nodes[entered as usize];
            for back in &target.links {
                // The way back leaves the entered node against the way in: the waypoint is the
                // link's point moved 0.01 m in the way in.
                let d = back.direction.push();
                if (back.point.x - d.x - waypoint.x).abs() > 0.02
                    || (back.point.z - d.z - waypoint.z).abs() > 0.02
                {
                    continue;
                }
                let owner = &self.mesh.nodes[back.target as usize];
                let forward = owner.links.iter().any(|l| {
                    l.target == entered
                        && (l.point.x - back.point.x).abs() < 1e-3
                        && (l.point.z - back.point.z).abs() < 1e-3
                        && (l.height - waypoint.y).abs() < 0.01
                });
                if forward {
                    return Some((
                        back.target,
                        entered,
                        target.height_at(waypoint.x, waypoint.z),
                    ));
                }
            }
        }
        None
    }

    /// [`Self::find_waypoints`], with the nodes under the end points either the original's own
    /// (`Plan::Original`) or all of [`Self::candidates`] (T09-126: a point on a stub doorway is on
    /// the large node it overlaps too; the search starts from every candidate of `from` at once and
    /// ends on the first candidate of `to` it reaches, and two points that share a candidate need
    /// no route).
    fn waypoints(
        &self,
        from: Vec3,
        to: Vec3,
        step_down: f32,
        step_up: f32,
        plan: Plan,
        avoid: &[(u32, u32)],
    ) -> Option<Vec<Vec3>> {
        let (starts, ends) = if let Plan::Tolerant(max_floor_above) = plan {
            let mut starts = self.candidates(from, step_down, step_up);
            if max_floor_above.is_finite() {
                let mut below = Candidates::default();
                for &n in starts.as_slice() {
                    let floor = self.mesh.nodes[n as usize].height_at(from.x, from.z);
                    if floor - from.y <= max_floor_above {
                        below.push(n);
                    }
                }
                if below.len > 0 {
                    starts = below;
                }
            }
            (starts, self.candidates(to, step_down, step_up))
        } else {
            let single = |p: Vec3| {
                let mut c = Candidates::default();
                if let Some(n) = self.node_at(p) {
                    c.push(n as u32);
                }
                c
            };
            (single(from), single(to))
        };
        if starts.len == 0 || ends.len == 0 || starts.meets(&ends) {
            return Some(vec![from, to]);
        }
        let route = self.node_path(
            starts.as_slice(),
            ends.as_slice(),
            step_down,
            step_up,
            avoid,
        )?;
        let mut waypoints = Vec::with_capacity(route.len() + 1);
        waypoints.push(from);
        for pair in route.windows(2) {
            let (owner, _) = pair[0];
            let link = &self.mesh.nodes[owner].links[pair[1].1];
            waypoints.push(link.point + link.direction.push());
        }
        waypoints.push(to);
        Some(waypoints)
    }

    /// The path service's straight-line test, `CanMoveFromPointAToPointB`
    /// (`behavior-navigation-mover.md` section 3.5): whether a puppet that can climb `step_up` and
    /// drop `step_down` can walk the segment `a..b` over connected mesh nodes. True when either
    /// end has no node under it (a point off the mesh is "free") or both ends share one node.
    /// Otherwise the segment is walked node by node: its exit from the current node's rectangle
    /// must lie within the segment (plus 0.1) and not before the previous exit, a link of that
    /// node must contain the exit point (on the shared edge, within half the link's length of the
    /// link's centre), and the height change across the link must be within the step limits; the
    /// walk succeeds on reaching the node under `b` and fails when it would turn back to the node
    /// it came from. **T09-126**: "the node under" a point is any node of its floor (the node
    /// whose plane is nearest within the step limits and the other nodes over the point within
    /// 1.5 m of that plane): the walk starts from each of the first point's and ends on any of the
    /// second's, and the points of a stub doorway and of the large node around it are on the same
    /// node; a point with no node in the step limits is off the mesh (free).
    #[must_use]
    pub fn can_move(&self, a: Vec3, b: Vec3, step_down: f32, step_up: f32) -> bool {
        self.can_move_avoiding(a, b, step_down, step_up, &[])
    }

    /// [`Self::can_move`] that fails where the walk would cross one of the node pairs in `avoid`
    /// (either way; T09-135, [`Self::find_waypoints_avoiding`]).
    #[must_use]
    pub fn can_move_avoiding(
        &self,
        a: Vec3,
        b: Vec3,
        step_down: f32,
        step_up: f32,
        avoid: &[(u32, u32)],
    ) -> bool {
        let (from_nodes, to_nodes) = (
            self.candidates(a, step_down, step_up),
            self.candidates(b, step_down, step_up),
        );
        if from_nodes.len == 0 || to_nodes.len == 0 || from_nodes.meets(&to_nodes) {
            return true;
        }
        let origin = [f64::from(a.x), f64::from(a.y), f64::from(a.z)];
        let delta = [
            f64::from(b.x) - origin[0],
            f64::from(b.y) - origin[1],
            f64::from(b.z) - origin[2],
        ];
        let length = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt();
        if length <= 0.0 {
            return true;
        }
        let direction = [delta[0] / length, delta[1] / length, delta[2] / length];
        from_nodes.as_slice().iter().any(|&from| {
            self.walk(
                from as usize,
                &to_nodes,
                (origin, direction, length),
                (step_down, step_up),
                avoid,
            )
        })
    }

    /// The node-by-node walk of [`Self::can_move`] from the node `from` along the ray
    /// `(origin, direction, length)`, to any of `to`.
    fn walk(
        &self,
        from: usize,
        to: &Candidates,
        (origin, direction, length): ([f64; 3], [f64; 3], f64),
        (step_down, step_up): (f32, f32),
        avoid: &[(u32, u32)],
    ) -> bool {
        let limit = length + WALK_SLACK;
        let mut previous_exit = -1.0_f64;
        let mut previous_node = usize::MAX;
        let mut current = from;
        // A walk cannot visit a node twice without turning back, so the node count bounds it.
        for _ in 0..=self.node_count() {
            let node = &self.mesh.nodes[current];
            let Some(exit) = rectangle_exit(node, origin, direction) else {
                return false;
            };
            if exit.t > limit || exit.t < previous_exit {
                return false;
            }
            let (px, pz) = exit.point(node, origin, direction);
            let Some(link) = node
                .links
                .iter()
                .find(|l| self.link_contains(current, l, px, pz))
            else {
                return false;
            };
            if !self.passable(current, link, step_down, step_up) {
                return false;
            }
            let next = link.target as usize;
            if !avoid.is_empty() && is_avoided(avoid, current as u32, link.target) {
                return false;
            }
            if to.contains(next) {
                return true;
            }
            if next == previous_node {
                return false;
            }
            previous_node = current;
            previous_exit = exit.t;
            current = next;
        }
        false
    }

    /// Whether the point `(px, pz)` on the edge of `owner` lies in the segment of `link`: on the
    /// edge line (within [`LINK_EDGE_TOLERANCE`]) and within half the link's length of its centre.
    fn link_contains(&self, owner: usize, link: &NavLink, px: f64, pz: f64) -> bool {
        let half = 0.5 * self.link_length(owner, link);
        let (lx, lz) = (f64::from(link.point.x), f64::from(link.point.z));
        if (lx - px).abs() > LINK_EDGE_TOLERANCE {
            (lz - pz).abs() < LINK_EDGE_TOLERANCE && (lx - px).abs() < half
        } else {
            (lz - pz).abs() < half
        }
    }

    /// Whether the straight segment `a..b` stays on *some* mapped nav node the whole way, by
    /// sampling it (a simplified stand-in for [`Self::can_move`]'s node-by-node walk, kept for
    /// [`Self::find_path`]'s smoothing). It never accepts a segment that leaves the mesh, so
    /// smoothing only ever pulls a path tighter, never off the mesh.
    ///
    /// The sample count scales with the segment's own length (one sample at least every 0.25 m,
    /// capped at 400) rather than a fixed count: a fixed handful of samples over a long segment
    /// can straddle a narrow gap (a thin wall, a 1 m door frame) without ever landing inside it,
    /// wrongly calling the segment clear. This is still a sampled approximation, not an exact
    /// walk, so an unusually thin obstacle could in principle still be missed.
    fn on_mesh(&self, a: Vec3, b: Vec3) -> bool {
        let length = (b - a).length();
        let samples = ((length / 0.25).ceil() as i32).clamp(2, 400);
        for i in 0..=samples {
            let t = i as f32 / samples as f32;
            let p = a + (b - a) * t;
            if self.node_at(p).is_none() {
                return false;
            }
        }
        true
    }

    /// Simple string-pull: from each kept waypoint, skip forward to the farthest later one still
    /// [`Self::on_mesh`] (module docs: "not the exact funnel" — the data does not specify one).
    fn smooth(&self, waypoints: Vec<Vec3>) -> Vec<Vec3> {
        if waypoints.len() <= 2 {
            return waypoints;
        }
        let mut out = vec![waypoints[0]];
        let mut i = 0;
        while i < waypoints.len() - 1 {
            let mut j = waypoints.len() - 1;
            while j > i + 1 && !self.on_mesh(waypoints[i], waypoints[j]) {
                j -= 1;
            }
            out.push(waypoints[j]);
            i = j;
        }
        out
    }
}

/// Where a ray leaves a node's rectangle.
struct Exit {
    /// The ray parameter of the exit.
    t: f64,
    /// Whether the ray leaves through a side of constant x (else of constant z).
    through_x: bool,
    /// Whether it leaves through the high side of that axis.
    high: bool,
}

impl Exit {
    /// The exit point in the ground plane, with the coordinate of the edge crossed snapped onto the
    /// edge (the original works in `f32` and compares within 1e-5; the walk here is in `f64`).
    fn point(&self, node: &NavNode, origin: [f64; 3], direction: [f64; 3]) -> (f64, f64) {
        let mut x = origin[0] + direction[0] * self.t;
        let mut z = origin[2] + direction[2] * self.t;
        if self.through_x {
            x = f64::from(node.x)
                + if self.high {
                    f64::from(node.width)
                } else {
                    0.0
                };
        } else {
            z = f64::from(node.z)
                + if self.high {
                    f64::from(node.depth)
                } else {
                    0.0
                };
        }
        (x, z)
    }
}

/// Where the ray `origin + direction * t` leaves the rectangle of `node` in the ground plane (the
/// box is unlimited in height); `None` when the ray misses the rectangle, or lies outside it along
/// an axis it does not move on.
fn rectangle_exit(node: &NavNode, origin: [f64; 3], direction: [f64; 3]) -> Option<Exit> {
    let axes = [
        (
            f64::from(node.x),
            f64::from(node.x) + f64::from(node.width),
            origin[0],
            direction[0],
        ),
        (
            f64::from(node.z),
            f64::from(node.z) + f64::from(node.depth),
            origin[2],
            direction[2],
        ),
    ];
    let mut near = f64::NEG_INFINITY;
    let mut exit: Option<Exit> = None;
    for (axis, (lo, hi, o, d)) in axes.into_iter().enumerate() {
        if d.abs() < 1e-12 {
            if o < lo || o > hi {
                return None;
            }
            continue;
        }
        let (t_lo, t_hi) = ((lo - o) / d, (hi - o) / d);
        let (enter, leave) = if t_lo <= t_hi {
            (t_lo, t_hi)
        } else {
            (t_hi, t_lo)
        };
        near = near.max(enter);
        if exit.as_ref().is_none_or(|e| leave < e.t) {
            exit = Some(Exit {
                t: leave,
                through_x: axis == 0,
                high: d > 0.0,
            });
        }
    }
    exit.filter(|e| e.t >= near)
}

#[cfg(test)]
mod tests;

//! Pathfinding over a level's authored navigation mesh (roadmap T07-051, slice (b) of T07-013's
//! split; `ss2_format_wld::NavMesh`, T07-050).
//!
//! [`NavGraph::find_path`] is an A* search over the mesh's nodes and links, per
//! `docs/re/behavior-navigation-mover.md` section 3.4: entry costs are the sum of the absolute
//! per-axis differences between node centres (a 3-D "Manhattan" distance), the heuristic is the
//! square of that same sum to the end point (so the search is strongly goal-directed, not a true
//! shortest path, exactly as the spec describes), and a node's own outgoing links are its
//! `wld-navigation.md` link chain. The returned waypoints are the link centres of the route
//! (each pushed slightly into the next node, section 3.4's own push table), smoothed by a
//! simple string-pull (module docs on [`NavGraph::find_path`]: not the exact funnel/straight-line
//! test the original uses — the data does not specify one, section 3.6 is open).
//!
//! Sim-safe (`AGENTS.md` §2): no `HashMap`/`HashSet`, deterministic — the A* open/closed sets are
//! plain `Vec`s indexed by node, and ties in the open list are broken by the lower node index.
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

use ss2_core::Result;
use ss2_core::math::Vec3;
pub use ss2_format_wld::{NavDirection, NavLink, NavMesh, NavNode};

/// A pathfinding graph built from an authored [`NavMesh`] (T07-050).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavGraph {
    mesh: NavMesh,
}

impl NavGraph {
    /// Build a graph from an already-read mesh.
    #[must_use]
    pub fn new(mesh: NavMesh) -> Self {
        Self { mesh }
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

    /// A* from node `start` to node `end` over the mesh's own links; `None` with no route.
    /// Deterministic: a tie in `g + h` is broken by the lower node index, never by insertion
    /// order (array-indexed open/closed sets, no hashing).
    fn node_path(&self, start: usize, end: usize) -> Option<Vec<usize>> {
        if start == end {
            return Some(vec![start]);
        }
        let n = self.node_count();
        let end_center = self.center(end);
        let mut g = vec![f32::INFINITY; n];
        let mut came_from = vec![usize::MAX; n];
        let mut closed = vec![false; n];
        let mut open = vec![start];
        g[start] = 0.0;
        while !open.is_empty() {
            let mut best_pos = 0;
            let mut best_key = (g[open[0]] + self.heuristic(open[0], end_center), open[0]);
            for (pos, &node) in open.iter().enumerate().skip(1) {
                let key = (g[node] + self.heuristic(node, end_center), node);
                if key < best_key {
                    best_pos = pos;
                    best_key = key;
                }
            }
            let current = open.swap_remove(best_pos);
            if current == end {
                let mut path = vec![end];
                let mut at = end;
                while at != start {
                    at = came_from[at];
                    path.push(at);
                }
                path.reverse();
                return Some(path);
            }
            if closed[current] {
                continue;
            }
            closed[current] = true;
            for link in &self.mesh.nodes[current].links {
                let neighbor = link.target as usize;
                if closed[neighbor] {
                    continue;
                }
                let tentative = g[current] + self.edge_cost(current, neighbor);
                if tentative < g[neighbor] {
                    g[neighbor] = tentative;
                    came_from[neighbor] = current;
                    if !open.contains(&neighbor) {
                        open.push(neighbor);
                    }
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
        let start = self.mesh.node_at(from.x, from.y, from.z);
        let end = self.mesh.node_at(to.x, to.y, to.z);
        let (Some(start), Some(end)) = (start, end) else {
            return Some(vec![from, to]);
        };
        if start == end {
            return Some(vec![from, to]);
        }
        let node_path = self.node_path(start as usize, end as usize)?;
        let mut waypoints = Vec::with_capacity(node_path.len() + 1);
        waypoints.push(from);
        for pair in node_path.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let link = self.mesh.nodes[a]
                .links
                .iter()
                .find(|l| l.target as usize == b)
                .expect("node_path only ever follows a link that is really there");
            waypoints.push(link.point + link.direction.push());
        }
        waypoints.push(to);
        Some(self.smooth(waypoints))
    }

    /// Whether the straight segment `a..b` stays on *some* mapped nav node the whole way, by
    /// sampling it (a simplified stand-in for `CanMoveFromPointAToPointB`'s own node-by-node walk
    /// and step-height gate, module docs: "not the exact funnel"). It never accepts a segment
    /// that leaves the mesh, so smoothing only ever pulls a path tighter, never off the mesh.
    ///
    /// The sample count scales with the segment's own length (one sample at least every 0.25 m,
    /// capped at 400) rather than a fixed count: a fixed handful of samples over a long segment
    /// can straddle a narrow gap (a thin wall, a 1 m door frame) without ever landing inside it,
    /// wrongly calling the segment clear. This is still a sampled approximation, not an exact
    /// walk, so an unusually thin obstacle could in principle still be missed; T07-052/T07-054's
    /// own performance work is the place to replace it with the exact node-by-node test.
    fn on_mesh(&self, a: Vec3, b: Vec3) -> bool {
        let length = (b - a).length();
        let samples = ((length / 0.25).ceil() as i32).clamp(2, 400);
        for i in 0..=samples {
            let t = i as f32 / samples as f32;
            let p = a + (b - a) * t;
            if self.mesh.node_at(p.x, p.y, p.z).is_none() {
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

#[cfg(test)]
mod tests;

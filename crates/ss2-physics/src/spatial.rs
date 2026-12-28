//! Spatial acceleration: a bounding volume hierarchy ([`Bvh`]) for rays, sweeps and overlaps, layer
//! filters ([`Layers`]) and a triangle mesh ([`TriMesh`]) built on it (roadmap T07-003).
//!
//! The same structure serves the static world (build once from the world's triangles) and the
//! **dynamic broadphase** (build again each tick from the bounds of the moving things: a median
//! split build is `O(n log n)` and has no state to keep in step). Everything is deterministic:
//! the build breaks every tie by the order of the input, queries visit in tree order, and nothing
//! uses a hash map, so the same input gives the same tree, the same visiting order and the same
//! answers on every machine.
//!
//! The BVH only finds **candidates**: the caller's closure does the exact test (a triangle, a
//! capsule, a character) and the BVH prunes the rest. The queries are checked against brute force.

use std::fmt;
use std::ops::Range;

use crate::geometry::{
    Aabb, Capsule, Obb, Ray, SweepHit, closest_on_segment, closest_points_segment_segment, is_left,
};
use ss2_core::math::Vec3;

/// A set of up to 32 layers, as bits. Things are on layers and a query has a mask: a thing is
/// considered when its layers and the mask share a bit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layers(pub u32);

impl Layers {
    /// Every layer.
    pub const ALL: Self = Self(u32::MAX);
    /// No layer.
    pub const NONE: Self = Self(0);
    /// Living bodies and swinging doors: things a shot hits but a walking body does not (yet) collide with
    /// (roadmap T07-059/T07-056).
    pub const BODY: Self = Self(1);
    /// Moving platforms (a lift's platform, a gondola): the one kind of moving collider the walking body
    /// collides with besides the static world ([`crate::controller::Walker`]'s casts use this mask).
    pub const PLATFORM: Self = Self(1 << 1);

    /// The single layer `n` (0 to 31); a larger number is no layer.
    pub fn bit(n: u32) -> Self {
        if n < 32 { Self(1 << n) } else { Self::NONE }
    }

    /// Whether the two sets share a layer.
    pub fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    /// Whether every layer of `other` is in this set.
    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// The layers of both.
    #[must_use]
    pub fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

const LEAF_SIZE: usize = 4;
/// How much every box is padded in a ray query, so flat boxes are not missed.
const BOX_PADDING: f32 = 1e-4;

/// How much larger the nodes of a tree may get before [`Bvh::refit`] asks for a new one. Our own choice.
const REFIT_LIMIT: f32 = 1.5;

/// More nodes than a walk ever has waiting: a walk leaves at most one node behind per level, and no tree is deeper
/// than this. A build that halves the items at every level puts `u32::MAX` of them into 31 levels; one that splits
/// them by [`surface_split`] goes over to halves in time ([`halves_fit_below`]).
const STACK: usize = 48;

/// How a build parts the items of a node.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Split {
    /// Into halves at the middle one along the longest axis: quickly built, for what is built often.
    Halves,
    /// Where a ray has the least to do ([`surface_split`]): for what is built once and asked all the time.
    Surface,
}

/// Whether `count` items below a node `depth` levels down can still be split into halves within [`STACK`] levels.
fn halves_fit_below(depth: usize, count: usize) -> bool {
    depth + 2 + (usize::BITS - count.leading_zeros()) as usize <= STACK
}

/// An item while its tree is built: its box and layers, and its place in the input.
#[derive(Clone, Copy)]
struct Entry {
    bounds: Aabb,
    layers: Layers,
    index: u32,
}

/// Part `entries` in the middle along the longest axis of their centres' box, whose size is `extent`. Returns where the
/// second half begins.
fn halves_split(entries: &mut [Entry], extent: Vec3) -> usize {
    let axis = if extent.x >= extent.y && extent.x >= extent.z {
        0
    } else if extent.y >= extent.z {
        1
    } else {
        2
    };
    // No two items compare equal, so the halves are those of a full sort whatever the order inside
    // them; only a leaf keeps the order it is given, so only a leaf's items are sorted.
    let along = |a: &Entry, b: &Entry| {
        (a.bounds.center()[axis])
            .total_cmp(&b.bounds.center()[axis])
            .then(a.index.cmp(&b.index))
    };
    let mid = entries.len() / 2;
    entries.select_nth_unstable_by(mid, along);
    let (left, right) = entries.split_at_mut(mid);
    for half in [left, right] {
        if half.len() <= LEAF_SIZE {
            half.sort_unstable_by(along);
        }
    }
    mid
}

/// Into how many slices [`surface_split`] cuts a node along each axis.
const SLICES: usize = 8;

/// From how many items on the two parts of a node are built side by side. Our own choice.
const SIDE_BY_SIDE: usize = 1 << 15;

/// The box around some entries, and how many they are.
#[derive(Clone, Copy)]
struct Heap {
    min: Vec3,
    max: Vec3,
    count: u32,
}

impl Heap {
    const EMPTY: Self = Self {
        min: Vec3::INFINITY,
        max: Vec3::NEG_INFINITY,
        count: 0,
    };

    #[inline]
    fn with(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
            count: self.count + other.count,
        }
    }

    /// What a ray has to do with it by the surface area heuristic: its chance to go through the box, which grows with
    /// the surface, times the entries it is then tested against. Not for an empty one.
    #[inline]
    fn cost(self) -> f32 {
        let s = self.max - self.min;
        (s.x * s.y + s.y * s.z + s.z * s.x) * self.count as f32
    }
}

/// Part `entries` in two where a ray has the least to do ([`Heap::cost`]), over the borders between [`SLICES`] slices of
/// the centres' box `lo` to `hi` on every axis. A few large triangles are parted from many small ones by it, which
/// halves do not do. Returns where the second part begins; `None` when all centres are in one place.
fn surface_split(entries: &mut [Entry], (lo, hi): (Vec3, Vec3)) -> Option<usize> {
    let extent = hi - lo;
    // An axis on which all centres are the same has all of them in its first slice.
    let to_slice = Vec3::select(
        extent.cmpgt(Vec3::ZERO),
        Vec3::splat(SLICES as f32) / extent,
        Vec3::ZERO,
    );
    let slices_of = |e: &Entry| {
        let along = (e.bounds.center() - lo) * to_slice;
        [along.x, along.y, along.z].map(|a| (a as usize).min(SLICES - 1))
    };
    let mut slices = [[Heap::EMPTY; SLICES]; 3];
    for e in entries.iter() {
        let one = Heap {
            min: e.bounds.min,
            max: e.bounds.max,
            count: 1,
        };
        for (axis, k) in slices.iter_mut().zip(slices_of(e)) {
            axis[k] = axis[k].with(one);
        }
    }
    let mut best: Option<(f32, usize, usize)> = None;
    for (axis, slices) in slices.iter().enumerate() {
        // What lies above each border, then what lies below it.
        let mut above = [Heap::EMPTY; SLICES];
        let mut rest = Heap::EMPTY;
        for k in (1..SLICES).rev() {
            rest = rest.with(slices[k]);
            above[k] = rest;
        }
        let mut below = Heap::EMPTY;
        for k in 1..SLICES {
            below = below.with(slices[k - 1]);
            if below.count == 0 || above[k].count == 0 {
                continue;
            }
            let cost = below.cost() + above[k].cost();
            if best.is_none_or(|(least, ..)| cost < least) {
                best = Some((cost, axis, k));
            }
        }
    }
    let (_, axis, border) = best?;
    let mut first = 0;
    for k in 0..entries.len() {
        if slices_of(&entries[k])[axis] < border {
            entries.swap(first, k);
            first += 1;
        }
    }
    Some(first)
}

/// Add the subtree over `entries` (which sit at `offset` in the final item order) to `nodes`, its root first; returns
/// the root's index.
fn build_nodes(
    nodes: &mut Vec<Node>,
    (split, depth): (Split, usize),
    entries: &mut [Entry],
    offset: usize,
) -> u32 {
    // The box around them and the one around their centres.
    let first = entries[0];
    let (mut bounds, mut layers) = (first.bounds, first.layers);
    let (mut lo, mut hi) = (first.bounds.center(), first.bounds.center());
    for e in &entries[1..] {
        bounds = bounds.union(&e.bounds);
        layers = layers.union(e.layers);
        let c = e.bounds.center();
        lo = lo.min(c);
        hi = hi.max(c);
    }
    let count = entries.len();
    let index = nodes.len() as u32;
    let leaf = count <= LEAF_SIZE;
    nodes.push(Node {
        bounds,
        layers,
        kind: Kind::Leaf {
            first: offset as u32,
            count: if leaf { count as u32 } else { 0 },
        },
    });
    if leaf {
        return index;
    }
    // What fits into two leaves is not worth a closer look.
    let by_surface =
        split == Split::Surface && count > 2 * LEAF_SIZE && halves_fit_below(depth + 1, count);
    let mid = by_surface
        .then(|| surface_split(entries, (lo, hi)))
        .flatten()
        .unwrap_or_else(|| halves_split(entries, hi - lo));
    let below = (split, depth + 1);
    let (left, right) = entries.split_at_mut(mid);
    let (left, right) = if split == Split::Surface && count >= SIDE_BY_SIDE {
        let mut beside = Vec::with_capacity(right.len());
        let left = std::thread::scope(|scope| {
            scope.spawn(|| build_nodes(&mut beside, below, right, offset + mid));
            build_nodes(nodes, below, left, offset)
        });
        // They were counted from 0 on.
        let base = nodes.len() as u32;
        nodes.extend(beside.into_iter().map(|mut node| {
            if let Kind::Inner { left, right } = &mut node.kind {
                *left += base;
                *right += base;
            }
            node
        }));
        (left, base)
    } else {
        let left = build_nodes(nodes, below, left, offset);
        (left, build_nodes(nodes, below, right, offset + mid))
    };
    nodes[index as usize].kind = Kind::Inner { left, right };
    index
}

/// The nodes a walk has still to visit, without a heap allocation per query.
struct Stack<N> {
    nodes: [N; STACK],
    len: usize,
}

impl<N: Copy + Default> Stack<N> {
    fn new() -> Self {
        Self {
            nodes: [N::default(); STACK],
            len: 0,
        }
    }

    #[inline]
    fn push(&mut self, node: N) {
        self.nodes[self.len] = node;
        self.len += 1;
    }

    #[inline]
    fn pop(&mut self) -> Option<N> {
        self.len = self.len.checked_sub(1)?;
        Some(self.nodes[self.len])
    }
}

/// A ray made ready to be tested against many boxes, each grown by `pad`.
struct BoxRay<'a> {
    ray: &'a Ray,
    /// One over the direction; `None` when the ray runs along an axis plane (the general test then).
    inverse: Option<Vec3>,
    pad: Vec3,
}

impl<'a> BoxRay<'a> {
    fn new(ray: &'a Ray, pad: f32) -> Self {
        let inverse = ray.dir.recip();
        Self {
            ray,
            inverse: inverse.is_finite().then_some(inverse),
            pad: Vec3::splat(pad),
        }
    }

    /// Where the ray enters the grown box, if before `limit` (0 from inside): the distance of
    /// [`Aabb::raycast`], without the point and the normal nobody asks for here.
    #[inline]
    fn entry(&self, b: &Aabb, limit: f32) -> Option<f32> {
        let (lo, hi) = (b.min - self.pad, b.max + self.pad);
        let Some(inverse) = self.inverse else {
            return Aabb::new(lo, hi).raycast(self.ray, limit).map(|h| h.t);
        };
        let one = (lo - self.ray.origin) * inverse;
        let other = (hi - self.ray.origin) * inverse;
        let near = one.min(other).max_element();
        let far = one.max(other).min_element();
        if near < 0.0 {
            (far > 0.0).then_some(0.0)
        } else {
            (near < far.min(limit)).then_some(near)
        }
    }
}

#[derive(Clone)]
struct Item<T> {
    bounds: Aabb,
    layers: Layers,
    value: T,
}

#[derive(Clone)]
enum Kind {
    Leaf { first: u32, count: u32 },
    Inner { left: u32, right: u32 },
}

#[derive(Clone)]
struct Node {
    bounds: Aabb,
    layers: Layers,
    kind: Kind,
}

/// A bounding volume hierarchy over boxes that carry a value and layers; see the module
/// documentation.
#[derive(Clone)]
pub struct Bvh<T> {
    nodes: Vec<Node>,
    items: Vec<Item<T>>,
    dropped: usize,
    /// [`Bvh::surface`] when the tree was built.
    built_surface: f32,
}

impl<T> Bvh<T> {
    /// Build a tree over `items` (bounds, layers, value). The build splits at the median of the
    /// longest axis of the centres, breaking ties by the order of the input, so it is
    /// deterministic. Items whose bounds are not finite are left out and counted
    /// ([`Bvh::dropped`]).
    pub fn build(items: Vec<(Aabb, Layers, T)>) -> Self {
        Self::build_by(items, Split::Halves)
    }

    /// [`Bvh::build`] for what is built once and asked all the time, as a level's triangles: it takes longer to build
    /// and less time to ask. It splits by the surface area heuristic, which tells a few large items from many small ones.
    pub fn build_for_many_queries(items: Vec<(Aabb, Layers, T)>) -> Self {
        Self::build_by(items, Split::Surface)
    }

    fn build_by(items: Vec<(Aabb, Layers, T)>, split: Split) -> Self {
        let total = items.len();
        let mut slots: Vec<Option<Item<T>>> = Vec::with_capacity(total);
        let mut entries: Vec<Entry> = Vec::with_capacity(total);
        for (bounds, layers, value) in items {
            if bounds.min.is_finite() && bounds.max.is_finite() {
                entries.push(Entry {
                    bounds,
                    layers,
                    index: slots.len() as u32,
                });
                slots.push(Some(Item {
                    bounds,
                    layers,
                    value,
                }));
            }
        }
        let dropped = total - slots.len();
        let mut tree = Self {
            nodes: Vec::new(),
            items: Vec::with_capacity(slots.len()),
            dropped,
            built_surface: 0.0,
        };
        if entries.is_empty() {
            return tree;
        }
        tree.nodes.reserve(entries.len());
        build_nodes(&mut tree.nodes, (split, 0), &mut entries, 0);
        for entry in entries {
            let slot = slots[entry.index as usize].take();
            tree.items.push(slot.expect("each item once"));
        }
        tree.built_surface = tree.surface();
        tree
    }

    /// Give every item the box and layers `now` names for its value and fit the nodes around them,
    /// keeping the tree's shape: far cheaper than [`Bvh::build`] when most of the items stand still.
    /// The answers are those of a tree built anew, only found more slowly the further the items have
    /// moved from where the shape was made for. `false`, with the tree unusable until it is built again,
    /// when a box is not finite or the nodes have grown by more than [`REFIT_LIMIT`].
    #[must_use]
    pub(crate) fn refit(&mut self, now: impl Fn(&T) -> (Aabb, Layers)) -> bool {
        for item in &mut self.items {
            let (bounds, layers) = now(&item.value);
            if !(bounds.min.is_finite() && bounds.max.is_finite()) {
                return false;
            }
            item.bounds = bounds;
            item.layers = layers;
        }
        // A node comes before its children.
        for i in (0..self.nodes.len()).rev() {
            let (bounds, layers) = match self.nodes[i].kind {
                Kind::Leaf { first, count } => {
                    let items = &self.items[first as usize..(first + count) as usize];
                    let first = &items[0];
                    items[1..]
                        .iter()
                        .fold((first.bounds, first.layers), |(b, l), item| {
                            (b.union(&item.bounds), l.union(item.layers))
                        })
                }
                Kind::Inner { left, right } => {
                    let (l, r) = (&self.nodes[left as usize], &self.nodes[right as usize]);
                    (l.bounds.union(&r.bounds), l.layers.union(r.layers))
                }
            };
            self.nodes[i].bounds = bounds;
            self.nodes[i].layers = layers;
        }
        self.surface() <= self.built_surface * REFIT_LIMIT
    }

    /// The surface of all the nodes' boxes together: what a query through the tree costs grows with it.
    fn surface(&self) -> f32 {
        self.nodes
            .iter()
            .map(|n| {
                let s = n.bounds.max - n.bounds.min;
                s.x * s.y + s.y * s.z + s.z * s.x
            })
            .sum()
    }

    /// How many items are in the tree.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the tree holds nothing.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// How many input items were left out for non-finite bounds.
    pub fn dropped(&self) -> usize {
        self.dropped
    }

    /// The box around everything.
    pub fn bounds(&self) -> Option<Aabb> {
        self.nodes.first().map(|n| n.bounds)
    }

    /// The box around everything and all the layers anything is on.
    pub(crate) fn root(&self) -> Option<(Aabb, Layers)> {
        self.nodes.first().map(|n| (n.bounds, n.layers))
    }

    /// The number of levels (0 for an empty tree).
    pub fn depth(&self) -> usize {
        fn go<T>(tree: &Bvh<T>, index: u32) -> usize {
            match tree.nodes[index as usize].kind {
                Kind::Leaf { .. } => 1,
                Kind::Inner { left, right } => 1 + go(tree, left).max(go(tree, right)),
            }
        }
        if self.nodes.is_empty() {
            0
        } else {
            go(self, 0)
        }
    }

    /// Call `visit(depth, bounds, is_leaf)` for every node, parents before children and the left child
    /// first (the root is depth 0): for drawing the tree and for statistics.
    pub fn visit_nodes(&self, visit: &mut impl FnMut(usize, &Aabb, bool)) {
        let mut stack = if self.nodes.is_empty() {
            Vec::new()
        } else {
            vec![(0_u32, 0_usize)]
        };
        while let Some((index, depth)) = stack.pop() {
            let node = &self.nodes[index as usize];
            match node.kind {
                Kind::Leaf { .. } => visit(depth, &node.bounds, true),
                Kind::Inner { left, right } => {
                    visit(depth, &node.bounds, false);
                    stack.push((right, depth + 1));
                    stack.push((left, depth + 1));
                }
            }
        }
    }

    /// Verify the structure: every node's box contains what is under it, and every item is in
    /// exactly one leaf. For tests and debugging.
    pub fn check(&self) -> Result<(), String> {
        let mut seen = vec![false; self.items.len()];
        let mut stack = if self.nodes.is_empty() {
            Vec::new()
        } else {
            vec![0_u32]
        };
        while let Some(i) = stack.pop() {
            let node = &self.nodes[i as usize];
            match node.kind {
                Kind::Leaf { first, count } => {
                    for k in first..first + count {
                        let item = self
                            .items
                            .get(k as usize)
                            .ok_or("a leaf reaches past the items")?;
                        if seen[k as usize] {
                            return Err(format!("item {k} is in two leaves"));
                        }
                        seen[k as usize] = true;
                        if !(node.bounds.contains_point(item.bounds.min)
                            && node.bounds.contains_point(item.bounds.max))
                        {
                            return Err(format!("a leaf does not contain its item {k}"));
                        }
                        if !node.layers.contains(item.layers) {
                            return Err(format!("a leaf's layers miss those of item {k}"));
                        }
                    }
                }
                Kind::Inner { left, right } => {
                    for child in [left, right] {
                        let c = &self.nodes[child as usize];
                        if !(node.bounds.contains_point(c.bounds.min)
                            && node.bounds.contains_point(c.bounds.max))
                        {
                            return Err(format!("node {i} does not contain its child {child}"));
                        }
                        if !node.layers.contains(c.layers) {
                            return Err(format!("node {i} misses the layers of its child {child}"));
                        }
                        stack.push(child);
                    }
                }
            }
        }
        if seen.iter().all(|s| *s) {
            Ok(())
        } else {
            Err("an item is in no leaf".into())
        }
    }

    /// Call `visit` with the value of every item whose box overlaps `region` and whose layers
    /// share a bit with `mask`, in tree order.
    pub fn query_aabb(&self, region: &Aabb, mask: Layers, visit: &mut impl FnMut(&T)) {
        let mut stack = Stack::<u32>::new();
        if !self.nodes.is_empty() {
            stack.push(0);
        }
        while let Some(i) = stack.pop() {
            let node = &self.nodes[i as usize];
            if !node.layers.intersects(mask) || !node.bounds.overlaps(region) {
                continue;
            }
            match node.kind {
                Kind::Leaf { first, count } => {
                    for item in &self.items[first as usize..(first + count) as usize] {
                        if item.layers.intersects(mask) && item.bounds.overlaps(region) {
                            visit(&item.value);
                        }
                    }
                }
                Kind::Inner { left, right } => {
                    stack.push(right);
                    stack.push(left);
                }
            }
        }
    }

    /// Give each item the layers `layers_of` names for it (`None`: as they are). The masks of the
    /// tree's nodes are not made again, so an item may only be given layers it was built with, or
    /// fewer.
    fn set_item_layers(&mut self, layers_of: impl Fn(&T) -> Option<Layers>) {
        for item in &mut self.items {
            if let Some(layers) = layers_of(&item.value) {
                item.layers = layers;
            }
        }
    }

    /// Find the nearest hit along `ray` up to `max_t`. Every item whose box, **grown by `inflate`
    /// on all sides**, the ray reaches before the best hit so far is offered to `hit(value,
    /// best_t)`, which does the exact test and returns the distance of its hit if that is no
    /// farther than `best_t`. Growing the boxes by a radius turns this into a sweep of a sphere
    /// (the caller's exact test then measures the sphere, not the ray). Nodes are visited nearest
    /// first, so most of the tree is never touched.
    pub fn query_ray(
        &self,
        ray: &Ray,
        max_t: f32,
        mask: Layers,
        inflate: f32,
        hit: &mut impl FnMut(&T, f32) -> Option<f32>,
    ) -> Option<(f32, &T)> {
        if self.nodes.is_empty() {
            return None;
        }
        // A box with no thickness (a floor or a wall triangle that is axis aligned) would be
        // missed by the slab test, since the ray enters and leaves it at the same instant: pad
        // every box a little. The caller's exact test makes the final decision.
        let boxes = BoxRay::new(ray, inflate.max(BOX_PADDING));
        let mut best_t = max_t;
        let mut best: Option<(f32, &T)> = None;
        let root_t = boxes.entry(&self.nodes[0].bounds, best_t)?;
        let mut stack = Stack::<(u32, f32)>::new();
        stack.push((0, root_t));
        while let Some((i, t_enter)) = stack.pop() {
            if t_enter > best_t {
                continue;
            }
            let node = &self.nodes[i as usize];
            if !node.layers.intersects(mask) {
                continue;
            }
            match node.kind {
                Kind::Leaf { first, count } => {
                    for item in &self.items[first as usize..(first + count) as usize] {
                        if !item.layers.intersects(mask) {
                            continue;
                        }
                        let Some(t_item) = boxes.entry(&item.bounds, best_t) else {
                            continue;
                        };
                        if t_item > best_t {
                            continue;
                        }
                        if let Some(t) = hit(&item.value, best_t)
                            && (best.is_none() || t < best_t)
                            && t <= best_t
                        {
                            best_t = t;
                            best = Some((t, &item.value));
                        }
                    }
                }
                Kind::Inner { left, right } => {
                    let l = boxes.entry(&self.nodes[left as usize].bounds, best_t);
                    let r = boxes.entry(&self.nodes[right as usize].bounds, best_t);
                    match (l, r) {
                        (Some(lt), Some(rt)) => {
                            // Push the farther child first so the nearer pops first.
                            if lt <= rt {
                                stack.push((right, rt));
                                stack.push((left, lt));
                            } else {
                                stack.push((left, lt));
                                stack.push((right, rt));
                            }
                        }
                        (Some(lt), None) => stack.push((left, lt)),
                        (None, Some(rt)) => stack.push((right, rt)),
                        (None, None) => {}
                    }
                }
            }
        }
        best
    }
}

/// A triangle.
///
/// ```
/// use ss2_core::math::Vec3;
/// use ss2_physics::geometry::Ray;
/// use ss2_physics::spatial::{Layers, TriMesh};
///
/// // A floor: two triangles. A ray from above hits it where it lands.
/// let floor = [Vec3::new(-5.0, 0.0, -5.0), Vec3::new(5.0, 0.0, -5.0), Vec3::new(5.0, 0.0, 5.0), Vec3::new(-5.0, 0.0, 5.0)];
/// let mesh = TriMesh::new(&floor, &[0, 2, 1, 0, 3, 2]).unwrap();
/// let down = Ray::new(Vec3::new(1.0, 3.0, 1.0), Vec3::NEG_Y).unwrap();
/// let hit = mesh.raycast(&down, 100.0, Layers::ALL).unwrap();
/// assert!((hit.t - 3.0).abs() < 1e-5 && hit.normal == Vec3::Y);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Triangle {
    /// The first corner.
    pub a: Vec3,
    /// The second corner.
    pub b: Vec3,
    /// The third corner.
    pub c: Vec3,
}

/// A ray's hit on a [`Triangle`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TriHit {
    /// Distance along the ray.
    pub t: f32,
    /// The point.
    pub point: Vec3,
    /// The face normal, unit, turned to face the ray (triangles are two-sided).
    pub normal: Vec3,
}

/// How far from a shape of `radius` a triangle is at least that it cannot touch on the first `within` metres of a way of
/// `len`: with room for the rounding of a level's coordinates. Nothing is out of reach within an infinite way: the whole
/// look, which the tests compare with.
fn out_of_reach(radius: f32, len: f32, within: f32) -> f32 {
    if within == f32::INFINITY {
        return within;
    }
    let way = len.min(within);
    radius + way + 0.02 + way * 1e-5
}

impl Triangle {
    /// A triangle.
    pub fn new(a: Vec3, b: Vec3, c: Vec3) -> Self {
        Self { a, b, c }
    }

    /// The normal of the front, the side from which the corners run anticlockwise; not of unit length.
    fn turned_normal(&self) -> Vec3 {
        (self.b - self.a).cross(self.c - self.a)
    }

    /// The box around the triangle.
    pub fn aabb(&self) -> Aabb {
        Aabb::new(
            self.a.min(self.b).min(self.c),
            self.a.max(self.b).max(self.c),
        )
    }

    /// Whether the corners are (nearly) on a line, so the triangle has no area to hit.
    pub fn is_degenerate(&self) -> bool {
        let (ab, ac) = (self.b - self.a, self.c - self.a);
        ab.cross(ac).length_squared()
            <= 1e-12 * (ab.length_squared() * ac.length_squared()).max(1e-12)
    }

    /// Cast a ray at the triangle, at most `max_t` long (the Möller-Trumbore method, two-sided).
    pub fn raycast(&self, ray: &Ray, max_t: f32) -> Option<TriHit> {
        const TOLERANCE: f32 = 1e-6; // lets a ray through the seam between two triangles
        let (e1, e2) = (self.b - self.a, self.c - self.a);
        let p = ray.dir.cross(e2);
        let det = e1.dot(p);
        if det.abs() < 1e-12 {
            return None;
        }
        let inv = 1.0 / det;
        let s = ray.origin - self.a;
        let u = s.dot(p) * inv;
        if !(-TOLERANCE..=1.0 + TOLERANCE).contains(&u) {
            return None;
        }
        let q = s.cross(e1);
        let v = ray.dir.dot(q) * inv;
        if v < -TOLERANCE || u + v > 1.0 + TOLERANCE {
            return None;
        }
        let t = e2.dot(q) * inv;
        if !(0.0..=max_t).contains(&t) {
            return None;
        }
        let mut normal = e1.cross(e2).try_normalize()?;
        if normal.dot(ray.dir) > 0.0 {
            normal = -normal;
        }
        Some(TriHit {
            t,
            point: ray.point_at(t),
            normal,
        })
    }

    /// Move a sphere from `center` by `delta` and find when it first touches this triangle. The
    /// sphere's centre is a ray against the rounded triangle slab: the triangle moved by the radius
    /// up and down its normal (the faces) and the three edges as capsules (whose round ends are
    /// the corners). A sphere that already overlaps the triangle is reported at 0 with the
    /// direction to push it out.
    pub fn sweep_sphere(&self, center: Vec3, radius: f32, delta: Vec3) -> Option<SweepHit> {
        self.sphere_sweep(center, radius, delta, f32::MAX)
    }

    /// [`Self::sweep_sphere`] for whoever has a touch after `within` metres already: a triangle that cannot be touched
    /// earlier is not looked at closely, and may be missed.
    pub(crate) fn sphere_sweep(
        &self,
        center: Vec3,
        radius: f32,
        delta: Vec3,
        within: f32,
    ) -> Option<SweepHit> {
        if !center.is_finite() || !delta.is_finite() || !radius.is_finite() || radius < 0.0 {
            return None;
        }
        let normal = (self.b - self.a).cross(self.c - self.a).try_normalize()?;
        let nearest = self.closest_point(center);
        if (center - nearest).length_squared() < radius * radius {
            let push = (center - nearest)
                .try_normalize()
                .unwrap_or(if normal.dot(delta) <= 0.0 {
                    normal
                } else {
                    -normal
                });
            return Some(SweepHit {
                t: 0.0,
                position: center,
                normal: push,
                overlapping_at_start: true,
            });
        }
        let len = delta.length();
        if (center - nearest).length_squared() > out_of_reach(radius, len, within).powi(2) {
            return None;
        }
        let ray = Ray::new(center, delta).filter(|_| len > 1e-12)?;
        let mut best = f32::MAX;
        for sign in [1.0_f32, -1.0] {
            let lift = normal * (radius * sign);
            let shifted = Triangle::new(self.a + lift, self.b + lift, self.c + lift);
            if let Some(h) = shifted.raycast(&ray, len) {
                best = best.min(h.t);
            }
        }
        for (p, q) in [(self.a, self.b), (self.b, self.c), (self.c, self.a)] {
            if let Some(h) = Capsule::new(p, q, radius).raycast(&ray, len) {
                best = best.min(h.t);
            }
        }
        if best == f32::MAX {
            return None;
        }
        let t = best / len;
        let position = center + delta * t;
        let contact_normal = (position - self.closest_point(position))
            .try_normalize()
            .unwrap_or(if normal.dot(delta) <= 0.0 {
                normal
            } else {
                -normal
            });
        Some(SweepHit {
            t,
            position,
            normal: contact_normal,
            overlapping_at_start: false,
        })
    }

    /// The nearest pair of points between the segment `p..q` and the triangle: the one on the
    /// segment, then the one on the triangle. A segment through the triangle gives the crossing
    /// point twice. Away from the triangle the nearest pair has an end of the segment or an edge
    /// of the triangle in it, so those are all that is compared.
    pub fn closest_points_segment(&self, p: Vec3, q: Vec3) -> (Vec3, Vec3) {
        let len = (q - p).length();
        if let Some(ray) = Ray::new(p, q - p)
            && let Some(h) = self.raycast(&ray, len)
        {
            return (h.point, h.point);
        }
        let mut best = (p, self.closest_point(p));
        let mut best_d = (best.0 - best.1).length_squared();
        let mut pairs = [(q, self.closest_point(q)); 4];
        for (slot, (a, b)) in
            pairs[1..]
                .iter_mut()
                .zip([(self.a, self.b), (self.b, self.c), (self.c, self.a)])
        {
            *slot = closest_points_segment_segment(p, q, a, b);
        }
        for pair in pairs {
            let d = (pair.0 - pair.1).length_squared();
            if d < best_d {
                best_d = d;
                best = pair;
            }
        }
        best
    }

    /// Whether the capsule around the segment `p..q` with `radius` touches the triangle.
    pub fn overlaps_capsule(&self, p: Vec3, q: Vec3, radius: f32) -> bool {
        let (on_segment, on_triangle) = self.closest_points_segment(p, q);
        (on_segment - on_triangle).length_squared() <= radius * radius
    }

    /// Move the capsule around the segment `a..b` (with `radius`) by `delta` and find when it
    /// first touches this triangle; [`SweepHit::position`] is the middle of the segment then.
    ///
    /// A capsule is a segment grown by a radius, so the first contact is one of: an end of the
    /// segment (a sphere sweep against the whole triangle), a corner of the triangle against the
    /// segment (a ray from the corner, backwards, against the capsule), or an edge of the
    /// triangle against the inside of the segment (a ray against the two faces of the
    /// parallelogram the edge and the segment span, moved out by the radius). The earliest of
    /// those is exact. A capsule that already overlaps the triangle is reported at 0 with the
    /// direction to push it out.
    pub fn sweep_capsule(&self, a: Vec3, b: Vec3, radius: f32, delta: Vec3) -> Option<SweepHit> {
        self.capsule_sweep(a, b, radius, delta, f32::MAX)
    }

    /// [`Self::sweep_capsule`] for whoever has a touch after `within` metres already: a triangle that cannot be touched
    /// earlier is not looked at closely, and may be missed (T03-109: around a boss as tall as a house are thousands of
    /// triangles, and he always touches one of them).
    pub(crate) fn capsule_sweep(
        &self,
        a: Vec3,
        b: Vec3,
        radius: f32,
        delta: Vec3,
        within: f32,
    ) -> Option<SweepHit> {
        self.capsule_sweep_of(None, a, b, radius, delta, within)
    }

    /// [`Self::capsule_sweep`] for a part of a body with its middle at `of`: where the triangle goes right through
    /// the segment, the way out is to the side that middle is on, whichever way the capsule goes (T09-876). With no
    /// body to ask it is against the movement.
    fn capsule_sweep_of(
        &self,
        of: Option<Vec3>,
        a: Vec3,
        b: Vec3,
        radius: f32,
        delta: Vec3,
        within: f32,
    ) -> Option<SweepHit> {
        if !a.is_finite()
            || !b.is_finite()
            || !delta.is_finite()
            || !radius.is_finite()
            || radius < 0.0
        {
            return None;
        }
        let normal = (self.b - self.a).cross(self.c - self.a).try_normalize()?;
        let side = of.map_or(0.0, |middle| (middle - self.a).dot(normal));
        let away = if side > 0.0 || (side == 0.0 && normal.dot(delta) <= 0.0) {
            normal
        } else {
            -normal
        };
        // Distance to the plane is linear, so over the whole sweep it is smallest at a corner of
        // the swept segment: if all four stay further than the radius on one side, nothing
        // touches (the common case of a capsule walking above a floor). A tenth of a millimetre
        // is kept against rounding.
        let plane = |p: Vec3| (p - self.a).dot(normal);
        let ends = [a, b, a + delta, b + delta].map(plane);
        let clear = radius + 1e-4;
        if ends.iter().all(|&d| d > clear) || ends.iter().all(|&d| d < -clear) {
            return None;
        }
        let len = delta.length();
        let far = out_of_reach(radius, len, within);
        // The ball around the triangle first: it takes a tenth of the time.
        let center = (self.a + self.b + self.c) / 3.0;
        let corners = [self.a, self.b, self.c].map(|p| (p - center).length_squared());
        let size = corners.into_iter().fold(0.0, f32::max).sqrt();
        let nearest = closest_on_segment(a, b, center);
        if (center - nearest).length_squared() > (size + far).powi(2) {
            return None;
        }
        let middle = (a + b) * 0.5;
        let (on_segment, on_triangle) = self.closest_points_segment(a, b);
        if (on_segment - on_triangle).length_squared() < radius * radius {
            return Some(SweepHit {
                t: 0.0,
                position: middle,
                normal: (on_segment - on_triangle).try_normalize().unwrap_or(away),
                overlapping_at_start: true,
            });
        }
        if len <= 1e-12 || (on_segment - on_triangle).length_squared() > far.powi(2) {
            return None;
        }
        let dir = delta / len;
        let mut best = f32::MAX;
        for end in [a, b] {
            if let Some(h) = self.sphere_sweep(end, radius, delta, within) {
                best = best.min(h.t * len);
            }
        }
        let body = Capsule::new(a, b, radius);
        for corner in [self.a, self.b, self.c] {
            let back = Ray {
                origin: corner,
                dir: -dir,
            };
            if let Some(h) = body.raycast(&back, len) {
                best = best.min(h.t);
            }
        }
        let axis = b - a;
        for (p, q) in [(self.a, self.b), (self.b, self.c), (self.c, self.a)] {
            if let Some(t) = edge_against_axis(p, q - p, a, axis, radius, dir, len) {
                best = best.min(t);
            }
        }
        if best == f32::MAX {
            return None;
        }
        let t = best / len;
        let shift = delta * t;
        let (on_segment, on_triangle) = self.closest_points_segment(a + shift, b + shift);
        Some(SweepHit {
            t,
            position: middle + shift,
            normal: (on_segment - on_triangle).try_normalize().unwrap_or(away),
            overlapping_at_start: false,
        })
    }

    /// The candidate separating directions of the triangle and an axis-aligned box: the box's
    /// three axes, the triangle's normal and each edge crossed with each box axis (unit; a
    /// direction that vanishes, from parallel edges, is left as zero and skipped).
    fn box_axes(&self) -> [Vec3; 13] {
        let mut axes = [Vec3::ZERO; 13];
        axes[0] = Vec3::X;
        axes[1] = Vec3::Y;
        axes[2] = Vec3::Z;
        axes[3] = (self.b - self.a).cross(self.c - self.a);
        let mut k = 4;
        for edge in [self.b - self.a, self.c - self.b, self.a - self.c] {
            for unit in [Vec3::X, Vec3::Y, Vec3::Z] {
                axes[k] = edge.cross(unit);
                k += 1;
            }
        }
        for axis in &mut axes {
            *axis = if axis.length_squared() > 1e-20 {
                axis.normalize()
            } else {
                Vec3::ZERO
            };
        }
        axes
    }

    /// The triangle's extent along `axis`.
    fn project(&self, axis: Vec3) -> (f32, f32) {
        let (pa, pb, pc) = (self.a.dot(axis), self.b.dot(axis), self.c.dot(axis));
        (pa.min(pb).min(pc), pa.max(pb).max(pc))
    }

    /// Whether the axis-aligned box and the triangle share any point (the separating axis test).
    pub fn overlaps_aabb(&self, region: &Aabb) -> bool {
        let (center, half) = (region.center(), region.half_extents());
        self.box_axes()
            .into_iter()
            .filter(|axis| *axis != Vec3::ZERO)
            .all(|axis| {
                let (lo, hi) = self.project(axis);
                let (c, r) = (center.dot(axis), half.dot(axis.abs()));
                c + r >= lo && c - r <= hi
            })
    }

    /// Move an axis-aligned box (its `center` and `half` size) by `delta` and find when it first
    /// touches this triangle; [`SweepHit::position`] is the box's centre then.
    ///
    /// The separating axis test in motion: along each candidate axis the box's interval slides
    /// over the triangle's, which gives the time it starts and stops overlapping there; the shapes
    /// meet when they overlap along every axis at once, so contact begins at the latest start and
    /// the normal is that axis. A box that only grazes a face it slides along is not a hit; one
    /// that already overlaps the triangle is reported at 0 with the axis of least penetration as
    /// the way out.
    pub fn sweep_aabb(&self, center: Vec3, half: Vec3, delta: Vec3) -> Option<SweepHit> {
        if !center.is_finite()
            || !delta.is_finite()
            || !half.is_finite()
            || !half.cmpge(Vec3::ZERO).all()
        {
            return None;
        }
        // A triangle with no area has nothing to touch (as for the other sweeps).
        (self.b - self.a).cross(self.c - self.a).try_normalize()?;
        let (mut enter, mut exit) = (f32::NEG_INFINITY, f32::INFINITY);
        let mut enter_normal = Vec3::ZERO;
        let mut overlapping = true;
        let (mut least, mut way_out) = (f32::INFINITY, Vec3::Y);
        for axis in self.box_axes() {
            if axis == Vec3::ZERO {
                continue;
            }
            let (lo, hi) = self.project(axis);
            let (c, r) = (center.dot(axis), half.dot(axis.abs()));
            // How far the box must move up or down the axis to stop overlapping there.
            let (push_up, push_down) = (hi - (c - r), (c + r) - lo);
            if push_up <= 0.0 || push_down <= 0.0 {
                overlapping = false;
            } else {
                let (depth, out) = if push_up < push_down {
                    (push_up, axis)
                } else {
                    (push_down, -axis)
                };
                if depth < least {
                    least = depth;
                    way_out = out;
                }
            }
            let v = delta.dot(axis);
            if v == 0.0 {
                if push_up <= 0.0 || push_down <= 0.0 {
                    return None;
                }
                continue;
            }
            let (t0, t1, normal) = if v > 0.0 {
                ((lo - (c + r)) / v, (hi - (c - r)) / v, -axis)
            } else {
                ((hi - (c - r)) / v, (lo - (c + r)) / v, axis)
            };
            if t0 > enter {
                enter = t0;
                enter_normal = normal;
            }
            exit = exit.min(t1);
        }
        if overlapping {
            return Some(SweepHit {
                t: 0.0,
                position: center,
                normal: way_out,
                overlapping_at_start: true,
            });
        }
        if !(0.0..=1.0).contains(&enter) || enter >= exit {
            return None;
        }
        Some(SweepHit {
            t: enter,
            position: center + delta * enter,
            normal: enter_normal,
            overlapping_at_start: false,
        })
    }

    /// The point of the triangle nearest to `p`.
    pub fn closest_point(&self, p: Vec3) -> Vec3 {
        let (a, b, c) = (self.a, self.b, self.c);
        let (ab, ac, ap) = (b - a, c - a, p - a);
        let (d1, d2) = (ab.dot(ap), ac.dot(ap));
        if d1 <= 0.0 && d2 <= 0.0 {
            return a;
        }
        let bp = p - b;
        let (d3, d4) = (ab.dot(bp), ac.dot(bp));
        if d3 >= 0.0 && d4 <= d3 {
            return b;
        }
        let vc = d1 * d4 - d3 * d2;
        if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
            return a + ab * (d1 / (d1 - d3));
        }
        let cp = p - c;
        let (d5, d6) = (ab.dot(cp), ac.dot(cp));
        if d6 >= 0.0 && d5 <= d6 {
            return c;
        }
        let vb = d5 * d2 - d1 * d6;
        if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
            return a + ac * (d2 / (d2 - d6));
        }
        let va = d3 * d6 - d5 * d4;
        if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
            return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
        }
        let denom = 1.0 / (va + vb + vc);
        a + ab * (vb * denom) + ac * (vc * denom)
    }
}

/// When a moving segment (starting at `a`, spanning `axis`, moving along the unit `dir`) first
/// comes within `radius` of the inside of the edge `p..p + edge`, within `len`: a ray from the
/// origin along `dir` against the two faces of the parallelogram `(p - a) + u * edge - v * axis`
/// (`u`, `v` in 0..=1) moved out by `radius` along its normal. The rounded rims of that shape are
/// the ends of the segment and of the edge, which the other tests of a capsule sweep cover; so are
/// a segment and an edge that are parallel (`None`).
fn edge_against_axis(
    p: Vec3,
    edge: Vec3,
    a: Vec3,
    axis: Vec3,
    radius: f32,
    dir: Vec3,
    len: f32,
) -> Option<f32> {
    let n = edge.cross(axis).try_normalize()?;
    let approach = dir.dot(n);
    if approach.abs() <= 1e-9 {
        return None;
    }
    let (ee, ea, aa) = (edge.dot(edge), edge.dot(axis), axis.dot(axis));
    let det = ee * aa - ea * ea;
    if det <= 1e-20 {
        return None;
    }
    let base = p - a;
    let mut best: Option<f32> = None;
    for sign in [1.0_f32, -1.0] {
        let corner = base + n * (radius * sign);
        let t = corner.dot(n) / approach;
        if !(0.0..=len).contains(&t) {
            continue;
        }
        // Where the ray meets the face's plane, in the parallelogram's own coordinates.
        let w = dir * t - corner;
        let (we, wa) = (w.dot(edge), w.dot(axis));
        let u = (we * aa - wa * ea) / det;
        let v = (we * ea - wa * ee) / det;
        if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
            best = Some(best.map_or(t, |b: f32| b.min(t)));
        }
    }
    best
}

/// Why a mesh could not be built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeshError {
    /// The index list is not made of triples.
    IndexCountNotMultipleOfThree(usize),
    /// An index points past the vertices.
    IndexOutOfRange {
        /// The index.
        index: u32,
        /// How many vertices there are.
        vertices: usize,
    },
    /// A vertex is NaN or infinite.
    NonFiniteVertex(usize),
}

impl fmt::Display for MeshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::IndexCountNotMultipleOfThree(n) => {
                write!(f, "{n} indices is not a whole number of triangles")
            }
            Self::IndexOutOfRange { index, vertices } => {
                write!(f, "index {index} with only {vertices} vertices")
            }
            Self::NonFiniteVertex(i) => write!(f, "vertex {i} is not finite"),
        }
    }
}

impl std::error::Error for MeshError {}

/// A ray's hit on a [`TriMesh`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshHit {
    /// Distance along the ray.
    pub t: f32,
    /// The point.
    pub point: Vec3,
    /// The face normal, unit, facing the ray.
    pub normal: Vec3,
    /// Which triangle (its index in the mesh).
    pub triangle: u32,
}

/// A triangle mesh with a BVH over its triangles: the static world's collision geometry.
pub struct TriMesh {
    triangles: Vec<Triangle>,
    layers: Vec<Layers>,
    /// The triangles that stop a shot at their front only ([`TriMesh::set_one_sided`]); empty: none.
    one_sided: Vec<bool>,
    /// The one-sided triangles a moving shape touches from both sides ([`TriMesh::set_double_sided`]); empty: none.
    double_sided: Vec<bool>,
    bvh: Bvh<u32>,
    dropped_degenerate: usize,
}

impl TriMesh {
    /// Build a mesh from vertices and triangle indices. Triangles with no area are left out and
    /// counted ([`TriMesh::dropped_degenerate`]); every triangle starts on all layers.
    pub fn new(vertices: &[Vec3], indices: &[u32]) -> Result<Self, MeshError> {
        if !indices.len().is_multiple_of(3) {
            return Err(MeshError::IndexCountNotMultipleOfThree(indices.len()));
        }
        if let Some(i) = vertices.iter().position(|v| !v.is_finite()) {
            return Err(MeshError::NonFiniteVertex(i));
        }
        if let Some(index) = indices
            .iter()
            .copied()
            .find(|i| *i as usize >= vertices.len())
        {
            return Err(MeshError::IndexOutOfRange {
                index,
                vertices: vertices.len(),
            });
        }
        let mut triangles = Vec::new();
        let mut dropped_degenerate = 0;
        for tri in indices.as_chunks::<3>().0 {
            let t = Triangle::new(
                vertices[tri[0] as usize],
                vertices[tri[1] as usize],
                vertices[tri[2] as usize],
            );
            if t.is_degenerate() {
                dropped_degenerate += 1;
            } else {
                triangles.push(t);
            }
        }
        let layers = vec![Layers::ALL; triangles.len()];
        let mut mesh = Self {
            triangles,
            layers,
            one_sided: Vec::new(),
            double_sided: Vec::new(),
            bvh: Bvh::build(Vec::new()),
            dropped_degenerate,
        };
        mesh.rebuild();
        Ok(mesh)
    }

    fn rebuild(&mut self) {
        let items = self
            .triangles
            .iter()
            .zip(&self.layers)
            .enumerate()
            .map(|(i, (t, l))| (t.aabb(), *l, i as u32))
            .collect();
        self.bvh = Bvh::build_for_many_queries(items);
    }

    /// Take triangles out of every query, or put them back: `(range, solid)` in order, a later
    /// entry winning. A removed triangle keeps its index, so the others keep theirs (a broken
    /// piece of scenery, RFC 0007 amendment 3). [`TriMesh::set_all_layers`] puts all back.
    pub fn set_solid(&mut self, changes: &[(Range<u32>, bool)]) {
        if changes.is_empty() {
            return;
        }
        // Written down by triangle first: a loaded game or a chapter tells of everything in the level that breaks, and
        // looking each triangle up in that list took a tenth of a second (T02-049).
        let mut told = vec![None; self.triangles.len()];
        for (range, solid) in changes {
            let named = told.iter_mut().zip(&self.layers);
            for (told, own) in named.skip(range.start as usize).take(range.len()) {
                *told = Some(if *solid { *own } else { Layers::NONE });
            }
        }
        self.bvh.set_item_layers(|&i| told[i as usize]);
    }

    /// How many triangles the mesh has.
    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }

    /// Triangle `i`.
    pub fn triangle(&self, i: u32) -> Triangle {
        self.triangles[i as usize]
    }

    /// How many degenerate triangles were left out.
    pub fn dropped_degenerate(&self) -> usize {
        self.dropped_degenerate
    }

    /// The box around the whole mesh.
    pub fn bounds(&self) -> Option<Aabb> {
        self.bvh.bounds()
    }

    /// Put every triangle on `layers` (for instance, the world on a "static" layer).
    pub fn set_all_layers(&mut self, layers: Layers) {
        self.layers.iter_mut().for_each(|l| *l = layers);
        self.rebuild();
    }

    /// Say which triangles have a front only, one entry per triangle (T07-062): the queries for shots
    /// ([`TriMesh::raycast_front`], [`TriMesh::raycast_all_front`], [`TriMesh::sweep_sphere_front`]) pass through one
    /// from behind. The front is the side from which the corners run anticlockwise. Every other query meets both
    /// sides, and a triangle without an entry has two.
    pub fn set_one_sided(&mut self, one_sided: Vec<bool>) {
        self.one_sided = one_sided;
    }

    /// Say which triangles' surfaces are double-sided, one entry per triangle (T07-062). Such a triangle of those
    /// [`TriMesh::set_one_sided`] names still lets a ray pass from behind, but [`TriMesh::sweep_sphere_front`] touches
    /// it from both sides: the original turns it towards whatever body meets it.
    pub fn set_double_sided(&mut self, double_sided: Vec<bool>) {
        self.double_sided = double_sided;
    }

    /// Whether what comes along `dir` meets triangle `i` from behind, where it has no face.
    fn back_faces(&self, i: u32, dir: Vec3) -> bool {
        self.one_sided.get(i as usize) == Some(&true)
            && self.triangles[i as usize].turned_normal().dot(dir) > 0.0
    }

    /// The nearest triangle the ray hits within `max_t`, among triangles on a layer of `mask`.
    pub fn raycast(&self, ray: &Ray, max_t: f32, mask: Layers) -> Option<MeshHit> {
        self.nearest_hit(ray, max_t, mask, false)
    }

    /// [`TriMesh::raycast`] for a shot: through one-sided triangles from behind ([`TriMesh::set_one_sided`]).
    pub fn raycast_front(&self, ray: &Ray, max_t: f32, mask: Layers) -> Option<MeshHit> {
        self.nearest_hit(ray, max_t, mask, true)
    }

    fn nearest_hit(&self, ray: &Ray, max_t: f32, mask: Layers, front: bool) -> Option<MeshHit> {
        let mut found: Option<(TriHit, u32)> = None;
        self.bvh.query_ray(ray, max_t, mask, 0.0, &mut |i, best| {
            let hit = self.triangles[*i as usize].raycast(ray, best)?;
            if front && self.back_faces(*i, ray.dir) {
                return None;
            }
            // The nearest wins, and a tie (a ray through the seam of two triangles) goes to the lower index, so the
            // answer does not depend on the shape of the tree.
            if (found.as_ref()).is_none_or(|(f, j)| hit.t < f.t || (hit.t == f.t && *i < *j)) {
                found = Some((hit, *i));
            }
            Some(hit.t)
        });
        let (hit, triangle) = found?;
        Some(MeshHit {
            t: hit.t,
            point: hit.point,
            normal: hit.normal,
            triangle,
        })
    }

    /// Every triangle the ray crosses within `max_t`, among triangles on a layer of `mask`,
    /// **appended** to `out` nearest first; hits at the same distance (a ray through the seam of
    /// two triangles meets both) are ordered by triangle index.
    pub fn raycast_all(&self, ray: &Ray, max_t: f32, mask: Layers, out: &mut Vec<MeshHit>) {
        self.all_hits(ray, max_t, mask, false, out);
    }

    /// [`TriMesh::raycast_all`] for a shot: through one-sided triangles from behind ([`TriMesh::set_one_sided`]).
    pub fn raycast_all_front(&self, ray: &Ray, max_t: f32, mask: Layers, out: &mut Vec<MeshHit>) {
        self.all_hits(ray, max_t, mask, true, out);
    }

    fn all_hits(&self, ray: &Ray, max_t: f32, mask: Layers, front: bool, out: &mut Vec<MeshHit>) {
        let start = out.len();
        self.bvh.query_ray(ray, max_t, mask, 0.0, &mut |i, _| {
            if let Some(hit) = self.triangles[*i as usize].raycast(ray, max_t)
                && !(front && self.back_faces(*i, ray.dir))
            {
                out.push(MeshHit {
                    t: hit.t,
                    point: hit.point,
                    normal: hit.normal,
                    triangle: *i,
                });
            }
            // Never claim a hit, so the tree keeps offering every triangle the ray reaches.
            None
        });
        out[start..].sort_by(|a, b| a.t.total_cmp(&b.t).then(a.triangle.cmp(&b.triangle)));
    }

    /// The first triangle a moving shape touches: `center` is where the shape starts, `reach` the
    /// half size of the box around it, and `test` the exact sweep against one triangle (a fraction
    /// of `delta`), which may leave out a touch farther than the metres it is given: those of the
    /// nearest touch so far. The nearest wins, and a tie goes to the lower triangle index, so the answer
    /// does not depend on the shape of the tree.
    fn first_touch(
        &self,
        center: Vec3,
        reach: Vec3,
        delta: Vec3,
        mask: Layers,
        test: impl Fn(u32, &Triangle, f32) -> Option<SweepHit>,
    ) -> Option<(SweepHit, u32)> {
        let len = delta.length();
        let mut found: Option<(SweepHit, u32, f32)> = None;
        let mut offer = |hit: SweepHit, i: u32, distance: f32| {
            if found
                .as_ref()
                .is_none_or(|(_, j, d)| distance < *d || (distance == *d && i < *j))
            {
                found = Some((hit, i, distance));
            }
        };
        if len <= 1e-12 {
            let region = Aabb::from_center_half(center, reach);
            self.bvh.query_aabb(&region, mask, &mut |i| {
                if let Some(h) = test(*i, &self.triangles[*i as usize], len) {
                    offer(h, *i, 0.0);
                }
            });
        } else {
            let ray = Ray::new(center, delta)?;
            self.bvh
                .query_ray(&ray, len, mask, reach.max_element(), &mut |i, best| {
                    let hit = test(*i, &self.triangles[*i as usize], best)?;
                    let distance = hit.t * len;
                    if distance > best {
                        return None;
                    }
                    offer(hit, *i, distance);
                    Some(distance)
                });
        }
        found.map(|(hit, i, _)| (hit, i))
    }

    /// Move a sphere from `center` by `delta` and find the first triangle it touches, among
    /// triangles on a layer of `mask`: the sweep, and the triangle's index (the lower index of
    /// two at the same distance). A sphere that already overlaps a triangle is reported at
    /// `t = 0`. A zero `delta` checks for overlap only.
    pub fn sweep_sphere(
        &self,
        center: Vec3,
        radius: f32,
        delta: Vec3,
        mask: Layers,
    ) -> Option<(SweepHit, u32)> {
        if !center.is_finite() || !delta.is_finite() || !radius.is_finite() || radius < 0.0 {
            return None;
        }
        self.first_touch(center, Vec3::splat(radius), delta, mask, |_, t, best| {
            t.sphere_sweep(center, radius, delta, best)
        })
    }

    /// [`TriMesh::sweep_sphere`] for a projectile: a one-sided triangle ([`TriMesh::set_one_sided`]) is touched only
    /// while the middle of the sphere starts in front of it, unless its surface is double-sided
    /// ([`TriMesh::set_double_sided`]).
    pub fn sweep_sphere_front(
        &self,
        center: Vec3,
        radius: f32,
        delta: Vec3,
        mask: Layers,
    ) -> Option<(SweepHit, u32)> {
        if !center.is_finite() || !delta.is_finite() || !radius.is_finite() || radius < 0.0 {
            return None;
        }
        self.first_touch(center, Vec3::splat(radius), delta, mask, |i, t, best| {
            (!self.is_behind(i, center)).then(|| t.sphere_sweep(center, radius, delta, best))?
        })
    }

    /// Whether a body whose middle is at `middle` is behind triangle `i`, where it has no face for it: a one-sided
    /// triangle ([`TriMesh::set_one_sided`]) whose surface is not double-sided ([`TriMesh::set_double_sided`]).
    fn is_behind(&self, i: u32, middle: Vec3) -> bool {
        /// What lies on a face and has sunk in by rounding is still in front of it.
        const GIVE: f32 = 1e-3;
        let t = &self.triangles[i as usize];
        self.one_sided.get(i as usize) == Some(&true)
            && self.double_sided.get(i as usize) != Some(&true)
            && t.turned_normal()
                .try_normalize()
                .is_some_and(|n| n.dot(middle - t.a) < -GIVE)
    }

    /// Move the capsule around the segment `a..b` (with `radius`) by `delta` and find the first
    /// triangle it touches, among triangles on a layer of `mask`, as
    /// [`TriMesh::sweep_sphere`] does for a sphere ([`Triangle::sweep_capsule`];
    /// [`SweepHit::position`] is the middle of the segment).
    pub fn sweep_capsule(
        &self,
        a: Vec3,
        b: Vec3,
        radius: f32,
        delta: Vec3,
        mask: Layers,
    ) -> Option<(SweepHit, u32)> {
        self.sweep_capsule_of((None, false), a, b, radius, delta, mask)
    }

    /// [`TriMesh::sweep_capsule`] for a capsule that is part of a body with its middle at `middle` (T09-870): a
    /// one-sided triangle that body is behind does not touch it, as in [`TriMesh::sweep_sphere_front`]. One that
    /// `leaves` is not stopped by a triangle it overlaps at the start and moves out of (T09-876).
    pub fn sweep_capsule_of(
        &self,
        (middle, leaves): (Option<Vec3>, bool),
        a: Vec3,
        b: Vec3,
        radius: f32,
        delta: Vec3,
        mask: Layers,
    ) -> Option<(SweepHit, u32)> {
        if !a.is_finite()
            || !b.is_finite()
            || !delta.is_finite()
            || !radius.is_finite()
            || radius < 0.0
        {
            return None;
        }
        let reach = (b - a).abs() * 0.5 + Vec3::splat(radius);
        // The tree widens the path by the largest reach in every direction, far wider than an
        // upright capsule is; a box around the whole sweep (with a millimetre to spare against
        // rounding) skips the triangles it cannot reach before the exact test.
        let start = Aabb::new(a.min(b), a.max(b)).expanded(radius + 1e-3);
        let swept = start.union(&Aabb::new(start.min + delta, start.max + delta));
        self.first_touch((a + b) * 0.5, reach, delta, mask, |i, t, best| {
            if !t.aabb().overlaps(&swept) || middle.is_some_and(|m| self.is_behind(i, m)) {
                return None;
            }
            t.capsule_sweep_of(middle, a, b, radius, delta, best)
                .filter(|h| !(leaves && is_left(h.overlapping_at_start, h.normal, delta)))
        })
    }

    /// Move an axis-aligned box (its `center` and `half` size) by `delta` and find the first
    /// triangle it touches, among triangles on a layer of `mask`, as [`TriMesh::sweep_sphere`]
    /// does for a sphere ([`Triangle::sweep_aabb`]).
    pub fn sweep_aabb(
        &self,
        center: Vec3,
        half: Vec3,
        delta: Vec3,
        mask: Layers,
    ) -> Option<(SweepHit, u32)> {
        if !center.is_finite()
            || !delta.is_finite()
            || !half.is_finite()
            || !half.cmpge(Vec3::ZERO).all()
        {
            return None;
        }
        self.first_touch(center, half, delta, mask, |_, t, _| {
            t.sweep_aabb(center, half, delta)
        })
    }

    /// [`TriMesh::sweep_aabb`] for a turned box: the sweep is done in the box's own frame, where
    /// the box is axis aligned. [`SweepHit::position`] is the box's centre at the hit.
    pub fn sweep_obb(&self, probe: &Obb, delta: Vec3, mask: Layers) -> Option<(SweepHit, u32)> {
        let (center, half, turn) = (probe.center, probe.half_extents, probe.rotation);
        if !center.is_finite()
            || !delta.is_finite()
            || !half.is_finite()
            || !half.cmpge(Vec3::ZERO).all()
            || !turn.is_finite()
        {
            return None;
        }
        let back = turn.inverse();
        let local_delta = back * delta;
        let start = probe.bounding_aabb().expanded(1e-3);
        let swept = start.union(&Aabb::new(start.min + delta, start.max + delta));
        self.first_touch(
            center,
            probe.bounding_aabb().half_extents(),
            delta,
            mask,
            |_, t, _| {
                if !t.aabb().overlaps(&swept) {
                    return None;
                }
                let local = Triangle::new(
                    back * (t.a - center),
                    back * (t.b - center),
                    back * (t.c - center),
                );
                let hit = local.sweep_aabb(Vec3::ZERO, half, local_delta)?;
                Some(SweepHit {
                    position: center + turn * hit.position,
                    normal: turn * hit.normal,
                    ..hit
                })
            },
        )
    }

    /// [`TriMesh::query_box`] for a turned box.
    pub fn query_obb(&self, probe: &Obb, mask: Layers, visit: &mut impl FnMut(u32)) {
        let back = probe.rotation.inverse();
        let local_box = Aabb::from_center_half(Vec3::ZERO, probe.half_extents);
        self.bvh.query_aabb(&probe.bounding_aabb(), mask, &mut |i| {
            let t = &self.triangles[*i as usize];
            let local = Triangle::new(
                back * (t.a - probe.center),
                back * (t.b - probe.center),
                back * (t.c - probe.center),
            );
            if local.overlaps_aabb(&local_box) {
                visit(*i);
            }
        });
    }

    /// Call `visit` with every triangle (by index) the capsule around the segment `a..b` with
    /// `radius` touches, among triangles on a layer of `mask`, in tree order.
    pub fn query_capsule(
        &self,
        a: Vec3,
        b: Vec3,
        radius: f32,
        mask: Layers,
        visit: &mut impl FnMut(u32),
    ) {
        self.query_capsule_of(None, a, b, radius, mask, visit);
    }

    /// [`TriMesh::query_capsule`] for a part of the body with its middle at `middle`
    /// ([`TriMesh::sweep_capsule_of`]).
    pub fn query_capsule_of(
        &self,
        middle: Option<Vec3>,
        a: Vec3,
        b: Vec3,
        radius: f32,
        mask: Layers,
        visit: &mut impl FnMut(u32),
    ) {
        let region = Aabb::new(a.min(b), a.max(b)).expanded(radius);
        self.bvh.query_aabb(&region, mask, &mut |i| {
            if self.triangles[*i as usize].overlaps_capsule(a, b, radius)
                && !middle.is_some_and(|m| self.is_behind(*i, m))
            {
                visit(*i);
            }
        });
    }

    /// Call `visit` with every triangle (by index) that shares a point with the axis-aligned box
    /// `region`, among triangles on a layer of `mask`, in tree order.
    pub fn query_box(&self, region: &Aabb, mask: Layers, visit: &mut impl FnMut(u32)) {
        self.bvh.query_aabb(region, mask, &mut |i| {
            if self.triangles[*i as usize].overlaps_aabb(region) {
                visit(*i);
            }
        });
    }

    /// [`TriMesh::query_box`] without the exact test: every triangle whose own box touches `region`, for a caller that
    /// tests them itself.
    pub fn query_bounds(&self, region: &Aabb, mask: Layers, visit: &mut impl FnMut(u32)) {
        self.bvh.query_aabb(region, mask, &mut |i| visit(*i));
    }

    /// Call `visit` with every triangle (by index) within `radius` of `center`, among triangles on
    /// a layer of `mask`, in tree order.
    pub fn query_sphere(
        &self,
        center: Vec3,
        radius: f32,
        mask: Layers,
        visit: &mut impl FnMut(u32),
    ) {
        let region = Aabb::from_center_half(center, Vec3::splat(radius));
        self.bvh.query_aabb(&region, mask, &mut |i| {
            let nearest = self.triangles[*i as usize].closest_point(center);
            if (nearest - center).length_squared() <= radius * radius {
                visit(*i);
            }
        });
    }
}

#[cfg(test)]
#[path = "sweep_tests.rs"]
mod sweep_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{Aabb, Ray};
    use ss2_core::math::Vec3;

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 33) as f32) / (1_u64 << 31) as f32
        }
        fn range(&mut self, lo: f32, hi: f32) -> f32 {
            lo + (hi - lo) * self.next()
        }
        fn vec(&mut self, extent: f32) -> Vec3 {
            Vec3::new(
                self.range(-extent, extent),
                self.range(-extent, extent),
                self.range(-extent, extent),
            )
        }
        fn below(&mut self, n: u32) -> u32 {
            (self.next() * n as f32) as u32 % n.max(1)
        }
    }

    fn random_boxes(rng: &mut Lcg, count: usize) -> Vec<(Aabb, Layers, u32)> {
        (0..count)
            .map(|i| {
                let half = Vec3::new(
                    rng.range(0.1, 1.5),
                    rng.range(0.1, 1.5),
                    rng.range(0.1, 1.5),
                );
                let layers = Layers::bit(rng.below(4));
                (
                    Aabb::from_center_half(rng.vec(20.0), half),
                    layers,
                    i as u32,
                )
            })
            .collect()
    }

    #[test]
    fn layers_are_bit_masks() {
        assert!(Layers::ALL.intersects(Layers::bit(5)));
        assert!(!Layers::NONE.intersects(Layers::ALL));
        assert!(!Layers::bit(1).intersects(Layers::bit(2)));
        let both = Layers::bit(1).union(Layers::bit(2));
        assert!(
            both.intersects(Layers::bit(2))
                && both.contains(Layers::bit(1))
                && !both.contains(Layers::bit(3))
        );
        assert_eq!(
            Layers::bit(40),
            Layers::NONE,
            "a layer past 31 does not exist and is not a wrap-around"
        );
    }

    #[test]
    fn an_empty_tree_answers_nothing() {
        let tree: Bvh<u32> = Bvh::build(Vec::new());
        assert!(tree.is_empty() && tree.bounds().is_none() && tree.depth() == 0);
        let mut seen = 0;
        tree.query_aabb(
            &Aabb::new(Vec3::splat(-1e9), Vec3::splat(1e9)),
            Layers::ALL,
            &mut |_| seen += 1,
        );
        assert_eq!(seen, 0);
        let ray = Ray::new(Vec3::ZERO, Vec3::X).unwrap();
        assert!(
            tree.query_ray(&ray, 100.0, Layers::ALL, 0.0, &mut |_, _| Some(0.0))
                .is_none()
        );
    }

    #[test]
    fn the_tree_is_well_formed_for_any_size() {
        let mut rng = Lcg(1);
        for count in [1_usize, 2, 3, 4, 5, 17, 100, 1000] {
            let items = random_boxes(&mut rng, count);
            let tree = Bvh::build(items.clone());
            assert_eq!(tree.len(), count);
            tree.check()
                .unwrap_or_else(|e| panic!("{count} items: {e}"));
            let union = items.iter().fold(items[0].0, |u, i| u.union(&i.0));
            assert_eq!(tree.bounds(), Some(union));
            let log = (count as f32).log2().ceil() as usize + 2;
            assert!(
                tree.depth() <= log + 2,
                "{count} items: depth {} for log2 {}",
                tree.depth(),
                log
            );
        }
    }

    /// T07-102: small boxes in clusters among a few that go through all of them, as a level's triangles are.
    fn uneven_boxes(rng: &mut Lcg, count: usize) -> Vec<(Aabb, Layers, u32)> {
        let mut items = random_boxes(rng, count);
        for (i, (bounds, ..)) in items.iter_mut().enumerate() {
            let half = match i % 40 {
                0 => Vec3::new(30.0, 0.0, 30.0),
                1 => Vec3::new(0.1, 8.0, 25.0),
                _ => Vec3::splat(rng.range(0.01, 0.1)),
            };
            let near = if i % 40 < 2 { 1.0 } else { 0.1 };
            let corner = (bounds.center() / 10.0).round() * 10.0;
            let centre = corner + (bounds.center() - corner) * near;
            *bounds = Aabb::from_center_half(centre, half);
        }
        items
    }

    #[test]
    fn a_tree_split_by_surface_gives_the_answers_of_one_split_into_halves_for_less_work() {
        let mut rng = Lcg(21);
        let mut work = [0_usize; 2];
        for count in [0_usize, 1, 4, 5, 6, 33, 700, 4000] {
            let items = uneven_boxes(&mut rng, count);
            let trees = [
                Bvh::build(items.clone()),
                Bvh::build_for_many_queries(items.clone()),
            ];
            for tree in &trees {
                assert_eq!((tree.len(), tree.check()), (count, Ok(())));
                assert!(tree.depth() < STACK);
            }
            for _ in 0..400 {
                let (from, dir) = (rng.vec(30.0), rng.vec(1.0));
                let ray = Ray::new(from, dir).unwrap();
                let mask = Layers::bit(rng.below(4));
                let region = Aabb::from_center_half(from, Vec3::splat(rng.range(0.1, 6.0)));
                let mut answers = Vec::new();
                for (tree, work) in trees.iter().zip(&mut work) {
                    let hit = tree.query_ray(&ray, 60.0, mask, 0.0, &mut |i, best| {
                        *work += 1;
                        items[*i as usize].0.raycast(&ray, best).map(|h| h.t)
                    });
                    let mut within = Vec::new();
                    tree.query_aabb(&region, mask, &mut |i| within.push(*i));
                    within.sort_unstable();
                    answers.push((hit.map(|(t, _)| t), within));
                }
                assert_eq!(answers[0], answers[1], "{count} items");
            }
        }
        assert!(work[1] <= work[0], "{work:?}");
    }

    /// The parts of a large node are built side by side: the tree is the one that is built in one go.
    #[test]
    fn a_large_tree_is_the_same_every_time() {
        let items = uneven_boxes(&mut Lcg(5), 3 * SIDE_BY_SIDE);
        let order = |tree: &Bvh<u32>| {
            assert_eq!((tree.len(), tree.check()), (items.len(), Ok(())));
            let mut nodes = Vec::new();
            tree.visit_nodes(&mut |depth, bounds, leaf| nodes.push((depth, *bounds, leaf)));
            let values: Vec<_> = tree.items.iter().map(|i| i.value).collect();
            (nodes, values)
        };
        let first = order(&Bvh::build_for_many_queries(items.clone()));
        assert!(first == order(&Bvh::build_for_many_queries(items.clone())));
        let mut entries: Vec<_> = (items.iter().zip(0..))
            .map(|(&(bounds, layers, _), index)| Entry {
                bounds,
                layers,
                index,
            })
            .collect();
        let parts = entries.len() / SIDE_BY_SIDE;
        assert_eq!(parts, 3);
        assert!(first.0.len() > entries.len() / LEAF_SIZE);
        let mid = {
            let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
            for e in &entries {
                lo = lo.min(e.bounds.center());
                hi = hi.max(e.bounds.center());
            }
            surface_split(&mut entries, (lo, hi)).unwrap()
        };
        let mut left: Vec<_> = entries[..mid].iter().map(|e| e.index).collect();
        let mut kept: Vec<_> = first.1[..mid].to_vec();
        left.sort_unstable();
        kept.sort_unstable();
        assert!(left == kept, "the first part's items come first");
    }

    /// Centres that each lie at half the distance of the one before are parted one by one: the tree still has an end.
    #[test]
    fn a_tree_split_by_surface_is_never_deeper_than_a_walk_can_follow() {
        for count in [100_i32, 5000] {
            let items: Vec<_> = (0..count)
                .map(|i| {
                    let at = Vec3::splat(1.0e6 * 0.5_f32.powi(i % 120));
                    (Aabb::from_center_half(at, at * 0.01), Layers::ALL, i as u32)
                })
                .collect();
            let tree = Bvh::build_for_many_queries(items);
            assert_eq!(tree.check(), Ok(()));
            assert!(tree.depth() <= STACK, "{}", tree.depth());
            let mut met = 0;
            let ray = Ray::new(Vec3::ZERO, Vec3::ONE).unwrap();
            tree.query_ray(&ray, f32::MAX, Layers::ALL, 0.0, &mut |_, _| {
                met += 1;
                None
            });
            assert_eq!(met, count);
        }
    }

    /// T07-102: whichever of two triangles the tree offers first, a ray through their seam meets the lower one.
    #[test]
    fn a_ray_through_a_seam_meets_the_triangle_with_the_lower_index() {
        let corners = [Vec3::ZERO, Vec3::X, Vec3::ONE - Vec3::Y, Vec3::Z];
        let away = [Vec3::X * 90.0, Vec3::X * 91.0, Vec3::new(90.0, 0.0, 1.0)];
        let vertices: Vec<_> = corners.into_iter().chain(away).collect();
        let down = Ray::new(Vec3::new(0.5, 1.0, 0.5), Vec3::NEG_Y).unwrap();
        for (indices, first) in [
            ([0, 1, 2, 0, 2, 3, 4, 5, 6], 0),
            ([0, 2, 3, 0, 1, 2, 4, 5, 6], 0),
            ([4, 5, 6, 0, 2, 3, 0, 1, 2], 1),
        ] {
            let mesh = TriMesh::new(&vertices, &indices).unwrap();
            let hit = mesh.raycast(&down, 5.0, Layers::ALL).unwrap();
            assert_eq!((hit.t, hit.triangle), (1.0, first));
        }
    }

    #[test]
    fn visiting_the_nodes_gives_every_node_once_parents_first_with_their_depth() {
        let mut rng = Lcg(13);
        let tree = Bvh::build(random_boxes(&mut rng, 100));
        let (mut count, mut leaves, mut max_depth, mut first) = (0, 0, 0, None);
        tree.visit_nodes(&mut |depth, bounds, is_leaf| {
            first.get_or_insert((depth, *bounds));
            count += 1;
            max_depth = max_depth.max(depth);
            if is_leaf {
                leaves += 1;
            }
        });
        assert_eq!(
            first,
            Some((0, tree.bounds().unwrap())),
            "the root comes first, at depth 0"
        );
        assert_eq!(
            count,
            2 * leaves - 1,
            "a binary tree with {leaves} leaves has that many nodes"
        );
        assert_eq!(max_depth + 1, tree.depth());
        assert!(leaves >= 100 / 4, "leaves hold at most four items each");
        let empty: Bvh<u32> = Bvh::build(Vec::new());
        empty.visit_nodes(&mut |_, _, _| panic!("an empty tree has no nodes"));
    }

    #[test]
    fn overlap_queries_return_exactly_the_brute_force_set() {
        let mut rng = Lcg(2);
        let items = random_boxes(&mut rng, 600);
        let tree = Bvh::build(items.clone());
        for _ in 0..300 {
            let region = Aabb::from_center_half(
                rng.vec(22.0),
                Vec3::new(
                    rng.range(0.2, 6.0),
                    rng.range(0.2, 6.0),
                    rng.range(0.2, 6.0),
                ),
            );
            let mask = Layers(rng.below(16));
            let mut got: Vec<u32> = Vec::new();
            tree.query_aabb(&region, mask, &mut |v| got.push(*v));
            got.sort_unstable();
            let want: Vec<u32> = items
                .iter()
                .filter(|(b, l, _)| b.overlaps(&region) && l.intersects(mask))
                .map(|(_, _, v)| *v)
                .collect();
            assert_eq!(got, want);
        }
    }

    #[test]
    fn ray_queries_find_the_nearest_exact_hit_like_brute_force() {
        let mut rng = Lcg(3);
        let items = random_boxes(&mut rng, 500);
        let tree = Bvh::build(items.clone());
        let (mut hits, mut misses) = (0, 0);
        for _ in 0..600 {
            let origin = rng.vec(25.0);
            let Some(ray) = Ray::new(origin, rng.vec(20.0) - origin) else {
                continue;
            };
            let max_t = rng.range(5.0, 60.0);
            let mask = Layers(1 + rng.below(15));
            // The exact test of an item is the ray against its box.
            let exact = |idx: u32| items[idx as usize].0.raycast(&ray, max_t).map(|h| h.t);
            let got = tree.query_ray(&ray, max_t, mask, 0.0, &mut |v, best| {
                exact(*v).filter(|t| *t <= best)
            });
            let want = items
                .iter()
                .filter(|(_, l, _)| l.intersects(mask))
                .filter_map(|(_, _, v)| exact(*v).map(|t| (t, *v)))
                .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            match (got, want) {
                (Some((t, v)), Some((wt, wv))) => {
                    hits += 1;
                    assert!((t - wt).abs() < 1e-4, "t {t} vs {wt}");
                    if (t - wt).abs() < 1e-6 && v != &wv {
                        // Two boxes at the same distance: either is a correct answer.
                        assert!(exact(*v).is_some_and(|x| (x - wt).abs() < 1e-4));
                    }
                }
                (None, None) => misses += 1,
                other => panic!("tree and brute force disagree: {other:?}"),
            }
        }
        assert!(hits > 100 && misses > 50, "hits {hits}, misses {misses}");
    }

    /// T07-017b: the quick box test of the tree is the general one's distance, to the bit.
    #[test]
    fn the_quick_box_test_answers_as_the_general_one() {
        let mut rng = Lcg(31);
        let (mut hits, mut inside) = (0, 0);
        for k in 0..20_000 {
            let origin = rng.vec(12.0);
            let b = Aabb::from_center_half(rng.vec(8.0), rng.vec(3.0).abs());
            let mut dir = b.center() + rng.vec(2.0) - origin;
            // Every fourth ray runs along a plane of two axes, some along one axis.
            if k % 4 == 0 {
                dir[k / 4 % 3] = 0.0;
            }
            if k % 12 == 0 {
                dir[(k / 4 + 1) % 3] = 0.0;
            }
            let Some(ray) = Ray::new(origin, dir) else {
                continue;
            };
            let (pad, limit) = (rng.range(0.0, 0.5), rng.range(0.0, 30.0));
            let want = b.expanded(pad).raycast(&ray, limit).map(|h| h.t);
            assert_eq!(
                BoxRay::new(&ray, pad).entry(&b, limit),
                want,
                "{ray:?} {b:?}"
            );
            hits += usize::from(want.is_some());
            inside += usize::from(want == Some(0.0));
        }
        assert!(hits > 1000 && inside > 50, "hits {hits}, inside {inside}");
    }

    /// T07-017b: the selection makes the tree a full sort at every level would.
    #[test]
    fn the_build_keeps_the_order_of_a_sorted_one() {
        fn sorted(order: &mut [usize], centers: &[Vec3]) {
            if order.len() <= LEAF_SIZE {
                return;
            }
            let (lo, hi) = order
                .iter()
                .fold((centers[order[0]], centers[order[0]]), |(lo, hi), i| {
                    (lo.min(centers[*i]), hi.max(centers[*i]))
                });
            let e = hi - lo;
            let axis = if e.x >= e.y && e.x >= e.z {
                0
            } else if e.y >= e.z {
                1
            } else {
                2
            };
            order.sort_by(|a, b| {
                centers[*a][axis]
                    .total_cmp(&centers[*b][axis])
                    .then(a.cmp(b))
            });
            let (left, right) = order.split_at_mut(order.len() / 2);
            sorted(left, centers);
            sorted(right, centers);
        }
        let mut rng = Lcg(32);
        for count in [1, 4, 5, 9, 63, 700] {
            let mut items = random_boxes(&mut rng, count);
            // Several at one place, so the ties are met too.
            for k in (0..count).step_by(3) {
                items[k].0 = items[0].0;
            }
            let centers: Vec<Vec3> = items.iter().map(|i| i.0.center()).collect();
            let mut want: Vec<usize> = (0..count).collect();
            sorted(&mut want, &centers);
            let want: Vec<u32> = want.iter().map(|i| items[*i].2).collect();
            let tree = Bvh::build(items);
            let got: Vec<u32> = tree.items.iter().map(|i| i.value).collect();
            assert_eq!(got, want, "{count} items");
        }
    }

    #[test]
    fn a_ray_query_runs_the_exact_test_on_few_items_visiting_the_nearest_first() {
        let mut rng = Lcg(8);
        let items = random_boxes(&mut rng, 3000);
        let tree = Bvh::build(items.clone());
        let (mut calls, mut rays) = (0_usize, 0_usize);
        for _ in 0..200 {
            let origin = rng.vec(25.0);
            let Some(ray) = Ray::new(origin, rng.vec(20.0) - origin) else {
                continue;
            };
            rays += 1;
            tree.query_ray(&ray, 80.0, Layers::ALL, 0.0, &mut |v, best| {
                calls += 1;
                items[*v as usize].0.raycast(&ray, best).map(|h| h.t)
            });
        }
        let average = calls as f32 / rays as f32;
        assert!(
            average < 3.0, // measured: 1.2 nearest-first, 5.8 when the farther child is visited first
            "{average} exact tests per ray out of 3000 items"
        );
    }

    #[test]
    fn a_ray_through_the_seam_between_two_triangles_still_hits() {
        let b = Aabb::new(Vec3::new(-1.0, -2.0, -3.0), Vec3::new(2.0, 1.0, 1.5));
        let mesh = box_mesh(&b);
        // The bottom face is split along its diagonal from (-1, -2, -3) to (2, -2, 1.5): rays
        // from below through points on that diagonal pass exactly through the seam.
        let (from, to) = (Vec3::new(-1.0, -2.0, -3.0), Vec3::new(2.0, -2.0, 1.5));
        for k in 1..400 {
            let p = from + (to - from) * (k as f32 / 400.0);
            let ray = Ray::new(Vec3::new(p.x, -9.0, p.z), Vec3::Y).unwrap(); // the bottom face is met first
            let hit = mesh.raycast(&ray, 100.0, Layers::ALL);
            assert!(
                hit.is_some_and(|h| (h.t - 7.0).abs() < 1e-3),
                "a seam is not a hole (point {k} of 400: {p:?})"
            );
        }
    }

    #[test]
    fn inflating_the_ray_finds_what_a_sphere_sweep_could_touch() {
        // A single box far to one side: a ray misses it, a swept sphere of radius 2 does not.
        let tree = Bvh::build(vec![(
            Aabb::new(Vec3::new(5.0, 1.5, -1.0), Vec3::new(7.0, 3.0, 1.0)),
            Layers::ALL,
            7_u32,
        )]);
        let ray = Ray::new(Vec3::ZERO, Vec3::X).unwrap();
        let mut candidates = 0;
        tree.query_ray(&ray, 20.0, Layers::ALL, 0.0, &mut |_, _| {
            candidates += 1;
            None
        });
        assert_eq!(candidates, 0, "a plain ray passes below the box");
        tree.query_ray(&ray, 20.0, Layers::ALL, 2.0, &mut |_, _| {
            candidates += 1;
            None
        });
        assert_eq!(
            candidates, 1,
            "a ray fattened by the sphere's radius reaches it"
        );
    }

    #[test]
    fn the_same_input_gives_the_same_order_of_visits_every_time() {
        let mut rng = Lcg(4);
        let items = random_boxes(&mut rng, 300);
        let order = |items: &[(Aabb, Layers, u32)]| {
            let tree = Bvh::build(items.to_vec());
            let mut visited = Vec::new();
            tree.query_aabb(
                &Aabb::new(Vec3::splat(-30.0), Vec3::splat(30.0)),
                Layers::ALL,
                &mut |v| visited.push(*v),
            );
            visited
        };
        assert_eq!(order(&items), order(&items));
        let mut shuffled = items.clone();
        shuffled.reverse();
        let (mut a, mut b) = (order(&items), order(&shuffled));
        a.sort_unstable();
        b.sort_unstable();
        assert_eq!(
            a, b,
            "a different input order changes the visiting order but never the set"
        );
    }

    #[test]
    fn boxes_with_identical_bounds_do_not_break_the_build() {
        let same = Aabb::new(Vec3::ZERO, Vec3::ONE);
        let items: Vec<_> = (0..200_u32).map(|i| (same, Layers::ALL, i)).collect();
        let tree = Bvh::build(items);
        tree.check().unwrap();
        assert!(tree.depth() < 20, "{}", tree.depth());
        let mut seen = 0;
        tree.query_aabb(&same, Layers::ALL, &mut |_| seen += 1);
        assert_eq!(seen, 200);
    }

    // ---- triangles and meshes ---------------------------------------------------------------

    #[test]
    fn a_triangle_is_hit_inside_and_missed_outside_from_both_sides() {
        let t = Triangle::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(4.0, 0.0, 0.0),
            Vec3::new(0.0, 4.0, 0.0),
        );
        let down = Ray::new(Vec3::new(1.0, 1.0, 5.0), Vec3::NEG_Z).unwrap();
        let h = t.raycast(&down, 100.0).unwrap();
        assert!((h.t - 5.0).abs() < 1e-5 && h.normal == Vec3::Z, "{h:?}");
        let up = Ray::new(Vec3::new(1.0, 1.0, -5.0), Vec3::Z).unwrap();
        let h = t.raycast(&up, 100.0).unwrap();
        assert!(
            (h.t - 5.0).abs() < 1e-5 && h.normal == Vec3::NEG_Z,
            "the normal faces the ray: {h:?}"
        );
        assert!(
            t.raycast(
                &Ray::new(Vec3::new(3.0, 3.0, 5.0), Vec3::NEG_Z).unwrap(),
                100.0
            )
            .is_none(),
            "outside the hypotenuse"
        );
        assert!(
            t.raycast(&Ray::new(Vec3::new(1.0, 1.0, 5.0), Vec3::X).unwrap(), 100.0)
                .is_none(),
            "parallel to it"
        );
        assert!(t.raycast(&down, 4.9).is_none(), "too short");
        assert!(
            t.raycast(
                &Ray::new(Vec3::new(1.0, 1.0, -5.0), Vec3::NEG_Z).unwrap(),
                100.0
            )
            .is_none(),
            "pointing away"
        );
        assert!(
            Triangle::new(Vec3::ZERO, Vec3::X, Vec3::X * 2.0).is_degenerate(),
            "three points on a line"
        );
    }

    #[test]
    fn the_closest_point_of_a_triangle_is_on_it_and_nearest() {
        let t = Triangle::new(
            Vec3::ZERO,
            Vec3::new(4.0, 0.0, 0.0),
            Vec3::new(0.0, 4.0, 0.0),
        );
        assert!(
            (t.closest_point(Vec3::new(1.0, 1.0, 3.0)) - Vec3::new(1.0, 1.0, 0.0)).length() < 1e-5,
            "above the face"
        );
        assert!(
            (t.closest_point(Vec3::new(-2.0, -2.0, 1.0)) - Vec3::ZERO).length() < 1e-5,
            "beyond a vertex"
        );
        assert!(
            (t.closest_point(Vec3::new(3.0, 3.0, 0.0)) - Vec3::new(2.0, 2.0, 0.0)).length() < 1e-5,
            "beyond the hypotenuse"
        );
        let mut rng = Lcg(9);
        for _ in 0..500 {
            let (a, b, c) = (rng.vec(3.0), rng.vec(3.0), rng.vec(3.0));
            let tri = Triangle::new(a, b, c);
            if tri.is_degenerate() {
                continue;
            }
            let p = rng.vec(6.0);
            let q = tri.closest_point(p);
            // Nothing sampled on the triangle is closer.
            for i in 0..=10 {
                for j in 0..=(10 - i) {
                    let (u, v) = (i as f32 / 10.0, j as f32 / 10.0);
                    let s = a + (b - a) * u + (c - a) * v;
                    assert!((p - q).length() <= (p - s).length() + 1e-3);
                }
            }
        }
    }

    fn box_mesh(b: &Aabb) -> TriMesh {
        let c = b.corners();
        // Corner index bits: x = 1, y = 2, z = 4.
        let quads = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        let mut indices = Vec::new();
        for q in quads {
            indices.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
        }
        TriMesh::new(&c, &indices).unwrap()
    }

    #[test]
    fn a_box_made_of_triangles_agrees_with_the_box_for_every_ray() {
        let b = Aabb::new(Vec3::new(-1.0, -2.0, -3.0), Vec3::new(2.0, 1.0, 1.5));
        let mesh = box_mesh(&b);
        assert_eq!(mesh.triangle_count(), 12);
        let mut rng = Lcg(5);
        let mut compared = 0;
        for _ in 0..3000 {
            let origin = rng.vec(8.0);
            let Some(ray) = Ray::new(origin, rng.vec(1.5) - origin) else {
                continue;
            };
            if b.contains_point(origin) {
                continue;
            }
            let want = b.raycast(&ray, 40.0);
            let got = mesh.raycast(&ray, 40.0, Layers::ALL);
            match (want, got) {
                (Some(w), Some(g)) => {
                    compared += 1;
                    assert!((w.t - g.t).abs() < 1e-3, "{} vs {}", w.t, g.t);
                    assert!(g.normal.dot(ray.dir) <= 1e-4, "faces the ray");
                    assert!((g.point - ray.point_at(g.t)).length() < 1e-3);
                }
                (None, None) => {}
                (Some(w), None) if w.t < 1e-3 => {} // grazing an edge exactly
                (None, Some(g)) if g.t > 39.99 => {}
                other => panic!("box and mesh disagree on {ray:?}: {other:?}"),
            }
        }
        assert!(compared > 300, "{compared}");
    }

    #[test]
    fn a_random_mesh_ray_query_matches_brute_force_over_the_triangles() {
        let mut rng = Lcg(6);
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for _ in 0..400 {
            let centre = rng.vec(15.0);
            let base = vertices.len() as u32;
            for _ in 0..3 {
                vertices.push(centre + rng.vec(2.0));
            }
            indices.extend([base, base + 1, base + 2]);
        }
        let mesh = TriMesh::new(&vertices, &indices).unwrap();
        let (mut hits, mut misses) = (0, 0);
        for _ in 0..800 {
            let origin = rng.vec(20.0);
            let Some(ray) = Ray::new(origin, rng.vec(10.0) - origin) else {
                continue;
            };
            let want = (0..mesh.triangle_count() as u32)
                .filter_map(|i| mesh.triangle(i).raycast(&ray, 50.0).map(|h| (h.t, i)))
                .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            let got = mesh.raycast(&ray, 50.0, Layers::ALL);
            match (want, got) {
                (Some((t, _)), Some(g)) => {
                    hits += 1;
                    assert!((g.t - t).abs() < 1e-4);
                }
                (None, None) => misses += 1,
                other => panic!("{other:?}"),
            }
        }
        assert!(hits > 80 && misses > 80, "hits {hits}, misses {misses}");
    }

    #[test]
    fn sphere_overlap_with_a_mesh_matches_brute_force() {
        let mut rng = Lcg(7);
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for _ in 0..300 {
            let centre = rng.vec(12.0);
            let base = vertices.len() as u32;
            for _ in 0..3 {
                vertices.push(centre + rng.vec(1.5));
            }
            indices.extend([base, base + 1, base + 2]);
        }
        let mesh = TriMesh::new(&vertices, &indices).unwrap();
        for _ in 0..300 {
            let (centre, radius) = (rng.vec(14.0), rng.range(0.3, 3.0));
            let mut got = Vec::new();
            mesh.query_sphere(centre, radius, Layers::ALL, &mut |i| got.push(i));
            got.sort_unstable();
            let want: Vec<u32> = (0..mesh.triangle_count() as u32)
                .filter(|i| (mesh.triangle(*i).closest_point(centre) - centre).length() <= radius)
                .collect();
            assert_eq!(got, want);
        }
    }

    /// A sphere swept along `delta` against one triangle, checked against sampling: at the hit the
    /// sphere touches the triangle, and earlier it did not overlap it.
    #[test]
    fn a_sphere_sweep_against_a_triangle_matches_sampled_distance() {
        let mut rng = Lcg(12);
        let (mut hits, mut misses) = (0, 0);
        for _ in 0..3000 {
            let tri = Triangle::new(rng.vec(3.0), rng.vec(3.0), rng.vec(3.0));
            if tri.is_degenerate() {
                continue;
            }
            let radius = rng.range(0.1, 1.0);
            let center = rng.vec(6.0);
            // Aimed near the triangle, so that hits and misses are both common.
            let aim = (tri.a + tri.b + tri.c) / 3.0 + rng.vec(1.5);
            let delta = (aim - center) * rng.range(0.6, 1.6);
            let distance = |p: Vec3| (tri.closest_point(p) - p).length();
            match tri.sweep_sphere(center, radius, delta) {
                Some(h) if !h.overlapping_at_start => {
                    hits += 1;
                    assert!((0.0..=1.0).contains(&h.t));
                    let at = center + delta * h.t;
                    assert!(
                        (distance(at) - radius).abs() < 3e-3,
                        "touching at the hit: {}",
                        distance(at) - radius
                    );
                    assert!((h.normal.length() - 1.0).abs() < 1e-3);
                    assert!(h.normal.dot(delta) <= 1e-3, "the normal opposes the motion");
                    for i in 0..64 {
                        assert!(
                            distance(center + delta * (h.t * i as f32 / 64.0)) > radius - 3e-3,
                            "overlapping before the hit"
                        );
                    }
                }
                Some(h) => {
                    hits += 1;
                    assert!(h.t == 0.0 && distance(center) < radius + 1e-3);
                }
                None => {
                    misses += 1;
                    for i in 0..=300 {
                        assert!(
                            distance(center + delta * (i as f32 / 300.0)) > radius - 3e-3,
                            "a miss, yet overlapping"
                        );
                    }
                }
            }
        }
        assert!(hits > 150 && misses > 150, "hits {hits}, misses {misses}");
    }

    #[test]
    fn a_sphere_swept_at_a_mesh_stops_on_the_floor_and_slides_past_an_edge() {
        let floor = [
            Vec3::new(-5.0, 0.0, -5.0),
            Vec3::new(5.0, 0.0, -5.0),
            Vec3::new(5.0, 0.0, 5.0),
            Vec3::new(-5.0, 0.0, 5.0),
        ];
        let mesh = TriMesh::new(&floor, &[0, 2, 1, 0, 3, 2]).unwrap();
        let hit = mesh
            .sweep_sphere(
                Vec3::new(1.0, 4.0, 1.0),
                0.5,
                Vec3::new(0.0, -10.0, 0.0),
                Layers::ALL,
            )
            .unwrap();
        assert!(
            (hit.0.t - 0.35).abs() < 1e-4 && hit.0.normal == Vec3::Y,
            "{hit:?}"
        );
        assert!(
            (hit.0.position.y - 0.5).abs() < 1e-4,
            "the centre stops one radius above the floor"
        );
        // Falling just past the floor's edge (more than a radius outside) misses it.
        assert!(
            mesh.sweep_sphere(
                Vec3::new(6.0, 4.0, 0.0),
                0.5,
                Vec3::new(0.0, -10.0, 0.0),
                Layers::ALL
            )
            .is_none()
        );
        // Just inside the radius of the edge it touches the rounded edge, and the normal leans outward.
        let edge = mesh
            .sweep_sphere(
                Vec3::new(5.3, 4.0, 0.0),
                0.5,
                Vec3::new(0.0, -10.0, 0.0),
                Layers::ALL,
            )
            .unwrap();
        assert!(edge.0.normal.x > 0.3 && edge.0.normal.y > 0.3, "{edge:?}");
        let mut mesh = mesh;
        mesh.set_all_layers(Layers::bit(3));
        let down = Vec3::new(0.0, -10.0, 0.0);
        assert!(
            mesh.sweep_sphere(Vec3::new(1.0, 4.0, 1.0), 0.5, down, Layers::bit(2))
                .is_none(),
            "another layer is not seen"
        );
        assert!(
            mesh.sweep_sphere(Vec3::new(1.0, 4.0, 1.0), 0.5, down, Layers::bit(3))
                .is_some()
        );
    }

    #[test]
    fn meshes_refuse_bad_data_and_drop_degenerate_triangles() {
        let v = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(2.0, 0.0, 0.0)];
        assert!(matches!(
            TriMesh::new(&v, &[0, 1]),
            Err(MeshError::IndexCountNotMultipleOfThree(2))
        ));
        assert!(matches!(
            TriMesh::new(&v, &[0, 1, 9]),
            Err(MeshError::IndexOutOfRange {
                index: 9,
                vertices: 4
            })
        ));
        let bad = [Vec3::ZERO, Vec3::X, Vec3::new(f32::NAN, 0.0, 0.0)];
        assert!(matches!(
            TriMesh::new(&bad, &[0, 1, 2]),
            Err(MeshError::NonFiniteVertex(2))
        ));
        // 0, 1, 3 lie on a line: dropped and counted; the good triangle stays.
        let mesh = TriMesh::new(&v, &[0, 1, 2, 0, 1, 3]).unwrap();
        assert_eq!((mesh.triangle_count(), mesh.dropped_degenerate()), (1, 1));
        let empty = TriMesh::new(&[], &[]).unwrap();
        assert_eq!(empty.triangle_count(), 0);
        assert!(
            empty
                .raycast(&Ray::new(Vec3::ZERO, Vec3::X).unwrap(), 10.0, Layers::ALL)
                .is_none()
        );
    }

    #[test]
    fn triangles_carry_layers_and_the_mask_filters_them() {
        let v = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(4.0, 0.0, 0.0),
            Vec3::new(0.0, 4.0, 0.0),
        ];
        let mut mesh = TriMesh::new(&v, &[0, 1, 2]).unwrap();
        mesh.set_all_layers(Layers::bit(3));
        let ray = Ray::new(Vec3::new(1.0, 1.0, 5.0), Vec3::NEG_Z).unwrap();
        assert!(mesh.raycast(&ray, 100.0, Layers::bit(3)).is_some());
        assert!(
            mesh.raycast(&ray, 100.0, Layers::bit(2)).is_none(),
            "another layer is not seen"
        );
        assert!(mesh.raycast(&ray, 100.0, Layers::ALL).is_some());
    }

    /// Of the changes that name a triangle the last one counts, whatever they overlap and however far they reach; one
    /// that no change names stays as it was.
    #[test]
    fn the_last_change_of_a_triangle_counts() {
        const COUNT: u32 = 60;
        let corners: Vec<Vec3> = (0..COUNT)
            .flat_map(|i| {
                let x = i as f32 * 2.0;
                [
                    Vec3::new(x, 0.0, 0.0),
                    Vec3::new(x + 1.0, 0.0, 0.0),
                    Vec3::new(x, 1.0, 0.0),
                ]
            })
            .collect();
        let mut mesh = TriMesh::new(&corners, &(0..COUNT * 3).collect::<Vec<_>>()).unwrap();
        mesh.set_all_layers(Layers::bit(3));
        let there = |mesh: &TriMesh, i: u32| {
            let from = Vec3::new(i as f32 * 2.0 + 0.25, 0.25, 5.0);
            let ray = Ray::new(from, Vec3::NEG_Z).unwrap();
            mesh.raycast(&ray, 100.0, Layers::bit(3)).is_some()
        };
        let mut rng = Lcg(49);
        let mut solid = vec![true; COUNT as usize];
        for _ in 0..40 {
            let changes: Vec<(Range<u32>, bool)> = (0..rng.below(12))
                .map(|_| {
                    let start = rng.below(COUNT + 10);
                    let end = match rng.below(8) {
                        0 => u32::MAX,
                        _ => start + rng.below(9),
                    };
                    (start..end, rng.below(2) == 0)
                })
                .collect();
            mesh.set_solid(&changes);
            for (i, was) in (0..COUNT).zip(&mut solid) {
                if let Some((_, now)) = changes.iter().rev().find(|(r, _)| r.contains(&i)) {
                    *was = *now;
                }
                assert_eq!(there(&mesh, i), *was, "triangle {i} after {changes:?}");
            }
        }
    }
}

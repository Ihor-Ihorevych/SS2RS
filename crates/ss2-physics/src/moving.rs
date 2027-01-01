//! The moving colliders of a [`QueryWorld`](crate::query::QueryWorld) and the trees over them.
//!
//! There are two kinds (T07-101):
//!
//! - **Loose ones**: characters, props, doors. They are given anew every tick ([`Moving::set_loose`]), and one tree is
//!   over all of them.
//! - **Assemblies**: things of many colliders that keep their places to each other, as a lift with all that is on it or a
//!   piece of scenery that can break. A level has a few of them with hundreds of boxes each, and nearly all stand
//!   still nearly all the time. Every one has a tree of its own, and one more tree is over the assemblies; as long as the
//!   [`AssemblyKey`] of one is what it was, none of its colliders is looked at ([`Moving::set_assemblies`]).
//!
//! No answer depends on which kind a collider is given as.

use std::fmt;
use std::sync::Arc;

use ss2_core::math::{Mat4, Vec3};

use crate::geometry::{Aabb, Ray};
use crate::query::{ColliderId, DynamicCollider};
use crate::spatial::{Bvh, Layers};

/// Whose assemblies they are: a new one is unlike every other, a clone is the same as what it was cloned from. The
/// colliders of an assembly are kept only while it is given under the same roster, so whoever changes what the
/// assemblies are made of takes a new one.
#[derive(Clone, Debug, Default)]
pub struct Roster(Arc<()>);

impl PartialEq for Roster {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Roster {}

/// What the colliders of an assembly follow from: while it stays the same, so do they.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssemblyKey {
    /// Which one of its roster it is.
    pub index: u32,
    /// The id all of its colliders have, if they share one.
    pub id: Option<ColliderId>,
    /// Where it is (model to world).
    pub at: Mat4,
}

/// Which collider of a [`Moving`]: the assembly ([`LOOSE`]: none) and its place in it. Of those with one id, the one
/// given first is the least.
pub(crate) type Place = (u32, u32);

/// The first half of the [`Place`] of a loose collider.
const LOOSE: u32 = u32::MAX;

/// Colliders, sorted by id, and the tree over them.
#[derive(Clone)]
struct Group {
    colliders: Vec<DynamicCollider>,
    tree: Bvh<u32>,
}

impl Default for Group {
    fn default() -> Self {
        Self {
            colliders: Vec::new(),
            tree: Bvh::build(Vec::new()),
        }
    }
}

impl Group {
    /// Hold `colliders` from now on; those held so far are given back. While the same ones are given again, moved or
    /// not, the tree over them is kept and only fitted to where they are now (T07-093).
    fn hold(&mut self, mut colliders: Vec<DynamicCollider>) -> Vec<DynamicCollider> {
        colliders.sort_by_key(|c| c.id);
        let same = self.tree.len() == colliders.len()
            && self.colliders.len() == colliders.len()
            && self
                .colliders
                .iter()
                .zip(&colliders)
                .all(|(a, b)| a.id == b.id);
        let around = |c: &DynamicCollider| (c.shape.bounds_at(c.position), c.layers);
        if !(same && self.tree.refit(|&i| around(&colliders[i as usize]))) {
            let items = (0u32..).zip(&colliders).map(|(i, c)| {
                let (bounds, layers) = around(c);
                (bounds, layers, i)
            });
            self.tree = Bvh::build(items.collect());
        }
        std::mem::replace(&mut self.colliders, colliders)
    }

    /// The first collider with `id`.
    fn first(&self, id: ColliderId) -> Option<&DynamicCollider> {
        let at = self.colliders.partition_point(|c| c.id < id);
        self.colliders.get(at).filter(|c| c.id == id)
    }
}

#[derive(Clone)]
struct Assembly {
    key: AssemblyKey,
    group: Group,
}

/// See the module documentation.
pub struct Moving {
    loose: Group,
    roster: Roster,
    /// In the order of [`AssemblyKey::index`]. Several worlds may hold the same one.
    assemblies: Vec<Arc<Assembly>>,
    /// Over the assemblies that have a collider.
    over: Arc<Bvh<u32>>,
}

impl fmt::Debug for Moving {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Moving")
            .field("loose", &self.loose.colliders.len())
            .field("assemblies", &self.assemblies.len())
            .finish()
    }
}

impl Default for Moving {
    fn default() -> Self {
        Self {
            loose: Group::default(),
            roster: Roster::default(),
            assemblies: Vec::new(),
            over: Arc::new(Bvh::build(Vec::new())),
        }
    }
}

impl Moving {
    /// Replace all of them by loose `colliders`. The order they are given in never changes an answer, unless two have
    /// the same id.
    pub fn set_all(&mut self, colliders: Vec<DynamicCollider>) {
        if !self.assemblies.is_empty() {
            self.assemblies.clear();
            self.over = Arc::new(Bvh::build(Vec::new()));
        }
        self.set_loose(colliders);
    }

    /// The assemblies of `self` and nothing else, for another world, or to know later where they were. They are shared
    /// until one of the two is given them somewhere else; a [`Moving::set_assemblies`] that follows places no collider
    /// that is placed here.
    #[must_use]
    pub fn assemblies(&self) -> Self {
        Self {
            loose: Group::default(),
            roster: self.roster.clone(),
            assemblies: self.assemblies.clone(),
            over: Arc::clone(&self.over),
        }
    }

    /// Leave out the assemblies `keep` does not pick.
    pub fn retain_assemblies(&mut self, keep: impl Fn(&AssemblyKey) -> bool) {
        let before = self.assemblies.len();
        self.assemblies.retain(|a| keep(&a.key));
        if self.assemblies.len() < before {
            self.fit_over(true);
        }
    }

    /// The loose ones.
    #[must_use]
    pub fn loose(&self) -> &[DynamicCollider] {
        &self.loose.colliders
    }

    /// Replace the loose ones by `colliders` and leave the assemblies.
    pub fn set_loose(&mut self, colliders: Vec<DynamicCollider>) {
        self.loose.hold(colliders);
    }

    /// Replace the assemblies by those of `keys`, whose [`AssemblyKey::index`] must rise from one to the next. `place`
    /// appends the colliders of one to a list; it is only asked for one that was not held under the same `roster` and
    /// key.
    pub fn set_assemblies(
        &mut self,
        roster: &Roster,
        keys: impl Iterator<Item = AssemblyKey>,
        mut place: impl FnMut(&AssemblyKey, &mut Vec<DynamicCollider>),
    ) {
        // Whether one is somewhere else, and whether they are not those they were.
        let (mut moved, mut others) = (false, false);
        if self.roster != *roster {
            self.roster = roster.clone();
            others = !self.assemblies.is_empty();
            self.assemblies.clear();
        }
        let (mut at, mut spare) = (0, Vec::new());
        for key in keys {
            debug_assert!(at == 0 || self.assemblies[at - 1].key.index < key.index);
            let gone = self.assemblies[at..].partition_point(|a| a.key.index < key.index);
            others |= gone > 0;
            self.assemblies.drain(at..at + gone);
            let held = self.assemblies.get(at).map(|a| a.key);
            if held.is_none_or(|held| held.index != key.index) {
                let group = Group::default();
                (self.assemblies).insert(at, Arc::new(Assembly { key, group }));
                others = true;
            } else if held == Some(key) {
                at += 1;
                continue;
            }
            place(&key, &mut spare);
            let assembly = Arc::make_mut(&mut self.assemblies[at]);
            assembly.key = key;
            spare = assembly.group.hold(spare);
            spare.clear();
            moved = true;
            at += 1;
        }
        others |= at < self.assemblies.len();
        self.assemblies.truncate(at);
        if moved || others {
            self.fit_over(others);
        }
    }

    /// Put the tree over the assemblies round them again; `others`: they are not those it was made for.
    fn fit_over(&mut self, others: bool) {
        let assemblies = &self.assemblies;
        let around = |i: u32| assemblies[i as usize].group.tree.root();
        // One without a collider is not in the tree: no box is around it.
        let nowhere = (Aabb::new(Vec3::NAN, Vec3::NAN), Layers::NONE);
        let there = |a: &&Arc<Assembly>| a.group.tree.root().is_some();
        let same = !others && self.over.len() == assemblies.iter().filter(there).count();
        if !(same && Arc::make_mut(&mut self.over).refit(|&i| around(i).unwrap_or(nowhere))) {
            let items = (0..assemblies.len() as u32).filter_map(|i| {
                let (bounds, layers) = around(i)?;
                Some((bounds, layers, i))
            });
            self.over = Arc::new(Bvh::build(items.collect()));
        }
    }

    /// The collider at `place`.
    pub(crate) fn at(&self, (assembly, index): Place) -> &DynamicCollider {
        let group = match assembly {
            LOOSE => &self.loose,
            i => &self.assemblies[i as usize].group,
        };
        &group.colliders[index as usize]
    }

    /// All of them.
    pub fn iter(&self) -> impl Iterator<Item = &DynamicCollider> {
        let assemblies = self.assemblies.iter().flat_map(|a| &a.group.colliders);
        self.loose.colliders.iter().chain(assemblies)
    }

    /// The first collider with `id`.
    pub(crate) fn first(&self, id: ColliderId) -> Option<&DynamicCollider> {
        self.loose
            .first(id)
            .or_else(|| self.assemblies.iter().find_map(|a| a.group.first(id)))
    }

    /// [`Bvh::query_ray`] over all of them, for `hit` to keep the best it is offered.
    pub(crate) fn query_ray(
        &self,
        ray: &Ray,
        max_t: f32,
        mask: Layers,
        hit: &mut impl FnMut(Place, f32) -> Option<f32>,
    ) {
        let near = (self.loose.tree)
            .query_ray(ray, max_t, mask, 0.0, &mut |i, best| hit((LOOSE, *i), best));
        let max_t = near.map_or(max_t, |(t, _)| t);
        self.over.query_ray(ray, max_t, mask, 0.0, &mut |a, best| {
            let tree = &self.assemblies[*a as usize].group.tree;
            let near = tree.query_ray(ray, best, mask, 0.0, &mut |i, best| hit((*a, *i), best));
            near.map(|(t, _)| t)
        });
    }

    /// [`Bvh::query_aabb`] over all of them.
    pub(crate) fn query_aabb(&self, region: &Aabb, mask: Layers, visit: &mut impl FnMut(Place)) {
        (self.loose.tree).query_aabb(region, mask, &mut |i| visit((LOOSE, *i)));
        self.over.query_aabb(region, mask, &mut |a| {
            let tree = &self.assemblies[*a as usize].group.tree;
            tree.query_aabb(region, mask, &mut |i| visit((*a, *i)));
        });
    }

    /// Whether every tree is whole.
    #[cfg(test)]
    pub(crate) fn check(&self) -> Result<(), String> {
        self.loose.tree.check()?;
        self.over.check()?;
        (self.assemblies.iter()).try_for_each(|a| a.group.tree.check())
    }
}

#[cfg(test)]
#[path = "moving_tests.rs"]
mod tests;

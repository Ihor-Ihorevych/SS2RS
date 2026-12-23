//! The items' pickup hulls (`crate::items` module docs) and their bodies (`crate::free_body`): a
//! child of `entities`.

use ss2_core::math::{Mat4, Vec3};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{ColliderId, QueryFilter, SpatialQuery};
use ss2_physics::spatial::Layers;
use ss2_sim::{EntityId, MemberKey, Record, RecordValue};
use ss2_vfs::{Vfs, VfsPath};

use super::{GameplayWorld, Riding};
use crate::free_body::Motion;
use crate::hull::Hull;
use crate::projectile::DamageTarget;
use crate::prop_hulls::HullMaterial;

/// The model path a spawner's item template names.
fn template_model(record: &Record) -> Option<String> {
    ["en_strBodyPath"].iter().find_map(|name| {
        match record.find(&MemberKey::named("SBaseItemEntity", name)) {
            Some(RecordValue::File(p) | RecordValue::Text(p)) if !p.is_empty() => Some(p.clone()),
            _ => None,
        }
    })
}

/// The ball a thrown item flies as until it comes to rest ([`crate::items::THROWN_FLIGHT_RADIUS`]):
/// no larger than its pickup hull, its bottom where the pickup hull's is.
fn flight_hull(hull: &Hull) -> Hull {
    let radius = crate::items::THROWN_FLIGHT_RADIUS.min(hull.radius);
    Hull {
        radius,
        bottom: hull.bottom,
        top: hull.bottom + 2.0 * radius,
        reach: radius,
    }
}

/// An item moved by less than this has not moved, metres.
const MOVED: f32 = 1e-4;
/// How far above the bottom of an item's pickup hull the look for the mover's part
/// under it starts, and half how far it goes, metres (T07-061).
const RIDE_PROBE_LIFT: f32 = 0.1;

impl GameplayWorld {
    /// Move every item whose body has something to do by `dt` seconds under the level's gravity
    /// against `physics` ([`crate::free_body`]): the placed items fall from where the level put
    /// them, a spawner's fall or fly from where they were made. The item's place, the matrix
    /// its model and pickup hull follow and its entity's placement move together. Part of
    /// [`crate::play::PlaySession::update`], after the tick's moving colliders are in place.
    pub fn step_items<S: SpatialQuery + ?Sized>(&mut self, physics: &S, dt: f32) {
        let gravity = self.gravity;
        // T09-252: the props and doors made since the last tick.
        self.note_moving_surfaces();
        // T09-175: what characters hold moves with them, not by its own body.
        self.step_picks();
        // T09-395: a force field pushes the items in it, the lying ones too.
        self.apply_force_fields_to_items(dt);
        let mut moved = self.carry_item_riders(dt);
        for (&id, item) in &mut self.items {
            if !item.body.is_awake() || self.picks.is_held(id) {
                continue;
            }
            // T09-234: a thrown item flies as the small ball until it has come to rest, not
            // only until its first touch of a floor: one made on a guard tower's platform
            // touches the platform as it leaves the hand, and its whole pickup ball then
            // lodged under the tower's eaves.
            let hull = if item.thrown {
                flight_hull(&item.hull)
            } else {
                item.hull
            };
            let middle = item
                .model_transform
                .transform_vector3(Vec3::Y * ((hull.bottom + hull.top) * 0.5));
            let own = item
                .model_path
                .as_ref()
                .and_then(|p| self.model_surfaces.get(p))
                .copied()
                .unwrap_or_default();
            let to = item.body.step(
                physics,
                &hull,
                middle,
                item.position,
                gravity,
                item.no_gravity,
                dt,
                self.surfaces.for_body(own),
            );
            if matches!(item.body.motion(), Motion::Resting { .. } | Motion::Still) {
                item.thrown = false;
            }
            let shift = to - item.position;
            if shift.length() > MOVED {
                item.position = to;
                item.model_transform = Mat4::from_translation(shift) * item.model_transform;
                moved.push((id, to));
            }
        }
        self.note_item_riders(physics);
        if moved.is_empty() {
            return;
        }
        self.items_revision += 1;
        for (id, to) in moved {
            if let Ok(mut transform) = self.model.world_transform(id) {
                transform.translation = to.to_array();
                let _ = self.model.set_world_transform(id, transform);
            }
        }
    }

    /// T07-061: a mover's part carries the items resting on it, as far as the contact's friction
    /// takes them along ([`crate::free_body::FreeBody::carry`]). Returns the items it moved and
    /// where to.
    fn carry_item_riders(&mut self, dt: f32) -> Vec<(EntityId, Vec3)> {
        if !self.has_mover_parts() {
            return Vec::new();
        }
        let riders: Vec<(EntityId, Option<(Vec3, Riding)>)> = self
            .items
            .iter()
            .filter_map(|(&id, item)| {
                let riding = item.riding?;
                Some((id, self.carry_rider(riding, item.position)))
            })
            .collect();
        let gravity = self.gravity;
        let mut moved = Vec::new();
        for (id, carried) in riders {
            let Some(item) = self.items.get_mut(&id) else {
                continue;
            };
            let Some((to, riding)) = carried else {
                item.riding = None;
                continue;
            };
            item.riding = Some(riding);
            let shift = item.body.carry(to - item.position, gravity, dt);
            let to = item.position + shift;
            if shift.length() > MOVED {
                item.position = to;
                item.model_transform = Mat4::from_translation(shift) * item.model_transform;
                moved.push((id, to));
            }
        }
        moved
    }

    /// T07-061: which items rest on a mover's part now. Only a body resting on something that moves
    /// is looked at; anything else rides nothing.
    fn note_item_riders<S: SpatialQuery + ?Sized>(&mut self, physics: &S) {
        if !self.has_mover_parts() {
            return;
        }
        let found: Vec<(EntityId, Option<Riding>)> = self
            .items
            .iter()
            .map(|(&id, item)| {
                let resting = matches!(
                    item.body.motion(),
                    crate::free_body::Motion::Resting { on_moving: true }
                );
                let foot = resting.then(|| item.position + Vec3::Y * item.hull.bottom);
                (id, self.riding_at(physics, foot, None, item.riding))
            })
            .collect();
        for (id, riding) in found {
            if let Some(item) = self.items.get_mut(&id) {
                if riding.is_none() {
                    item.body.uncarried();
                }
                item.riding = riding;
            }
        }
    }

    /// The mover's part a free body whose lowest point is `foot` lies on (T07-061), `own` being its
    /// own collider and `before` what it rode so far: on the same part that is kept, because the
    /// carry updates it. `None` for a body that does not lie still.
    pub(super) fn riding_at<S: SpatialQuery + ?Sized>(
        &self,
        physics: &S,
        foot: Option<Vec3>,
        own: Option<ColliderId>,
        before: Option<Riding>,
    ) -> Option<Riding> {
        let filter = QueryFilter {
            mask: Layers::PLATFORM,
            statics: false,
            dynamics: true,
            exclude: own,
            front_only: false,
        };
        let ray = Ray::new(foot? + Vec3::Y * RIDE_PROBE_LIFT, Vec3::NEG_Y)?;
        let hit = physics.raycast(&ray, RIDE_PROBE_LIFT * 2.0, &filter)?;
        let part = hit.collider.and_then(super::mover_part_of_collider)?;
        before
            .filter(|r| r.part == part)
            .or_else(|| self.ride(part))
    }

    /// Run the items' bodies until none is falling or flying, at most `seconds` of simulation:
    /// the level as it looks a few seconds after its start (stills, censuses and tests; the game
    /// steps them tick by tick with [`Self::step_items`]).
    pub fn settle_items<S: SpatialQuery + ?Sized>(&mut self, physics: &S, seconds: f32) {
        const STEP: f32 = 1.0 / 60.0;
        let mut time = 0.0;
        while time < seconds {
            self.step_items(physics, STEP);
            time += STEP;
            if self.moving_item_count() == 0 {
                break;
            }
        }
    }

    /// A living player touches the item `id` without needing it: the item raises `Picked` and its
    /// spawner `OnePicked`, though nothing is taken or counted (`item-classes.md` section 5
    /// rule 1). The original says so on every step the touch lasts; here at most once in
    /// [`super::spawners::HOP_SECONDS`] of the level's time, its step.
    pub(super) fn touch_unneeded_item(&mut self, id: EntityId) {
        let now = self.spawner_time();
        let step = f64::from(super::spawners::HOP_SECONDS);
        if self
            .refused_items
            .get(&id)
            .is_some_and(|&last| now - last < step - 1e-6)
        {
            return;
        }
        self.refused_items.insert(id, now);
        self.raise_spawner_event("Picked", id);
        if let Some(&spawner) = self.spawned_by.get(&id) {
            self.raise_spawner_event("OnePicked", spawner);
        }
    }

    /// Changes every time an item moves, so that whoever draws the items knows to draw them
    /// again.
    #[must_use]
    pub fn items_revision(&self) -> u64 {
        self.items_revision
    }

    /// How many items are still falling or flying.
    #[must_use]
    pub fn moving_item_count(&self) -> usize {
        self.items
            .values()
            .filter(|i| {
                matches!(
                    i.body.motion(),
                    crate::free_body::Motion::Loose | crate::free_body::Motion::Moving
                )
            })
            .count()
    }

    /// Every item model this level can show: of the items in it and of its spawners' item templates.
    #[must_use]
    pub fn item_model_paths(&self) -> std::collections::BTreeSet<String> {
        self.items
            .values()
            .filter_map(|i| i.model_path.clone())
            .chain(
                self.spawner_setups
                    .values()
                    .filter_map(|s| template_model(&s.template)),
            )
            .collect()
    }

    /// Read the pickup hull of every item model the level's items and spawner templates name
    /// (the default mechanism's, [`Hull::from_model`]) and give it to the items; copies made
    /// later get it from the same cache. A model that cannot be read leaves its items the
    /// standard ball ([`crate::items::STANDARD_ITEM_HULL`]). Returns how many models gave a hull.
    /// Part of [`Self::resolve_enemy_attacks`], the resolve pass the app runs after loading.
    pub fn resolve_item_hulls(&mut self, vfs: &dyn Vfs) -> usize {
        let mut wanted = self.item_model_paths();
        wanted.retain(|path| !self.item_hulls.contains_key(path));
        let read = |path: &str| vfs.read(&VfsPath::new(path).ok()?).ok();
        for path in wanted {
            if let Some(hull) = read(&path).and_then(|bytes| Hull::from_model(&bytes, &read)) {
                self.item_hulls.insert(path, hull);
            }
        }
        for item in self.items.values_mut() {
            if let Some(hull) = item
                .model_path
                .as_ref()
                .and_then(|p| self.item_hulls.get(p))
            {
                item.hull = *hull;
            }
        }
        self.item_hulls.len()
    }

    /// Give the level's static triangles their surfaces (T09-143): the friction and bounce of the
    /// physical materials `materials` name (`ss2_world::collision::physical_materials` of the
    /// level, which is what the triangles' material ids index) read through `vfs`. Part of
    /// [`crate::play::PlaySession::resolve_enemy_attacks`]; without it every contact is the
    /// engine's default surface ([`crate::free_body::Surface::DEFAULT`]).
    pub fn set_surfaces(&mut self, vfs: &dyn Vfs, materials: &[String]) {
        self.surfaces = crate::free_body::SurfaceTable::read(vfs, materials);
    }

    /// What the static triangles are made of.
    #[must_use]
    pub fn surfaces(&self) -> &crate::free_body::SurfaceTable {
        &self.surfaces
    }

    /// Read the surface of the body of every item and prop model the level has (the default
    /// mechanism template's material, [`crate::free_body::Surface::of_model`]); items and props
    /// made later use the same cache. A model that names no readable material is the default
    /// surface. Returns how many models gave one. Part of [`Self::resolve_enemy_attacks`], after
    /// the item hulls and the props are resolved.
    pub fn resolve_model_surfaces(&mut self, vfs: &dyn Vfs) -> usize {
        let mut wanted: std::collections::BTreeSet<String> =
            self.item_hulls.keys().cloned().collect();
        wanted.extend(self.prop_mechanisms.keys().map(|(model, _)| model.clone()));
        // T09-252: what a free body meets on a door or a mover's part.
        wanted.extend(
            self.door_placements
                .values()
                .filter_map(|d| d.model_path.clone()),
        );
        let parts: Vec<String> = self.mover_part_models().map(str::to_string).collect();
        wanted.extend(parts.iter().cloned());
        wanted.retain(|path| !self.model_surfaces.contains_key(path));
        let mut found = 0;
        for path in wanted {
            let read = |path: &str| vfs.read(&VfsPath::new(path).ok()?).ok();
            // T09-252: the body hull's own material, else the model's.
            let surface = read(&path).and_then(|bytes| {
                crate::prop_hulls::body_material(&bytes, "Default", &read)
                    .and_then(|material| match material {
                        HullMaterial::File(path) => crate::free_body::Surface::read(vfs, &path),
                        HullMaterial::Own(surface) => Some(surface),
                    })
                    .or_else(|| crate::free_body::Surface::of_model(vfs, &bytes))
            });
            found += usize::from(surface.is_some());
            self.model_surfaces
                .insert(path, surface.unwrap_or_default());
        }
        let parts = parts
            .iter()
            .map(|p| self.model_surfaces.get(p).copied().unwrap_or_default())
            .collect();
        self.surfaces.set_parts(parts);
        self.note_moving_surfaces();
        found
    }

    /// Note the surface of every prop's and door's collider (T09-252) for the free bodies that
    /// meet them.
    fn note_moving_surfaces(&mut self) {
        let of = |model: Option<&String>| self.model_surfaces.get(model?).copied();
        for prop in self.props.values() {
            self.surfaces
                .note_collider(DamageTarget::collider_id(prop), || {
                    of(prop.model_path.as_ref())
                });
        }
        for (id, door) in &self.door_placements {
            self.surfaces
                .note_collider(ColliderId(id.to_u64()), || of(door.model_path.as_ref()));
        }
    }
}

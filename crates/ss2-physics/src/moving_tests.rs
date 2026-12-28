use super::*;
use crate::query::{PhysMaterialId, QueryFilter, QueryWorld, Shape, SpatialQuery};
use ss2_core::math::Quat;

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = (self.0)
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as f32) / (1_u64 << 31) as f32
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next()
    }

    fn vec(&mut self, extent: f32) -> Vec3 {
        Vec3::from_array([0; 3].map(|_| self.range(-extent, extent)))
    }
}

fn boxed(id: u64, position: Vec3, half: f32) -> DynamicCollider {
    DynamicCollider {
        id: ColliderId(id),
        layers: Layers::bit((id % 3) as u32),
        shape: Shape::Box {
            half_extents: Vec3::splat(half),
        },
        position,
        material: PhysMaterialId(id as u16),
    }
}

/// A lift or the like: its boxes by their middles in its own space, where it stands and the id they share, if any.
#[derive(Clone)]
struct Thing {
    index: u32,
    boxes: Vec<Vec3>,
    at: Mat4,
    id: Option<ColliderId>,
}

impl Thing {
    fn new(rng: &mut Lcg, index: u32) -> Self {
        let count = [0, 1, 7, 40][index as usize % 4];
        Self {
            index,
            boxes: (0..count).map(|_| rng.vec(4.0)).collect(),
            at: Mat4::from_translation(rng.vec(25.0)),
            // Lower than those of the loose ones, between them and above them.
            id: [Some(3), None, Some(450), None][index as usize / 4 % 4].map(ColliderId),
        }
    }

    fn key(&self) -> AssemblyKey {
        AssemblyKey {
            index: self.index,
            id: self.id,
            at: self.at,
        }
    }

    fn place(&self, out: &mut Vec<DynamicCollider>) {
        out.extend((0u64..).zip(&self.boxes).map(|(b, middle)| {
            let own = 1000 + u64::from(self.index) * 100 + b;
            let id = self.id.map_or(own, |id| id.0 + u64::from(self.index));
            boxed(id, self.at.transform_point3(*middle), 0.6)
        }));
    }
}

fn give(moving: &mut Moving, roster: &Roster, things: &[Thing]) -> usize {
    let mut placed = 0;
    moving.set_assemblies(roster, things.iter().map(Thing::key), |key, out| {
        placed += 1;
        assert!(out.is_empty());
        let thing = things.iter().find(|t| t.index == key.index).unwrap();
        thing.place(out);
    });
    placed
}

/// Assemblies that stand, move, turn, come and go are met as if each of their colliders were a loose one.
#[test]
fn assemblies_answer_as_the_same_colliders_given_loose() {
    let mut rng = Lcg(101);
    let mut loose: Vec<_> = (0..200)
        .map(|i| boxed(5 + i * 2, rng.vec(25.0), 0.5))
        .collect();
    let mut things: Vec<Thing> = (0..24).map(|i| Thing::new(&mut rng, i)).collect();
    let mut roster = Roster::default();
    let mut world = QueryWorld::new();
    let filter = QueryFilter::default();
    let mut met = 0;
    for round in 0..60 {
        for c in loose.iter_mut().step_by(4) {
            c.position += rng.vec(0.5);
        }
        match round % 6 {
            1 => things[round % 24].at *= Mat4::from_translation(rng.vec(0.8)),
            2 => things[(round * 7) % 24].at *= Mat4::from_quat(Quat::from_rotation_y(0.4)),
            3 => {
                things.remove((round * 5) % 24);
            }
            4 => {
                let missing = (0..).find(|i| things.iter().all(|t| t.index != *i));
                let missing = missing.unwrap();
                things.insert(missing as usize, Thing::new(&mut rng, missing));
            }
            // All of them others, under the same names.
            5 if round % 12 == 11 => {
                things = (0..24).map(|i| Thing::new(&mut rng, i)).collect();
                roster = Roster::default();
            }
            _ => {}
        }
        world.moving_mut().set_loose(loose.clone());
        give(world.moving_mut(), &roster, &things);
        assert_eq!(world.moving_mut().check(), Ok(()), "round {round}");

        let mut all = loose.clone();
        things.iter().for_each(|t| t.place(&mut all));
        let mut plain = QueryWorld::new();
        plain.set_dynamic(all.clone());
        assert_eq!(world.moving_mut().iter().count(), all.len());
        for c in all.iter().step_by(17) {
            assert_eq!(world.dynamic_position(c.id), plain.dynamic_position(c.id));
        }
        for i in 0..60 {
            let (from, to) = (rng.vec(30.0), rng.vec(30.0));
            let ray = Ray::new(from, to - from).unwrap();
            let filter = QueryFilter {
                exclude: (i % 5 == 0).then(|| all[i * 3].id),
                mask: if i % 4 == 0 {
                    Layers::bit(1)
                } else {
                    filter.mask
                },
                ..filter
            };
            let hit = world.raycast(&ray, 80.0, &filter);
            assert_eq!(hit, plain.raycast(&ray, 80.0, &filter));
            met += usize::from(hit.is_some());
            let (mut a, mut b) = (Vec::new(), Vec::new());
            world.raycast_all(&ray, 80.0, &filter, &mut a);
            plain.raycast_all(&ray, 80.0, &filter, &mut b);
            assert_eq!(a, b);
            let shape = Shape::Capsule {
                half_height: 0.7,
                radius: 0.4,
            };
            assert_eq!(
                world.shapecast(&shape, from, to - from, &filter).unwrap(),
                plain.shapecast(&shape, from, to - from, &filter).unwrap()
            );
            let (mut a, mut b) = (Vec::new(), Vec::new());
            world.overlap(&shape, from, &filter, &mut a).unwrap();
            plain.overlap(&shape, from, &filter, &mut b).unwrap();
            assert_eq!(a, b);
        }
    }
    assert!(met > 400, "{met}");
}

#[test]
fn only_what_has_moved_is_placed_again() {
    let mut rng = Lcg(7);
    let mut things: Vec<Thing> = (0..12).map(|i| Thing::new(&mut rng, i)).collect();
    let roster = Roster::default();
    let mut moving = Moving::default();
    assert_eq!(give(&mut moving, &roster, &things), 12);
    assert_eq!(give(&mut moving, &roster, &things), 0);
    things[3].at = Mat4::from_translation(Vec3::Y);
    assert_eq!(give(&mut moving, &roster.clone(), &things), 1);
    things[6].id = Some(ColliderId(9));
    things.remove(1);
    assert_eq!(give(&mut moving, &roster, &things), 1);
    // Another world takes those it needs, and its changes are its own.
    let mut other = moving.assemblies();
    let before = moving.iter().count();
    assert_eq!(give(&mut other, &roster, &things[2..5]), 0);
    let own: usize = things[2..5].iter().map(|t| t.boxes.len()).sum();
    assert_eq!((other.iter().count(), other.check()), (own, Ok(())));
    let mut elsewhere = things[2..5].to_vec();
    elsewhere[1].at = Mat4::from_translation(Vec3::X);
    assert_eq!(give(&mut other, &roster, &elsewhere), 1);
    assert_eq!(moving.iter().count(), before);
    assert_eq!(give(&mut moving, &roster, &things), 0);
    // Some of them, picked by their keys.
    let mut some = moving.assemblies();
    some.retain_assemblies(|key| (things[2].index..=things[4].index).contains(&key.index));
    assert_eq!((some.iter().count(), some.check()), (own, Ok(())));
    assert_eq!(moving.iter().count(), before);
    // The same names in another level.
    assert_eq!(give(&mut moving, &Roster::default(), &things), 11);
    // The plain way takes them all back.
    moving.set_all(vec![boxed(1, Vec3::ZERO, 1.0)]);
    assert_eq!(moving.iter().count(), 1);
    assert_eq!(give(&mut moving, &roster, &things), 11);
}

/// A save is loaded in which every gate and lift of the level is gone: nothing is left to run into where they stood.
#[test]
fn nothing_is_met_where_the_parts_of_another_roster_stood() {
    let ray = Ray::new(Vec3::new(-10.0, 0.0, 0.0), Vec3::X).unwrap();
    let gate = Thing {
        index: 0,
        boxes: vec![Vec3::ZERO],
        at: Mat4::IDENTITY,
        id: None,
    };
    let mut world = QueryWorld::new();
    give(world.moving_mut(), &Roster::default(), &[gate]);
    let filter = QueryFilter::default();
    assert!(world.raycast(&ray, 100.0, &filter).is_some());
    give(world.moving_mut(), &Roster::default(), &[]);
    assert_eq!(world.moving_mut().check(), Ok(()));
    assert_eq!(world.raycast(&ray, 100.0, &filter), None);
}

/// Of two at the same distance the lower id is met, whichever of the two kinds it is.
#[test]
fn a_tie_between_a_loose_one_and_an_assembly_goes_to_the_lower_id() {
    let ray = Ray::new(Vec3::new(-10.0, 0.0, 0.0), Vec3::X).unwrap();
    for (loose, id) in [(2, 5), (5, 2)] {
        // Two boxes of one id: the first given is met, whatever its place in the tree.
        let thing = Thing {
            index: 0,
            boxes: vec![Vec3::ZERO, Vec3::ZERO],
            at: Mat4::IDENTITY,
            id: Some(ColliderId(id)),
        };
        let mut world = QueryWorld::new();
        let body = DynamicCollider {
            shape: Shape::Box {
                half_extents: Vec3::splat(0.6),
            },
            ..boxed(loose, Vec3::ZERO, 0.0)
        };
        world.moving_mut().set_loose(vec![body]);
        give(world.moving_mut(), &Roster::default(), &[thing]);
        let filter = QueryFilter::default();
        let hit = world.raycast(&ray, 100.0, &filter).unwrap();
        assert_eq!(hit.collider, Some(ColliderId(2)));
        let shape = Shape::Sphere { radius: 0.5 };
        let from = Vec3::new(-10.0, 0.0, 0.0);
        let hit = world.shapecast(&shape, from, Vec3::X * 20.0, &filter);
        assert_eq!(hit.unwrap().unwrap().collider, Some(ColliderId(2)));
    }
}

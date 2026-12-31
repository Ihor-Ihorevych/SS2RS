use ss2_core::math::Vec3;
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;
use ss2_sim::{EntityId, Record, RecordValue, Transform};

use crate::difficulty::{CoopScaling, Difficulty, DifficultyTable, Effective};
use crate::entities::{GameplayWorld, player_entity_id};
use crate::macros::MacroValue;
use crate::rides::{Mobility, RideCamera, RideKind, RideProfile, Seat};

const RIDE: &str = "Content/Test/Ride.ep";
const DT: f32 = 0.05;

fn hovercraft() -> RideProfile {
    RideProfile {
        seats: vec![Seat {
            name: "Seat".into(),
            at: Vec3::Y,
            enter: Some(Vec3::new(-2.0, 0.0, 0.0)),
            ..Seat::default()
        }],
        kind: RideKind::Ground(Mobility {
            forward: 10.0,
            backward: 6.0,
            side: 6.0,
            accel: 30.0,
            decel: 15.0,
            jump: 5.0,
            turn: crate::rides::VEHICLE_TURN,
            turn_accel: None,
            lean: None,
            hover: Some(crate::hover::Hover::default()),
            turns_to_walk: false,
            ball_jump: None,
            seat_follows_keys: false,
            footing: None,
        }),
        camera: RideCamera::named(""),
        camera_origin: 0.0,
        gun: None,
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: None,
        gun_limits: None,
        shooting: false,
    }
}

/// A spawner of one craft that counts against `limit`, at the origin; what it copies is far away.
fn records(limit: i64) -> [Record; 2] {
    let at = |id: u32, class: &str| {
        Record {
            placement: Some(Transform::from_translation([
                if id == 200 { 500.0 } else { 0.0 },
                0.0,
                0.0,
            ])),
            ..Record::new(id, class)
        }
        .member("CEntity", "1", RecordValue::Int(id.into()))
    };
    [
        at(100, "SSpawnerEntity")
            .member("SSpawnerEntity", "1", RecordValue::Int(1))
            .member("SSpawnerEntity", "2", RecordValue::Int(1))
            .member("SSpawnerEntity", "120", RecordValue::Ref(Some(200)))
            .member("SSpawnerEntity", "200", RecordValue::Int(limit)),
        at(200, "SHovercraftCharacterEntity")
            .member(
                "SPuppetEntity",
                "en_pppPuppetParams",
                RecordValue::File(RIDE.into()),
            )
            .member("SPuppetEntity", "en_slHealth", RecordValue::Int(500))
            .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(500)),
    ]
}

/// A floor from -`half` to `half` along X and Z.
fn floor(half: f32) -> QueryWorld {
    let corner = |x: f32, z: f32| Vec3::new(x * half, 0.0, z * half);
    let [a, b, c, d] = [
        corner(-1.0, -1.0),
        corner(-1.0, 1.0),
        corner(1.0, 1.0),
        corner(1.0, -1.0),
    ];
    let mesh = TriMesh::new(&[a, b, c, d], &[0, 1, 2, 0, 2, 3]).unwrap();
    let mut physics = QueryWorld::new();
    physics
        .set_static(mesh, vec![PhysMaterialId(0); 2])
        .unwrap();
    physics
}

struct Level {
    world: GameplayWorld,
    physics: QueryWorld,
    spawner: EntityId,
}

impl Level {
    fn new(limit: i64, half: f32) -> Self {
        let mut world = GameplayWorld::new();
        world.set_ride_profile(RIDE, hovercraft());
        let report = world.spawn_records(&records(limit));
        let spawner = report.entities[0].1.expect("the spawner");
        world.set_event_log(true);
        let mut level = Self {
            world,
            physics: floor(half),
            spawner,
        };
        level.players(1);
        level
    }

    /// `n` players stand far from the craft.
    fn players(&mut self, n: u32) {
        for slot in 0..n {
            let at = Vec3::new(-60.0 + slot as f32, 0.0, 60.0);
            self.world.sync_player(slot, at, true, 100.0);
        }
    }

    fn start(&mut self) {
        let effective = Effective::new(
            DifficultyTable::PC.get(Difficulty::Normal),
            &CoopScaling::NONE,
            1,
        )
        .unwrap();
        assert!(self.world.trigger_spawner_simple(self.spawner, &effective));
        self.run(0.2);
    }

    fn run(&mut self, seconds: f32) {
        for _ in 0..(seconds / DT).ceil() as u32 {
            self.world.think_spawners(DT);
            self.world.think_rides(&self.physics, DT);
        }
    }

    fn craft(&self) -> Vec<EntityId> {
        self.world
            .rides()
            .filter(|id| self.world.spawned_by.contains_key(id))
            .collect()
    }

    fn heard(&self, event: &str) -> usize {
        self.world
            .named_event_counts()
            .get(event)
            .copied()
            .unwrap_or(0)
    }
}

/// One player has the level's own craft; each further one has a copy beside it, also who comes in later, and none
/// stands in another. The spawner made one, and says so once.
#[test]
fn each_player_of_a_team_has_a_craft() {
    let mut level = Level::new(4, 100.0);
    level.start();
    level.run(3.0);
    assert_eq!(level.craft().len(), 1, "alone");
    for players in [2, 3, 7] {
        level.players(players);
        level.run(3.0);
        assert_eq!(level.craft().len(), players as usize);
    }
    let at: Vec<Vec3> = level
        .craft()
        .iter()
        .map(|id| level.world.entity_position(*id).unwrap())
        .collect();
    for (i, a) in at.iter().enumerate() {
        assert!(a.length() < 20.0, "{a} is by the level's own place");
        for b in &at[i + 1..] {
            assert!((*a - *b).length() > 1.6, "{a} and {b} stand apart");
        }
    }
    let own = level.world.last_spawned(level.spawner).unwrap();
    assert!(level.world.entity_position(own).unwrap().length() < 0.1);
    assert_eq!(level.heard("SpawneeAvailable"), 1);
    assert_eq!(level.heard("AllSpawned"), 1);
}

/// Where there is no room beside it the next one waits until the level's own has gone.
#[test]
fn a_copy_waits_for_room() {
    let mut level = Level::new(4, 1.5);
    level.players(2);
    level.start();
    level.run(5.0);
    assert_eq!(level.craft().len(), 1, "nothing but the edge round it");
    let own = level.craft()[0];
    level
        .world
        .place_upright(own, Vec3::new(30.0, 0.0, 0.0), None);
    level.run(2.0);
    assert_eq!(level.craft().len(), 2);
}

/// The level's script waits for its own craft to be boarded, ends that one's ride and counts the wrecks of its spawner:
/// a copy that is boarded counts for it, once, goes when it goes, and is no wreck of the spawner's.
#[test]
fn the_script_hears_of_a_copy_as_of_its_own_craft() {
    let mut level = Level::new(4, 100.0);
    level.players(3);
    level.start();
    level.run(3.0);
    let own = level.world.last_spawned(level.spawner).unwrap();
    let copies = level.world.copies_of(own).to_vec();
    assert_eq!(copies.len(), 2);
    assert!(level.world.board(player_entity_id(1), copies[0], 0));
    level.run(0.2);
    assert_eq!(
        level.heard("AllRidersSittingInRide"),
        2,
        "its own and the level's"
    );
    assert!(level.world.board(player_entity_id(2), copies[1], 0));
    level.run(0.2);
    assert_eq!(level.heard("AllRidersSittingInRide"), 3, "only its own");
    level.world.credit_spawnee_death(copies[1]);
    assert_eq!(level.heard("AllKilled"), 0);
    level
        .world
        .action_for_test(MacroValue::Entity(own), "DropDead", &[]);
    for id in [own, copies[0], copies[1]] {
        assert!(level.world.puppet(id).is_none_or(|p| !p.alive));
    }
    level.run(3.0);
    assert!(
        level.craft().is_empty(),
        "none is made after the ride has ended"
    );
}

/// A craft made high up falls to the floor, faster and faster, and the copies stand beside it down there; one that is
/// a little above it is left as the level put it.
#[test]
fn a_craft_made_in_the_air_comes_down() {
    let mut level = Level::new(4, 100.0);
    level.players(2);
    level.start();
    let own = level.craft()[0];
    let height = |level: &Level, id| level.world.entity_position(id).unwrap().y;
    level.world.place_upright(own, Vec3::Y * 1.0, None);
    level.run(0.3);
    assert_eq!(height(&level, own), 1.0);
    level.world.place_upright(own, Vec3::Y * 9.5, None);
    level.run(0.5);
    let on_the_way = height(&level, own);
    assert!(on_the_way > 3.0 && on_the_way < 8.0, "{on_the_way}");
    level.run(2.0);
    assert!(height(&level, own).abs() < 0.5);
    let craft = level.craft();
    assert_eq!(craft.len(), 2);
    assert!(height(&level, craft[1]).abs() < 0.5);
    // Whoever sits in it holds it where they fly it.
    level.world.place_upright(own, Vec3::Y * 9.5, None);
    assert!(level.world.board(player_entity_id(1), own, 0));
    level.run(1.0);
    assert_eq!(height(&level, own), 9.5);
}

/// The craft of the enemy are not multiplied.
#[test]
fn an_enemy_s_craft_is_left_alone() {
    let mut level = Level::new(3, 100.0);
    level.players(4);
    level.start();
    level.run(3.0);
    assert_eq!(level.craft().len(), 1);
}

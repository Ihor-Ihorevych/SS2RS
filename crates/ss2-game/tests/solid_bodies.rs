//! Data-gated (skips without `SS2_DATA_DIR`): the retail masses and hulls behind the characters
//! the player cannot walk through (roadmap T09-205), and that a solid player is still within the
//! reach of those who come at him. Run with `--nocapture` for the table.

use ss2_core::math::Vec3;
use ss2_game::ai::AiProfile;
use ss2_game::entities::{Alignment, GameplayWorld};
use ss2_game::hull::mass_from_model;
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;
use ss2_sim::{Record, RecordValue, Transform};
use ss2_vfs::{Vfs, VfsPath};

const PUPPETS: &str = "Content/SeriousSam2/Databases/Puppets";
const BEHAVIORS: &str = "Content/SeriousSam2/Databases/Behaviors/Enemies";

fn mass(vfs: &dyn Vfs, params: &str) -> Option<f32> {
    let read = |file: &str| vfs.read(&VfsPath::new(file).ok()?).ok();
    let model = ss2_game::model_clips::puppet_model_path(vfs, &format!("{PUPPETS}/{params}"))?;
    mass_from_model(&read(&model)?, &read)
}

#[test]
fn the_mechanisms_give_the_masses() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    for (params, kilograms) in [
        ("Player/Player.ep", 100.0),
        ("Animals/Chicken.ep", 10.0),
        ("Enemies/Kleer.ep", 70.0),
        ("Enemies/Albino.ep", 850.0),
        ("Bosses/Kwongo.ep", 10_000.0),
    ] {
        assert_eq!(mass(&vfs, params), Some(kilograms), "{params}");
    }
}

fn floor() -> QueryWorld {
    let v = [
        Vec3::new(-60.0, 0.0, -60.0),
        Vec3::new(60.0, 0.0, -60.0),
        Vec3::new(60.0, 0.0, 60.0),
        Vec3::new(-60.0, 0.0, 60.0),
    ];
    let mut world = QueryWorld::new();
    world
        .set_static(
            TriMesh::new(&v, &[0, 2, 1, 0, 3, 2]).unwrap(),
            vec![PhysMaterialId(0); 2],
        )
        .unwrap();
    world
}

#[test]
fn those_that_fight_hand_to_hand_still_reach_a_solid_player() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let physics = floor();
    let profile = AiProfile::default();
    let mut missed = Vec::new();
    for name in [
        "Kleer",
        "Neanderthal",
        "Neanderthal_Gigant",
        "Albino",
        "Rhino",
        "Lizard",
        "ZombieSoldier",
        "BullSoldier",
    ] {
        let record = Record {
            // Turned round: facing the player.
            placement: Some(Transform::new([0.0, 1.0, 0.0, 0.0], [0.0, 0.0, -10.0])),
            ..Record::new(1, "SLeggedCharacterEntity")
        }
        .member("CEntity", "1", RecordValue::Int(1))
        .member(
            "SPuppetEntity",
            "en_pppPuppetParams",
            RecordValue::File(format!("{PUPPETS}/Enemies/{name}.ep")),
        )
        .member("SPuppetEntity", "en_slHealth", RecordValue::Int(5000))
        .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(5000))
        .member(
            "SPuppetEntity",
            "en_pcbCharacterBehavior",
            RecordValue::File(format!("{BEHAVIORS}/{name}.cb")),
        );
        let mut world = GameplayWorld::new();
        let id = world.spawn_records(&[record]).entities[0].1.unwrap();
        world.resolve_enemy_attacks(&vfs, &profile);
        world.puppet_mut(id).unwrap().alignment = Alignment::Evil;
        let eye = Vec3::new(0.0, 1.95, 0.0);
        world.sync_player(0, Vec3::ZERO, true, 100.0);
        let mut attacks = 0;
        let mut nearest = f32::MAX;
        for _ in 0..1200 {
            attacks += world.think_ai(&physics, &[eye], &profile, 1.0 / 60.0).len();
            let at = world.puppet(id).unwrap().position;
            nearest = nearest.min(at.x.hypot(at.z));
        }
        let solid = world.player_solids(Vec3::ZERO);
        let radius = world.puppet(id).unwrap().hull.radius;
        println!(
            "{name}: radius {radius:.2}, mass {:?}, nearest {nearest:.2} m, {attacks} attacks, {} hulls",
            world.puppet(id).unwrap().mass,
            solid.first().map_or(0, |s| s.parts.len())
        );
        assert!(!solid.is_empty(), "{name} is not solid");
        // A rhino's charge has neither a kick animation nor a blast: it hurts by running into
        // its foe (the contact kick of `entities_air`, T09-207), not by an attack.
        if attacks == 0 && name != "Rhino" {
            missed.push(name);
        }
    }
    assert!(missed.is_empty(), "never attacked: {missed:?}");
}

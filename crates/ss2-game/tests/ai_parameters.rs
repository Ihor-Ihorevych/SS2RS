//! Data-gated (skips without `SS2_DATA_DIR`): roadmap T09-041 — every puppet a real campaign
//! level spawns gets the shared AI framework's own state and runs through its think step without
//! panicking, the same way `tests/spawn_level_entities.rs` checks the class registry (T09-001).

use ss2_core::math::Vec3;
use ss2_game::ai::{AiPhase, AiProfile};
use ss2_game::entities::GameplayWorld;
use ss2_physics::query::QueryWorld;
use ss2_vfs::{Vfs, VfsPath};

const BRANCHESTER: &str =
    "Content/SeriousSam2/Levels/02_Magnor/2_3_Branchester/2_3_Branchester.wld";

#[test]
fn branchesters_puppets_get_ai_parameters() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let bytes = vfs.read(&VfsPath::new(BRANCHESTER).unwrap()).unwrap();

    let mut world = GameplayWorld::new();
    let report = world.spawn_level(&bytes).unwrap();
    assert_eq!(report.refused, 0);
    assert!(world.puppet_count() > 0, "Branchester places enemies");

    // Every freshly spawned puppet starts idle, with the shared profile ready to use (T09-041:
    // one profile for every puppet today, T09-048's own per-enemy numbers later).
    for puppet in world.alive_puppets() {
        assert_eq!(
            puppet.ai.phase,
            AiPhase::Idle,
            "a freshly spawned puppet has not perceived anyone yet"
        );
        assert_eq!(puppet.ai.attack_cooldown, 0.0, "ready to attack at once");
    }
    let before: Vec<Vec3> = world.alive_puppets().map(|p| p.position).collect();

    // A player far outside the level (no visible target for anyone): one AI tick must not panic
    // over the whole real roster, and must leave every puppet idle and unmoved.
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let far_away = [Vec3::new(1.0e6, 1.0e6, 1.0e6)];
    let attacks = world.think_ai(&physics, &far_away, &profile, 1.0 / 60.0);
    assert!(attacks.is_empty());
    let after: Vec<Vec3> = world.alive_puppets().map(|p| p.position).collect();
    assert_eq!(before, after, "nobody saw the distant player, nobody moved");
    for puppet in world.alive_puppets() {
        assert_eq!(puppet.ai.phase, AiPhase::Idle);
    }

    println!(
        "{BRANCHESTER}: {} puppets, every one carries T09-041's AI state and ran through think_ai",
        world.puppet_count()
    );
}

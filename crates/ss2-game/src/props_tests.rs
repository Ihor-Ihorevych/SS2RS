use super::*;

const PLAYER: bool = true;

#[test]
fn the_body_table_follows_the_original() {
    use DamageType::{Bullet, Cutting, Kicking, Piercing, Plasma};
    // Body 0 takes everything; body 1 shrugs off piercing and the elemental group.
    assert_eq!(body_multiplier(0, Bullet), 1.0);
    assert_eq!(body_multiplier(1, Piercing), 0.0);
    assert_eq!(body_multiplier(1, Plasma), 0.0);
    assert_eq!(body_multiplier(1, Bullet), 0.0);
    assert_eq!(body_multiplier(1, Kicking), 1.0);
    // Body 3 (the commonest, 184 models): cutting 1.5, drowning and cold 0, the rest 1.
    assert_eq!(body_multiplier(3, Cutting), 1.5);
    assert_eq!(body_multiplier(3, DamageType::Drowning), 0.0);
    assert_eq!(body_multiplier(3, DamageType::Cold), 0.0);
    assert_eq!(body_multiplier(3, Bullet), 1.0);
    // Body 4 shrugs off the blunt, crushing and cutting kinds, the elemental group and the abyss.
    for t in [
        Piercing,
        Cutting,
        DamageType::Blunt,
        DamageType::Crushing,
        Plasma,
    ] {
        assert_eq!(body_multiplier(4, t), 0.0);
    }
    assert_eq!(body_multiplier(4, Kicking), 1.0);
    // Body 6: cutting and heat 1.5.
    assert_eq!(body_multiplier(6, Cutting), 1.5);
    assert_eq!(body_multiplier(6, DamageType::Heat), 1.5);
    assert_eq!(body_multiplier(2, DamageType::Cold), 0.0);
    assert_eq!(body_multiplier(2, Bullet), 1.0);
}

#[test]
fn the_global_multipliers_scale_by_kind_and_dealer() {
    // Body 0: bullets 1, cutting 0.25, explosions 1.5, kicks 2, a non-player dealer 6.
    assert_eq!(applied_damage(20.0, DamageType::Bullet, 0, PLAYER), 20);
    assert_eq!(applied_damage(100.0, DamageType::Cutting, 0, PLAYER), 25);
    assert_eq!(applied_damage(100.0, DamageType::Explosion, 0, PLAYER), 150);
    assert_eq!(applied_damage(100.0, DamageType::Impact, 0, PLAYER), 150);
    assert_eq!(applied_damage(10.0, DamageType::Kicking, 0, PLAYER), 20);
    assert_eq!(applied_damage(10.0, DamageType::Bullet, 0, !PLAYER), 60);
    // Truncated, and an immune body takes nothing.
    assert_eq!(applied_damage(9.9, DamageType::Bullet, 0, PLAYER), 9);
    assert_eq!(applied_damage(500.0, DamageType::Bullet, 1, PLAYER), 0);
}

#[test]
fn some_kinds_break_every_phase_at_once() {
    for t in [
        DamageType::Kicking,
        DamageType::Cutting,
        DamageType::Crushing,
        DamageType::Abyss,
        DamageType::Shockwave,
    ] {
        assert!(breaks_every_phase(t), "{t:?}");
    }
    assert!(!breaks_every_phase(DamageType::Bullet));
    assert!(!breaks_every_phase(DamageType::Explosion));
}

#[test]
fn damage_adds_up_only_within_the_window_and_breaks_above_the_health() {
    let mut a = Accumulator::FRESH;
    // Ten pellets in one instant: 10 x 15 = 150 is above 100.
    let breaks: Vec<bool> = (0..10).map(|_| a.receive(15, 100)).collect();
    assert_eq!(
        breaks.iter().position(|&b| b),
        Some(6),
        "the 7th pellet: 105 is above 100"
    );
    assert_eq!(
        a.sum, 45,
        "the sum starts over after a break: three more pellets"
    );
    // A slow pistol: 20 every 0.3 s never adds up.
    let mut a = Accumulator::FRESH;
    for _ in 0..50 {
        a.tick(0.3);
        assert!(!a.receive(20, 100));
        assert_eq!(a.sum, 20);
    }
    // Exactly the health does not break it; health -1 breaks at once.
    let mut a = Accumulator::FRESH;
    assert!(!a.receive(100, 100));
    assert!(a.receive(1, 100));
    let mut a = Accumulator::FRESH;
    assert!(a.receive(0, -1));
    // Hits 0.1 s apart still add up; 0.2 s apart do not.
    let mut a = Accumulator::FRESH;
    assert!(!a.receive(60, 100));
    a.tick(0.1);
    assert!(a.receive(60, 100));
    let mut a = Accumulator::FRESH;
    assert!(!a.receive(60, 100));
    a.tick(0.2);
    assert!(!a.receive(60, 100));
}

/// T09-470: the four retail models whose substitute is stored inside their destruction file break into
/// nothing: three name themselves (the original reports a destruction loop and the model disappears), one
/// names a helper configuration without a mesh.
#[test]
fn a_substitute_stored_inside_the_file_leaves_nothing() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let base = "Content/SeriousSam2/Models/Levels/";
    for path in [
        "01_Mdigbo/Architecture/House_25/House.mdl",
        "03_Brimland/Plants/Swamptree_01/Phase02/Phase02.mdl",
        "08_Sirius/Architecture/Platform_18/Platform_Glass.mdl",
        "Multiplayer/DM_Metropolis/House_15/House_15.mdl",
    ] {
        let data = read_path(&vfs, &format!("{base}{path}")).unwrap();
        assert!(data.breakable, "{path}");
        assert_eq!(data.substitute, Substitute::None, "{path}");
        let chain = destruction_chain(&vfs, &format!("{base}{path}"));
        assert_eq!(chain.len(), 1, "{path}");
        assert!(chain[0].breaks, "{path}");
    }
}

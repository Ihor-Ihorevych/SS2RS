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

/// A `.mdl` of nothing but its box and what it does as it breaks: it turns into `next` and has that play `shake` and
/// `sway`.
fn breaking_model(next: Option<&str>, shake: &str, sway: &str) -> Vec<u8> {
    use ss2_testkit::fixtures::ctsemeta::{MetaBuilder, ObjectBytes, TypeBlock};
    let mut b = MetaBuilder::new();
    b.type_block(TypeBlock::primitive(0, "INDEX", 4, 4));
    b.type_block(TypeBlock::primitive(1, "FLOAT", 4, 4));
    b.type_block(TypeBlock::primitive(2, "IDENT", 4, 4));
    b.type_block(TypeBlock::class(3, "CResource", 1, 5, None, &[("1", 0)]));
    let corners = [("1", 1), ("2", 1), ("3", 1), ("4", 1), ("5", 1), ("6", 1)];
    b.type_block(TypeBlock::class(4, "Box3f", 1, 5, None, &corners));
    b.type_block(TypeBlock::pointer(5, "CModelConfiguration*", 6));
    let members = [("1", 4), ("14", 7)];
    let model = TypeBlock::class(6, "CModelConfiguration", 1, 5, Some(3), &members);
    b.type_block(model);
    b.type_block(TypeBlock::pointer(7, "CDestructionHolder*", 8));
    let list = [("1", 9)];
    b.type_block(TypeBlock::class(8, "CDestructionHolder", 1, 5, None, &list));
    let name = "CStaticArray<CDestructionConfig*>";
    b.type_block(TypeBlock::short(9, name, 0, 6, 10));
    b.type_block(TypeBlock::pointer(10, "CDestructionConfig*", 11));
    let members = [("2", 5), ("5", 2), ("8", 2)];
    let config = TypeBlock::class(11, "CDestructionConfig", 1, 5, None, &members);
    b.type_block(config);
    let (shake, sway) = (b.identifier(shake), b.identifier(sway));
    let next = next.map(|path| {
        let file = b.file_ref(path, 0);
        b.external_object(40, file, 0, 6);
        40
    });
    let corners = [-1.0, 0.0, -1.0, 1.0, 2.0, 1.0];
    let main = ObjectBytes::new().u32(1);
    let main = corners.into_iter().fold(main, ObjectBytes::f32);
    b.object(20, 6, main.object_ref(Some(21)).finish());
    let holder = ObjectBytes::new().array_header(b"STAR", 1);
    b.object(21, 8, holder.object_ref(Some(22)).finish());
    let config = ObjectBytes::new().object_ref(next).u32(shake).u32(sway);
    b.object(22, 11, config.finish());
    b.build().unwrap()
}

/// T09-906: what a phase plays is named by the model that breaks into it, not by its own.
#[test]
fn a_phase_plays_what_the_one_before_it_names() {
    let tree = breaking_model(Some("Content/Stump.mdl"), "Shake", "Idle");
    let stump = breaking_model(None, "", "");
    let files = [
        ("Content/Tree.mdl", &tree[..]),
        ("Content/Stump.mdl", &stump),
    ];
    let vfs = ss2_vfs::MemoryVfs::from_files(files).unwrap();
    let chain = moving_destruction_chain(&vfs, "Content/Tree.mdl");
    let models: Vec<&str> = chain.iter().map(|(p, _)| p.model.as_str()).collect();
    assert_eq!(models, ["Content/Tree.mdl", "Content/Stump.mdl"]);
    assert_eq!(chain[0].1.shake.as_deref(), Some("Shake"));
    assert_eq!(chain[0].1.sway.as_deref(), Some("Idle"));
    assert!(chain[1].1.is_empty(), "an empty name is none");
    let plain = destruction_chain(&vfs, "Content/Tree.mdl");
    assert_eq!(plain, chain.into_iter().map(|c| c.0).collect::<Vec<_>>());
}

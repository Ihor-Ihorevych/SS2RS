use super::*;

// ---- the deterministic nominal speed ---------------------------------------------------------

#[test]
fn nominal_speed_is_in_range_and_deterministic_per_puppet() {
    let a = EntityId::new(7, 0);
    let b = EntityId::new(8, 0);
    let speed_a = nominal_speed(8.5, 9.5, a);
    let speed_b = nominal_speed(8.5, 9.5, b);
    assert!((8.5..9.5).contains(&speed_a), "{speed_a} in [min, max)");
    assert!((8.5..9.5).contains(&speed_b));
    assert_eq!(
        nominal_speed(8.5, 9.5, a),
        speed_a,
        "the same puppet always draws the same speed"
    );
    assert_ne!(
        speed_a, speed_b,
        "two different puppets are not forced to the same draw \
         (not a proof of distinctness in general, just this pair)"
    );
}

#[test]
fn nominal_speed_tolerates_a_swapped_min_and_max() {
    let id = EntityId::new(1, 0);
    let a = nominal_speed(9.5, 8.5, id);
    let b = nominal_speed(8.5, 9.5, id);
    assert_eq!(a, b, "min above max is read the same as max above min");
}

#[test]
fn a_degenerate_zero_width_range_always_gives_that_one_speed() {
    let id = EntityId::new(42, 3);
    assert_eq!(nominal_speed(6.0, 6.0, id), 6.0);
}

// ---- ShootAttack::cooldown / in_range ----------------------------------------------------------

fn shoot(start_distance: f32, wait_before: f32, aim_time: f32, wait_after: f32) -> ShootAttack {
    ShootAttack {
        start_distance,
        wait_before,
        aim_time,
        wait_after,
        blast_count: 1,
        projectile: None,
        bullets: None,
    }
}

#[test]
fn an_all_zero_pacing_process_still_floors_at_the_minimum_cooldown() {
    // Kleer's own `Chainballs` (enemy-runtime-behavior.md section 1): wait 0 / aim 0 / after 0.
    let s = shoot(-1.0, 0.0, 0.0, 0.0);
    assert_eq!(s.cooldown(), MIN_SHOOT_COOLDOWN);
}

#[test]
fn pacing_sums_the_three_waits() {
    // SciFi_Grunt's own `Shoot` (enemy-runtime-behavior.md section 1): wait 0 / aim 0.5 / after 0.1.
    let s = shoot(-1.0, 0.0, 0.5, 0.1);
    assert!((s.cooldown() - 0.6).abs() < 1e-6);
}

#[test]
fn a_disabled_wait_of_minus_one_does_not_subtract() {
    let s = shoot(-1.0, -1.0, 0.0, 0.5);
    assert!((s.cooldown() - 0.5).abs() < 1e-6);
}

#[test]
fn a_negative_or_zero_start_distance_always_passes_the_gate() {
    let s = shoot(-1.0, 0.0, 0.0, 0.0);
    assert!(s.in_range(0.1));
    assert!(s.in_range(1_000.0));
}

#[test]
fn a_positive_start_distance_gates_by_horizontal_distance() {
    // Prince Chan's own `Breath` (enemy-runtime-behavior.md section 1 table): start 300.
    let s = shoot(300.0, 0.5, 0.0, 0.5);
    assert!(s.in_range(299.9));
    assert!(!s.in_range(300.1));
}

// ---- EnemyAttackProfile::engage_range / bands / fallback ---------------------------------------

#[test]
fn engage_range_is_the_farther_of_the_two_bands_when_both_are_resolved() {
    // T09-042: the chase now stops at the outer edge of whichever band is farther, not always
    // the melee one (module docs: "T09-042 update") — here the shoot band (no gate: the
    // `DEFAULT_RANGED_ENGAGE_DISTANCE` stand-in, 20.0) is farther than the 3 m melee radius.
    let profile = EnemyAttackProfile {
        chase_speed: 8.5,
        melee: Some(MeleeAttack {
            range: 3.0,
            damage: 15.0,
        }),
        shoot: Some(shoot(-1.0, 0.0, 0.0, 0.0)),
        knockout: None,
    };
    assert_eq!(profile.engage_range(), DEFAULT_RANGED_ENGAGE_DISTANCE);
}

#[test]
fn bands_are_sorted_ascending_even_when_the_shoot_gate_is_closer_than_the_melee_radius() {
    let profile = EnemyAttackProfile {
        chase_speed: 8.5,
        melee: Some(MeleeAttack {
            range: 10.0,
            damage: 15.0,
        }),
        shoot: Some(shoot(4.0, 0.0, 0.0, 0.0)),
        knockout: None,
    };
    let (bands, len) = profile.bands();
    assert_eq!(len, 2);
    assert_eq!(
        bands[0].id,
        crate::ai::BandId::Shoot,
        "4 m is narrower than 10 m"
    );
    assert_eq!(bands[0].distance, 4.0);
    assert_eq!(bands[1].id, crate::ai::BandId::Melee);
    assert_eq!(bands[1].distance, 10.0);
    assert_eq!(profile.engage_range(), 10.0, "still the farther of the two");
}

#[test]
fn band_lookup_on_a_dual_capable_profile_picks_the_narrowest_band_for_the_distance() {
    let profile = EnemyAttackProfile {
        chase_speed: 8.5,
        melee: Some(MeleeAttack {
            range: 3.0,
            damage: 15.0,
        }),
        shoot: Some(shoot(-1.0, 0.0, 0.0, 0.0)), // -> DEFAULT_RANGED_ENGAGE_DISTANCE = 20.0
        knockout: None,
    };
    let (bands, len) = profile.bands();
    assert_eq!(
        crate::ai::band_lookup(&bands[..len], 1.0).map(|m| m.id),
        Some(crate::ai::BandId::Melee)
    );
    assert_eq!(
        crate::ai::band_lookup(&bands[..len], 10.0).map(|m| m.id),
        Some(crate::ai::BandId::Shoot),
        "outside the melee radius but still inside the shoot band"
    );
    assert_eq!(
        crate::ai::band_lookup(&bands[..len], 30.0),
        None,
        "beyond both bands: no band"
    );
}

#[test]
fn a_shoot_only_profile_with_no_gate_uses_the_default_ranged_engage_distance() {
    let profile = EnemyAttackProfile {
        chase_speed: 6.0,
        melee: None,
        shoot: Some(shoot(-1.0, 0.0, 0.0, 0.0)),
        knockout: None,
    };
    assert_eq!(profile.engage_range(), DEFAULT_RANGED_ENGAGE_DISTANCE);
}

#[test]
fn a_shoot_only_profile_with_a_positive_gate_uses_it() {
    let profile = EnemyAttackProfile {
        chase_speed: 6.0,
        melee: None,
        shoot: Some(shoot(300.0, 0.5, 0.0, 0.5)),
        knockout: None,
    };
    assert_eq!(profile.engage_range(), 300.0);
}

#[test]
fn the_fallback_profile_is_kleer_s_old_shared_numbers_as_melee_only() {
    let ai = AiProfile::default();
    let fallback = EnemyAttackProfile::fallback(&ai);
    assert_eq!(fallback.chase_speed, ai.chase_speed);
    assert_eq!(
        fallback.melee,
        Some(MeleeAttack {
            range: ai.attack_range,
            damage: ai.attack_damage,
        })
    );
    assert!(fallback.shoot.is_none());
}

// ---- Data-gated: real `.ep` files of the retail install (skips without SS2_DATA_DIR) ----------

/// Finds the first `.ep` file under `Content/SeriousSam2/Databases/Puppets` whose file stem
/// equals `stem`, ignoring case (the install's own casing is not assumed, unlike
/// `crate::entities_tests`'s synthetic fixture paths).
fn find_ep_by_stem(vfs: &dyn ss2_vfs::Vfs, stem: &str) -> VfsPath {
    use ss2_vfs::EntryKind;
    let mut stack = vec![VfsPath::new("Content/SeriousSam2/Databases/Puppets").unwrap()];
    while let Some(dir) = stack.pop() {
        for entry in vfs.list(&dir).unwrap() {
            let path = dir.join(&entry.name).unwrap();
            if entry.kind == EntryKind::Dir {
                stack.push(path);
                continue;
            }
            if path.extension() == Some("ep")
                && path
                    .as_str()
                    .rsplit('/')
                    .next()
                    .and_then(|f| f.strip_suffix(".ep").or_else(|| f.strip_suffix(".EP")))
                    .is_some_and(|f| f.eq_ignore_ascii_case(stem))
            {
                return path;
            }
        }
    }
    panic!("no {stem}.ep found under Databases/Puppets");
}

/// `enemy-runtime-behavior.md`'s own worked examples (section 1, test vectors): Kleer, Albino,
/// SciFi_Grunt each resolve their own melee range/damage, speed range and shoot pacing straight
/// from their own `.ep` file, not T09-041's shared Kleer-shaped `AiProfile`.
#[test]
fn kleer_albino_and_scifi_grunt_resolve_their_own_worked_example_numbers() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let id = EntityId::new(0, 0); // rnd = deterministic_unit(id); only the range is asserted below.

    let kleer_path = find_ep_by_stem(&vfs, "kleer");
    let kleer = resolve_one(&vfs, kleer_path.as_str(), id).expect("Kleer resolves");
    let kleer_melee = kleer.melee.expect("Kleer has a melee record (Slash)");
    assert_eq!(kleer_melee.range, 3.0, "Slash blast radius");
    assert_eq!(kleer_melee.damage, 15.0);
    assert!(
        (8.5..9.5).contains(&kleer.chase_speed),
        "Kleer's own speed range 8.5/9.5: {}",
        kleer.chase_speed
    );
    let kleer_shoot = kleer
        .shoot
        .expect("Kleer has a shooting process (Chainballs)");
    assert_eq!(kleer_shoot.start_distance, -1.0, "always available");
    assert_eq!(kleer_shoot.blast_count, 2, "Chainballs fires two blasts");

    let albino_path = find_ep_by_stem(&vfs, "albino");
    let albino = resolve_one(&vfs, albino_path.as_str(), id).expect("Albino resolves");
    let albino_melee = albino.melee.expect("Albino has a melee record (Slap)");
    assert_eq!(albino_melee.range, 8.0);
    assert_eq!(albino_melee.damage, 25.0);
    assert_eq!(
        albino.chase_speed, 6.0,
        "Albino's speed range is 6/6 (constant)"
    );
    let albino_shoot = albino.shoot.expect("Albino has a shooting process (Shoot)");
    assert!((albino_shoot.wait_before - 0.5).abs() < 1e-6);
    assert!((albino_shoot.wait_after - 0.5).abs() < 1e-6);

    let grunt_path = find_ep_by_stem(&vfs, "scifi_grunt");
    let grunt = resolve_one(&vfs, grunt_path.as_str(), id).expect("SciFi_Grunt resolves");
    let grunt_melee = grunt.melee.expect("SciFi_Grunt has a melee record (Kick)");
    assert_eq!(grunt_melee.damage, 20.0);
    assert_eq!(grunt.chase_speed, 6.0);
    let grunt_shoot = grunt
        .shoot
        .expect("SciFi_Grunt has a shooting process (Shoot)");
    assert!(
        (grunt_shoot.aim_time - 0.5).abs() < 1e-6,
        "aims half a second"
    );
    assert!((grunt_shoot.wait_after - 0.1).abs() < 1e-6);

    println!(
        "Kleer: melee {:?} shoot-start {} blasts {}; Albino: melee {:?}; SciFi_Grunt: melee {:?} aim {}",
        kleer_melee,
        kleer_shoot.start_distance,
        kleer_shoot.blast_count,
        albino_melee,
        grunt_melee,
        grunt_shoot.aim_time
    );
}

// ---- T09-087: the death explosion -----------------------------------------------------------

fn blast() -> DeathExplosion {
    DeathExplosion {
        threshold: 100,
        ignore_bullets: true,
        damage: 30.0,
        falloff: 6.0,
        hotspot: 2.5,
        impulse: 0.0,
        up_ratio: 0.0,
    }
}

#[test]
fn the_blast_is_full_inside_the_hot_spot_and_linear_down_to_the_fall_off() {
    let b = blast();
    assert_eq!(b.scale_at(0.0), 1.0);
    assert_eq!(b.scale_at(2.5), 1.0, "the hot spot itself is full");
    assert!((b.scale_at(4.25) - 0.5).abs() < 1e-6);
    assert_eq!(b.scale_at(6.0), 0.0, "nothing at the fall-off");
    assert_eq!(b.scale_at(9.0), 0.0);
    // A record with no ramp (hot spot at the fall-off) is all or nothing.
    let flat = DeathExplosion {
        hotspot: 4.0,
        falloff: 4.0,
        ..b
    };
    assert_eq!((flat.scale_at(4.0), flat.scale_at(4.1)), (1.0, 0.0));
}

#[test]
fn bullet_kinds_do_not_count_towards_the_threshold_when_the_record_says_so() {
    use crate::projectile::DamageType;
    let b = blast();
    for t in [
        DamageType::Bullet,
        DamageType::SniperBullet,
        DamageType::Slug,
    ] {
        assert!(!b.counts(t));
    }
    assert!(b.counts(DamageType::Explosion));
    let all = DeathExplosion {
        ignore_bullets: false,
        ..b
    };
    assert!(all.counts(DamageType::Bullet));
}

/// T09-309: a puppet's corpse members: the effect size unless it is -1, and the timing of a
/// configuration of its own (a steady period of -1 stays the global one).
#[test]
fn the_corpse_record_reads_the_effect_size_and_the_own_sink_configuration() {
    use ss2_format_ep::{ParamMember, ParamObject, ParamValue};
    let member = |name: &str, value| ParamMember {
        owner: "X".into(),
        name: name.into(),
        value,
    };
    let object = |members| ParamObject {
        class: "X".into(),
        members,
    };
    let plain = object(vec![
        member("pdp_fStretchOverride", ParamValue::Float(-1.0)),
        member("pdp_pcscCorpseSinkConfig", ParamValue::Null),
    ]);
    assert_eq!(corpse_config_of(&plain), CorpseConfig::default());

    let config = object(vec![
        member("csc_fCorpseSteadyPeriod", ParamValue::Float(100_000.0)),
        member("csc_fCorpseSinkDelay", ParamValue::Float(0.5)),
        member("csc_fCorpseSinkPeriod", ParamValue::Float(1.0)),
    ]);
    let own = object(vec![
        member("pdp_fStretchOverride", ParamValue::Float(3.5)),
        member(
            "pdp_pcscCorpseSinkConfig",
            ParamValue::Object(Box::new(config)),
        ),
    ]);
    let read = corpse_config_of(&own);
    assert_eq!(read.effect_size, Some(3.5));
    assert!(read.own_config);
    assert_eq!(
        (read.steady, read.delay, read.period),
        (Some(100_000.0), Some(0.5), Some(1.0))
    );
}

/// T09-621: a melee attack with no blast (the NPCs' `Happy_Jump`, `TakingBow`,
/// `IdleCrouch_Panic`: an animation to play) is still an attack a script can order by name, so
/// `AttackMelee` finds it and waits for its clip. Dropped from the tables, the prisoner's panic
/// loop of `5_4_town_sewers` (`AttackMelee`, then an event that starts the loop again) ran
/// about a thousand times a second.
#[test]
fn a_melee_attack_without_a_blast_is_in_the_swing_table() {
    use ss2_format_ep::{ParamMember, ParamObject, ParamValue};
    let member = |name: &str, value| ParamMember {
        owner: "X".into(),
        name: name.into(),
        value,
    };
    let object = |members| ParamObject {
        class: "X".into(),
        members,
    };
    let blast = object(vec![
        member("mb_fDamageRadius", ParamValue::Float(2.0)),
        member("mb_slDamage", ParamValue::Float(10.0)),
    ]);
    let bare = |name: &str| {
        ParamValue::Object(Box::new(object(vec![
            member("ma_idName", ParamValue::Ident(name.into())),
            member("ma_idAnimation", ParamValue::Ident(name.into())),
            member("sp_cmbMeleeBlasts", ParamValue::List(Vec::new())),
        ])))
    };
    let armed = ParamValue::Object(Box::new(object(vec![
        member("ma_idName", ParamValue::Ident("Punch".into())),
        member("ma_idAnimation", ParamValue::Ident("Punch".into())),
        member(
            "sp_cmbMeleeBlasts",
            ParamValue::List(vec![ParamValue::Object(Box::new(blast))]),
        ),
    ])));
    let attack = object(vec![member(
        "pa_cmaMelee",
        ParamValue::List(vec![armed, bare("IdleCrouch_Panic"), bare("Happy_Jump")]),
    )]);
    let vfs = ss2_vfs::MemoryVfs::default();
    let tables = attack_tables(&attack, &vfs);
    assert!(tables.swing_named("Punch").is_some());
    assert_eq!(
        tables
            .swing_named("IdleCrouch_Panic")
            .map(|s| (s.animation.as_str(), s.blasts.len())),
        Some(("IdleCrouch_Panic", 0))
    );
    assert!(tables.swing_named("Happy_Jump").is_some());
    // Only the armed one has a damage record.
    assert!(tables.melee_named("Punch").is_some());
    assert!(tables.melee_named("IdleCrouch_Panic").is_none());
}

// T11-012b: what counts as an enemy with every attack resolved.
#[test]
fn an_enemy_is_resolved_only_when_every_attack_came_through() {
    fn member(name: &str, value: ParamValue) -> ss2_format_ep::ParamMember {
        ss2_format_ep::ParamMember {
            owner: "T".to_string(),
            name: name.to_string(),
            value,
        }
    }
    fn object(members: Vec<ss2_format_ep::ParamMember>) -> ParamObject {
        ParamObject {
            class: "T".to_string(),
            members,
        }
    }
    let list = |o: ParamObject| ParamValue::List(vec![ParamValue::Object(Box::new(o))]);
    let named =
        |name: &str, id: &str| object(vec![member(name, ParamValue::Ident(id.to_string()))]);
    let swing = || MeleeSwing {
        animation: "a".to_string(),
        blasts: Vec::new(),
    };
    let mut tables = AttackTables::default();
    tables.swings.push(("Bow".to_string(), swing()));

    // Only an animation with nothing to hit with: no enemy.
    let bow = object(vec![member("pa_cmaMelee", list(named("ma_idName", "Bow")))]);
    assert_eq!(attacks_resolved(&bow, &tables), None);

    // A shooting process that did not come through is not resolved.
    let shoot = object(vec![member(
        "pa_aspShoot",
        list(named("sp_idName", "Fire")),
    )]);
    assert_eq!(attacks_resolved(&shoot, &tables), Some(false));

    // A kind of attack the engine does not read is not resolved either.
    let other = object(vec![member("pa_csomething", list(object(Vec::new())))]);
    assert_eq!(attacks_resolved(&other, &tables), Some(false));

    // A leap the tables know is.
    let leap = object(vec![member("pa_claLeap", list(named("la_idName", "Jump")))]);
    let record = leap_of(&named("la_idName", "Jump"));
    tables.leaps.push(("Jump".to_string(), record));
    assert_eq!(attacks_resolved(&leap, &tables), Some(true));
}

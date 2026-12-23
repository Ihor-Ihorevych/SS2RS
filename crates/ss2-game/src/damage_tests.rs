//! Unit tests for [`super::receive_damage`] against `docs/re/puppet-damage.md`'s own test
//! vectors (section "Test vectors", A-F), the knockback exemption list, the enemy-vs-enemy gate,
//! the co-op divisor's worked examples (`docs/re/puppet-entity-classes.md` section 7) and
//! determinism. A small [`Fake`] stands in for [`crate::entities::PuppetRuntime`]/
//! [`crate::player::PlayerVitals`] — both real implementors have their own integration tests
//! (`entities_tests.rs`, `hitscan_tests.rs`, `projectile_tests.rs`, `player.rs`'s own `tests`
//! module) that this file does not repeat.

use super::*;
use crate::projectile::TargetId;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Fake {
    health: f32,
    armor: f32,
    alive: bool,
    alignment: Alignment,
    is_player: bool,
    sniper_multiplier: f32,
}

impl Fake {
    fn puppet(health: f32, armor: f32, alignment: Alignment) -> Self {
        Self {
            health,
            armor,
            alive: true,
            alignment,
            is_player: false,
            sniper_multiplier: 1.0,
        }
    }

    fn player(health: f32, armor: f32) -> Self {
        Self {
            health,
            armor,
            alive: true,
            alignment: Alignment::Good,
            is_player: true,
            sniper_multiplier: 1.0,
        }
    }
}

impl DamageReceiver for Fake {
    fn health(&self) -> f32 {
        self.health
    }
    fn armor(&self) -> f32 {
        self.armor
    }
    fn set_health_armor(&mut self, health: f32, armor: f32) {
        self.health = health;
        self.armor = armor;
    }
    fn is_alive(&self) -> bool {
        self.alive
    }
    fn set_alive(&mut self, alive: bool) {
        self.alive = alive;
    }
    fn alignment(&self) -> Alignment {
        self.alignment
    }
    fn is_player(&self) -> bool {
        self.is_player
    }
    fn sniper_multiplier(&self) -> f32 {
        self.sniper_multiplier
    }
}

fn hit(amount: f32, damage_type: DamageType) -> Damage {
    Damage {
        amount,
        damage_type,
        dealer: Dealer::World,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    }
}

// ---- puppet-damage.md's own test vectors ---------------------------------------------------

#[test]
fn vector_a_the_player_s_damage_never_depends_on_the_player_count() {
    // Normal difficulty: multiplier 1.0, for 1 player and for 4 — identical result either way
    // (the page's own point: no co-op term for the player's *own* received damage).
    for players in [1_u32, 4] {
        let mut player = Fake::player(100.0, 50.0);
        let ctx = ReceiveContext {
            deathmatch: false,
            enemies_can_fight_each_other: false,
            coop_enemy_strength: CoopEnemyStrength {
                players,
                extra_enemy_strength: 0,
                enemy_strength_per_player: 0,
            },
            player_damage_multiplier: 1.0,
        };
        let outcome = receive_damage(&hit(50.0, DamageType::Bullet), None, &mut player, &ctx);
        assert_eq!(
            (player.health, player.armor, outcome.died),
            (83.0, 17.0, false),
            "players={players}"
        );
    }
}

#[test]
fn vector_b_the_co_op_divisor_bites_only_an_evil_puppet() {
    let damage = hit(50.0, DamageType::Blunt);

    // Solo (P=1), no extra strength: multiplier 1.0, same split as vector A.
    let mut solo = Fake::puppet(100.0, 50.0, Alignment::Evil);
    let outcome = receive_damage(
        &damage,
        None,
        &mut solo,
        &ReceiveContext::single_player(1.0),
    );
    assert_eq!((solo.health, solo.armor, outcome.died), (83.0, 17.0, false));

    // 4-player co-op, extra strength 50, 25 per player: m ~= 0.381, D = floor(50*0.381) = 19.
    let mut coop = Fake::puppet(100.0, 50.0, Alignment::Evil);
    let ctx = ReceiveContext {
        deathmatch: false,
        enemies_can_fight_each_other: false,
        coop_enemy_strength: CoopEnemyStrength {
            players: 4,
            extra_enemy_strength: 50,
            enemy_strength_per_player: 25,
        },
        player_damage_multiplier: 1.0,
    };
    let outcome2 = receive_damage(&damage, None, &mut coop, &ctx);
    assert_eq!(outcome2.scaled_amount, 19.0);
    assert_eq!(
        (coop.health, coop.armor, outcome2.died),
        (93.0, 38.0, false),
        "much less lost than solo"
    );
}

#[test]
fn vector_c_armour_exhausted_spills_onto_health() {
    let mut target = Fake::puppet(100.0, 10.0, Alignment::Good);
    let damage = hit(50.0, DamageType::Explosion);
    let outcome = receive_damage(
        &damage,
        None,
        &mut target,
        &ReceiveContext::single_player(1.0),
    );
    assert_eq!(
        (target.health, target.armor, outcome.died),
        (60.0, 0.0, false)
    );
    assert_eq!(
        (100.0 - target.health) + (10.0 - target.armor),
        50.0,
        "health+armour lost equals D exactly"
    );
}

#[test]
fn vector_d_the_sniper_multiplier_applies_after_the_floor_and_is_floored_again() {
    let mut target = Fake::puppet(100.0, 0.0, Alignment::Good);
    target.sniper_multiplier = 0.5;
    let damage = hit(75.0, DamageType::SniperBullet);
    let outcome = receive_damage(
        &damage,
        None,
        &mut target,
        &ReceiveContext::single_player(1.0),
    );
    assert_eq!(outcome.scaled_amount, 37.0, "floor(75 x 0.5)");
    assert_eq!(
        (target.health, target.armor),
        (63.0, 0.0),
        "health loses the full 37"
    );
}

#[test]
fn vector_e_the_kill_sentinel_bypasses_every_multiplier_and_the_split() {
    let mut target = Fake::puppet(200.0, 200.0, Alignment::Evil);
    let ctx = ReceiveContext {
        deathmatch: false,
        enemies_can_fight_each_other: true,
        coop_enemy_strength: CoopEnemyStrength {
            players: 4,
            extra_enemy_strength: 50,
            enemy_strength_per_player: 25,
        },
        player_damage_multiplier: 1.0,
    };
    let damage = hit(KILL_SENTINEL, DamageType::Abyss);
    let outcome = receive_damage(&damage, Some(Alignment::Evil), &mut target, &ctx);
    assert_eq!(
        (target.health, target.armor, outcome.died),
        (0.0, 200.0, true)
    );
}

#[test]
fn vector_f_a_negative_amount_heals_through_the_setter_alone() {
    let mut target = Fake::puppet(50.0, 20.0, Alignment::Good);
    let damage = hit(-10.0, DamageType::Unset);
    let outcome = receive_damage(
        &damage,
        None,
        &mut target,
        &ReceiveContext::single_player(1.0),
    );
    assert_eq!(
        (target.health, target.armor, outcome.died),
        (60.0, 20.0, false),
        "armour's setter is never called for a negative amount"
    );
}

// ---- invariant 4: an already-dead target ---------------------------------------------------

#[test]
fn a_target_already_dead_when_the_call_began_takes_no_further_change_or_knockback() {
    let mut target = Fake {
        alive: false,
        ..Fake::puppet(0.0, 0.0, Alignment::Evil)
    };
    let damage = Damage {
        amount: 999.0,
        damage_type: DamageType::Bullet,
        dealer: Dealer::World,
        direction: Vec3::X,
        point: Vec3::ZERO,
    };
    let outcome = receive_damage(
        &damage,
        None,
        &mut target,
        &ReceiveContext::single_player(1.0),
    );
    assert!(!outcome.died);
    assert_eq!(outcome.knockback, None);
    assert_eq!((target.health, target.armor), (0.0, 0.0));
}

// ---- knockback (`ApplyDamageImpact`) -------------------------------------------------------

#[test]
fn knockback_is_none_for_every_exempt_damage_type() {
    for t in [
        DamageType::Killer,
        DamageType::Falling,
        DamageType::Heat,
        DamageType::Cold,
    ] {
        assert!(is_impact_exempt(t), "{t:?}");
        let mut target = Fake::puppet(1000.0, 0.0, Alignment::Good);
        let damage = Damage {
            amount: 50.0,
            damage_type: t,
            dealer: Dealer::World,
            direction: Vec3::X,
            point: Vec3::ZERO,
        };
        let outcome = receive_damage(
            &damage,
            None,
            &mut target,
            &ReceiveContext::single_player(1.0),
        );
        assert_eq!(outcome.knockback, None, "{t:?} is exempt");
    }
}

#[test]
fn knockback_pushes_along_the_hit_s_own_direction_for_a_non_exempt_type() {
    for t in [
        DamageType::Bullet,
        DamageType::Explosion,
        DamageType::Cutting,
    ] {
        assert!(!is_impact_exempt(t), "{t:?}");
        let mut target = Fake::puppet(10_000.0, 0.0, Alignment::Good);
        let damage = Damage {
            amount: 50.0,
            damage_type: t,
            dealer: Dealer::World,
            direction: Vec3::X,
            point: Vec3::ZERO,
        };
        let outcome = receive_damage(
            &damage,
            None,
            &mut target,
            &ReceiveContext::single_player(1.0),
        );
        let kb = outcome
            .knockback
            .unwrap_or_else(|| panic!("{t:?} should push"));
        assert!(kb.x > 0.0, "{t:?}: {kb:?}");
        assert_eq!((kb.y, kb.z), (0.0, 0.0));
    }
}

#[test]
fn knockback_is_none_with_a_zero_direction_or_in_a_deathmatch_type_session() {
    let mut no_direction = Fake::puppet(1000.0, 0.0, Alignment::Good);
    let damage_no_dir = hit(50.0, DamageType::Bullet);
    let outcome = receive_damage(
        &damage_no_dir,
        None,
        &mut no_direction,
        &ReceiveContext::single_player(1.0),
    );
    assert_eq!(outcome.knockback, None, "zero direction");

    let mut deathmatch_target = Fake::puppet(1000.0, 0.0, Alignment::Good);
    let mut ctx = ReceiveContext::single_player(1.0);
    ctx.deathmatch = true;
    let damage = Damage {
        amount: 50.0,
        damage_type: DamageType::Bullet,
        dealer: Dealer::World,
        direction: Vec3::X,
        point: Vec3::ZERO,
    };
    let outcome2 = receive_damage(&damage, None, &mut deathmatch_target, &ctx);
    assert_eq!(
        outcome2.knockback, None,
        "deathmatch skips the knockback step entirely"
    );
}

// ---- the enemy-vs-enemy gate ----------------------------------------------------------------

#[test]
fn enemy_vs_enemy_only_multiplies_when_both_sides_are_evil_and_the_toggle_is_on() {
    let damage = Damage {
        amount: 10.0,
        damage_type: DamageType::Blunt,
        dealer: Dealer::Puppet(TargetId(3)),
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    };
    let ctx_on = ReceiveContext {
        deathmatch: false,
        enemies_can_fight_each_other: true,
        coop_enemy_strength: CoopEnemyStrength::SOLO,
        player_damage_multiplier: 1.0,
    };

    let mut both_evil = Fake::puppet(1000.0, 0.0, Alignment::Evil);
    let outcome = receive_damage(&damage, Some(Alignment::Evil), &mut both_evil, &ctx_on);
    assert_eq!(
        outcome.scaled_amount, 60.0,
        "10 x 6, then x1.0 co-op (solo)"
    );

    let mut toggle_off = Fake::puppet(1000.0, 0.0, Alignment::Evil);
    let outcome2 = receive_damage(
        &damage,
        Some(Alignment::Evil),
        &mut toggle_off,
        &ReceiveContext::single_player(1.0),
    );
    assert_eq!(outcome2.scaled_amount, 10.0, "toggle off: no multiplier");

    let mut dealer_not_evil = Fake::puppet(1000.0, 0.0, Alignment::Evil);
    let outcome3 = receive_damage(
        &damage,
        Some(Alignment::Good),
        &mut dealer_not_evil,
        &ctx_on,
    );
    assert_eq!(
        outcome3.scaled_amount, 10.0,
        "a non-evil dealer never triggers it"
    );
}

// ---- `GetReceiveDamageMultiplier`'s own worked examples ------------------------------------

#[test]
fn coop_enemy_strength_matches_puppet_entity_classes_md_s_own_worked_examples() {
    assert_eq!(CoopEnemyStrength::SOLO.multiplier(), 1.0);
    let three_players = CoopEnemyStrength {
        players: 3,
        extra_enemy_strength: 50,
        enemy_strength_per_player: 25,
    };
    assert!((three_players.multiplier() - 0.4444).abs() < 1e-3);
    let two_players = CoopEnemyStrength {
        players: 2,
        extra_enemy_strength: 0,
        enemy_strength_per_player: 100,
    };
    assert_eq!(two_players.multiplier(), 0.5);
}

#[test]
fn a_positive_result_is_floored_to_a_minimum_of_one_never_zero() {
    // Tourist (x0.2) on a raw hit of 2: 2 x 0.2 = 0.4, floored down to 0, raised to the minimum
    // of 1 — "never zero" (`docs/re/puppet-damage.md` section 1 step 1).
    let mut player = Fake::player(100.0, 0.0);
    let outcome = receive_damage(
        &hit(2.0, DamageType::Bullet),
        None,
        &mut player,
        &ReceiveContext::single_player(0.2),
    );
    assert_eq!(outcome.scaled_amount, 1.0);
}

// ---- determinism ----------------------------------------------------------------------------

#[test]
fn receive_damage_is_deterministic() {
    let run = || {
        let mut target = Fake::puppet(100.0, 50.0, Alignment::Evil);
        let ctx = ReceiveContext {
            deathmatch: false,
            enemies_can_fight_each_other: true,
            coop_enemy_strength: CoopEnemyStrength {
                players: 4,
                extra_enemy_strength: 50,
                enemy_strength_per_player: 25,
            },
            player_damage_multiplier: 1.0,
        };
        let mut trace = Vec::new();
        for amount in [10.0, 25.0, -5.0, 999.0] {
            let damage = Damage {
                amount,
                damage_type: DamageType::Bullet,
                dealer: Dealer::Puppet(TargetId(1)),
                direction: Vec3::X,
                point: Vec3::ZERO,
            };
            let outcome = receive_damage(&damage, Some(Alignment::Evil), &mut target, &ctx);
            trace.push((target.health, target.armor, outcome.died, outcome.knockback));
        }
        trace
    };
    assert_eq!(run(), run());
}

// ---- kill credit ------------------------------------------------------------------------

#[test]
fn a_fatal_hit_s_own_dealer_is_what_a_caller_turns_into_kill_credit() {
    let mut target = Fake::puppet(10.0, 0.0, Alignment::Evil);
    let dealer = Dealer::Puppet(TargetId(99));
    let damage = Damage {
        amount: 999.0,
        damage_type: DamageType::Bullet,
        dealer,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    };
    let outcome = receive_damage(
        &damage,
        Some(Alignment::Good),
        &mut target,
        &ReceiveContext::single_player(1.0),
    );
    assert!(outcome.died);
    // `receive_damage` only signals `died`; the caller (which already knows the victim's own
    // `TargetId`, unlike this pipeline, module docs) builds the credit itself.
    let credit = KillCredit {
        victim: TargetId(5),
        dealer: damage.dealer,
        damage_type: damage.damage_type,
    };
    assert_eq!(credit.dealer, Dealer::Puppet(TargetId(99)));
}

#[test]
fn the_player_s_difficulty_multiplier_scales_only_a_positive_amount() {
    // Tourist (x0.2): a 50-point hit becomes 10 (armour 7, health 3); a hit of 2 still costs 1.
    let tourist = ReceiveContext::single_player(0.2);
    let mut player = Fake::player(100.0, 50.0);
    let outcome = receive_damage(&hit(50.0, DamageType::Bullet), None, &mut player, &tourist);
    assert_eq!(outcome.scaled_amount, 10.0);
    let outcome = receive_damage(&hit(2.0, DamageType::Bullet), None, &mut player, &tourist);
    assert_eq!(outcome.scaled_amount, 1.0);
    // Serious (x2): 50 becomes 100.
    let mut player = Fake::player(100.0, 0.0);
    let serious = ReceiveContext::single_player(2.0);
    let outcome = receive_damage(&hit(50.0, DamageType::Bullet), None, &mut player, &serious);
    assert_eq!((outcome.scaled_amount, outcome.died), (100.0, true));
    // A heal is not cut by the multiplier, and a zero hit stays zero (T09-031b).
    let mut player = Fake::player(50.0, 0.0);
    let outcome = receive_damage(&hit(-10.0, DamageType::Unset), None, &mut player, &tourist);
    assert_eq!((outcome.scaled_amount, player.health), (-10.0, 60.0));
    let outcome = receive_damage(&hit(0.0, DamageType::Bullet), None, &mut player, &tourist);
    assert_eq!((outcome.scaled_amount, player.health), (0.0, 60.0));
}

fn own_blast(dealer: Dealer, damage_type: DamageType) -> Damage {
    Damage {
        amount: 30.0,
        damage_type,
        dealer,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    }
}

#[test]
fn only_tourist_and_easy_wave_off_the_players_own_explosion() {
    use crate::difficulty::Difficulty;
    let me = TargetId(0);
    let own = own_blast(Dealer::Puppet(me), DamageType::Explosion);
    for (level, waved) in [
        (Difficulty::Tourist, true),
        (Difficulty::Easy, true),
        (Difficulty::Normal, false),
        (Difficulty::Hard, false),
        (Difficulty::Serious, false),
    ] {
        assert_eq!(waves_off_own_blast(level, &own, me), waved, "{level}");
    }
}

#[test]
fn a_hit_that_is_not_his_own_explosion_is_never_waved_off() {
    use crate::difficulty::Difficulty;
    let me = TargetId(0);
    let level = Difficulty::Tourist;
    // Another dealer's blast, the world's, and his own hit of another type all count.
    assert!(!waves_off_own_blast(
        level,
        &own_blast(Dealer::Puppet(TargetId(7)), DamageType::Explosion),
        me
    ));
    assert!(!waves_off_own_blast(
        level,
        &own_blast(Dealer::World, DamageType::Explosion),
        me
    ));
    assert!(!waves_off_own_blast(
        level,
        &own_blast(Dealer::Puppet(me), DamageType::Bullet),
        me
    ));
}

#[test]
fn rocket_jumping_throws_only_a_player_who_looks_down() {
    assert_eq!(rocket_jump_push(-0.5, 80.0, Vec3::Y), Vec3::ZERO);
    assert_eq!(rocket_jump_push(-1.2, 0.0, Vec3::Y), Vec3::ZERO);
    // 80 points at his feet: 1,200 of impulse, three quarters of it over 100 kg.
    let push = rocket_jump_push(-1.2, 80.0, Vec3::Y);
    assert!((push - Vec3::Y * 9.0).length() < 1.0e-4, "{push}");
}

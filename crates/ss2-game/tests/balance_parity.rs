//! Data-gated (skips without `SS2_DATA_DIR`): roadmap T09-030, the balance table. For every player
//! weapon and for the enemies of `1_1_jungle`, `1_2_ApproachingVillage`, `1_3_village`,
//! `1_4_approachingcity`, `5_2_seasidetownapproaching`, `2_1_swamp`, `2_2_deserted_base`,
//! `2_3_branchester`, `1_5_city_suburbs`, `1_6_inside_temple`, `1_7_city_metropolis`, `1_8_bossarena`,
//! `2_4_woodstock`, `2_5_land_of_giants`, `2_6_bossarena`, `4_1_wasteland`, `4_2_canyon`, `4_3_bone_yard` and
//! `4_4_bossarena`, the five levels of chapter 3 (`3_1_chifang_suburbs` to `3_5_bossarena`),
//! `5_1_village`, `5_3_town_city`, `5_4_town_sewers`, `5_5_town_garden`, `5_6_skyislands` and
//! `5_7_bossarena`, the five of chapter 6 (`6_1_compound` to `6_5_bossarena`) and the seven of
//! chapter 7 (`7_1_city_part_i` to `7_7_mental`), the numbers OUR data
//! and code give (damage per shot, rate of fire, projectile speed, enemy health, walk and run
//! speed, time to kill) are set against the numbers the original's own files hold.
//!
//! The expected side is not read through this crate's loaders: it is the table of constants below,
//! read from the retail files with the independent Python readers of `tools/re/` (the same reading
//! that `docs/re/weapon-runtime-behaviour.md`, `docs/re/enemies-tables.md` and
//! `docs/re/enemy-runtime-tables.md` print), so a loader that reads the wrong member, or code that
//! applies a value wrongly, shows up as a difference. The time to kill is computed from the
//! expected numbers by plain arithmetic and from ours by the real damage pipeline (a puppet's
//! `receive_damage`, `apply_explosion`).
//!
//! `cargo test -p ss2-game --test balance_parity -- --nocapture` prints the tables.

use ss2_core::math::{Quat, Vec3};
use ss2_format_cb::Medium;
use ss2_game::ai::AiProfile;
use ss2_game::brain;
use ss2_game::difficulty::{CoopScaling, Difficulty, DifficultyTable, Effective};
use ss2_game::entities::{GameplayWorld, PuppetRuntime};
use ss2_game::hitscan::ScatterLcg;
use ss2_game::hitscan_data::load_hitscan_for_weapon;
use ss2_game::play::PLAYER_TARGET;
use ss2_game::projectile::{
    DamageHit, DamageTarget, DirectHit, Explosion, ProjectileWorld, apply_explosion,
};
use ss2_game::weapon_data::load_weapon;
use ss2_game::weapon_fire::{Placement, fire_weapon};
use ss2_game::weapon_state::recoil_duration;
use ss2_physics::query::QueryWorld;
use ss2_sim::{Record, RecordValue, Transform};
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;

const DB: &str = "Content/SeriousSam2/Databases";

/// One player weapon as the original's files give it (single player, power 0 unless said).
struct WeaponOracle {
    index: u16,
    name: &'static str,
    /// Seconds between two shots (the recoil duration); `None` where the file's own number is 0,
    /// that is, the length of the recoil animation (the sniper).
    period: Option<f32>,
    /// Pellets of a hitscan shot; 0 for a projectile weapon.
    pellets: u32,
    /// A hitscan pellet's damage, or a projectile's direct damage at fire power 0.
    damage: f32,
    /// A projectile's range damage at fire power 0.
    area: f32,
    /// The launch speed at charge 0 (`None` for hitscan).
    speed: Option<f32>,
    /// The launch speed at full charge, for the weapons that charge or have two powers.
    speed_full: Option<f32>,
    /// Ammunition spent per shot.
    cost: u32,
}

#[allow(clippy::too_many_arguments)]
const fn weapon(
    index: u16,
    name: &'static str,
    period: Option<f32>,
    pellets: u32,
    damage: f32,
    area: f32,
    speed: Option<f32>,
    speed_full: Option<f32>,
    cost: u32,
) -> WeaponOracle {
    WeaponOracle {
        index,
        name,
        period,
        pellets,
        damage,
        area,
        speed,
        speed_full,
        cost,
    }
}

const WEAPONS: &[WeaponOracle] = &[
    // The zap gun: power 0 or 1 by the charge, recoil 0.25 / 0.5 s, launch speed 40 / 25.
    weapon(
        1,
        "zap gun",
        Some(0.25),
        0,
        14.0,
        0.0,
        Some(40.0),
        Some(25.0),
        0,
    ),
    weapon(2, "auto shotgun", Some(1.0), 7, 12.0, 0.0, None, None, 1),
    weapon(3, "double shotgun", Some(1.3), 14, 12.0, 0.0, None, None, 2),
    weapon(4, "Uzi", Some(0.12), 1, 10.0, 0.0, None, None, 1),
    weapon(5, "minigun", Some(0.035), 1, 10.0, 0.0, None, None, 1),
    weapon(
        6,
        "rocket launcher",
        Some(0.6),
        0,
        50.0,
        80.0,
        Some(60.0),
        None,
        1,
    ),
    // Charges 0.5 s; the launch speed runs from 10 (a tap) to 130 (full charge).
    weapon(
        7,
        "grenade launcher",
        Some(0.2),
        0,
        35.0,
        100.0,
        Some(10.0),
        Some(130.0),
        1,
    ),
    weapon(
        8,
        "plasma rifle",
        Some(0.15),
        0,
        35.0,
        0.0,
        Some(100.0),
        None,
        1,
    ),
    weapon(
        9,
        "Klodovik gun",
        Some(1.0),
        0,
        600.0,
        100.0,
        Some(25.0),
        None,
        1,
    ),
    // Charges 1.25 s; recoil 0.5 / 0.75 s; launch speed 40 to 140; direct 600 / 700.
    weapon(
        10,
        "cannon",
        Some(0.5),
        0,
        600.0,
        100.0,
        Some(40.0),
        Some(140.0),
        1,
    ),
    weapon(12, "Colt", Some(0.5), 1, 10.0, 0.0, None, None, 0),
    weapon(13, "sniper", None, 1, 75.0, 0.0, None, None, 1),
    weapon(16, "flamer", Some(0.1), 0, 6.0, 0.0, Some(30.0), None, 1),
];

/// One band of a character's `Default` state: where it ends, and the speed factor of its velocity
/// adjuster (every mover of these characters has a factor of 1; a band with no mover is walked
/// towards the foe). [`STILL`] where the band's mover keeps the character still (`DontMove`) or has
/// no mover: the file gives no speed to set against.
type Band = (f32, f32);

/// The factor of a band that has no speed to check.
const STILL: f32 = -1.0;

/// One melee attack by its id: damage and radius.
type Melee = (&'static str, f32, f32);

/// One shooting process by its id: the waits before, for the aim and after, then the speed and the
/// direct damage (power 0) of the projectile its blast launches.
type Shoot = (&'static str, f32, f32, f32, f32, f32);

struct EnemyOracle {
    stem: &'static str,
    /// The behavior file's stem (`Behaviors/Enemies/<behavior>.cb`); the stem unless the file shares
    /// its puppet with another behavior.
    behavior: &'static str,
    health: f32,
    /// Speed range of the land environment: members `.3` (least) and `.4` (most); the character
    /// takes `least + r * (most - least)` for a random `r` in 0..1.
    speed: (f32, f32),
    bands: &'static [Band],
    melee: &'static [Melee],
    shoot: &'static [Shoot],
    /// `la_slInflictedDamage` of the leaps by id.
    leaps: &'static [(&'static str, f32)],
    /// `rof_fSpeedMultiplier` of the run-overs by id.
    run_overs: &'static [(&'static str, f32)],
    /// The shooting processes that fire bullets, by id: the waits before, for the aim and after,
    /// the bullets of a blast and the damage of each.
    bullets: &'static [Fire],
}

/// One shooting process that fires bullets by its id: the waits before, for the aim and after, the
/// bullets of its first blast and the damage of one bullet.
type Fire = (&'static str, f32, f32, f32, u32, f32);

const ENEMIES: &[EnemyOracle] = &[
    EnemyOracle {
        stem: "Barbarian",
        behavior: "Barbarian",
        health: 380.0,
        speed: (3.0, 3.0),
        bands: &[
            (6.0, 1.0),
            (10.0, 1.25),
            (40.0, 1.0),
            (100.0, 1.0),
            (600.0, 1.25),
        ],
        melee: &[("AxeKick", 20.0, 6.0)],
        shoot: &[("ThrowAxe", 0.0, 0.0, 0.25, 75.0, 20.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Lizard",
        behavior: "Lizard",
        health: 60.0,
        speed: (7.25, 7.25),
        bands: &[(3.0, 1.0), (8.0, 1.0), (40.0, 1.0), (200.0, 1.0)],
        melee: &[("Melee", 15.0, 2.0)],
        shoot: &[],
        leaps: &[("JumpAttack", 15.0)],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Neanderthal",
        behavior: "Neanderthal",
        health: 96.0,
        speed: (5.0, 5.0),
        bands: &[(3.0, 1.0), (20.0, 1.0), (500.0, 1.25)],
        melee: &[("Melee", 20.0, 3.0)],
        shoot: &[],
        leaps: &[("RunningKick", 30.0)],
        run_overs: &[("RunOverFoe", 1.3)],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Neanderthal_NoShield",
        behavior: "Neanderthal_NoShield",
        health: 96.0,
        speed: (5.0, 5.0),
        bands: &[(3.0, 1.0), (14.0, 1.0), (500.0, 1.25)],
        melee: &[("Melee", 20.0, 3.0)],
        shoot: &[],
        leaps: &[("Leap", 30.0)],
        run_overs: &[("RunOverFoe", 2.0)],
        bullets: &[],
    },
    EnemyOracle {
        stem: "SciFi_Commander",
        behavior: "SciFi_Commander",
        health: 70.0,
        speed: (6.5, 6.5),
        bands: &[
            (2.0, 1.0),
            (8.0, 1.0),
            (20.0, 0.7),
            (65.0, 1.0),
            (300.0, 1.25),
        ],
        melee: &[("Kick", 20.0, 3.0)],
        shoot: &[
            ("Shoot", 0.0001, 0.3, 0.0, 25.0, 10.0),
            ("Bomb", 0.5, 0.0, 0.5, 30.0, 10.0),
        ],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "SciFi_Destroyer",
        behavior: "SciFi_Destroyer",
        health: 35.0,
        speed: (6.0, 6.0),
        bands: &[
            (2.0, 1.0),
            (15.0, 1.0),
            (22.0, 0.5),
            (70.0, 1.0),
            (500.0, 1.2),
        ],
        melee: &[("Kick", 20.0, 3.0)],
        shoot: &[("Shoot", 0.0, 0.8, 0.2, 20.0, 10.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "SciFi_Grunt",
        behavior: "SciFi_Grunt",
        health: 19.0,
        speed: (6.0, 6.0),
        bands: &[
            (2.0, 1.0),
            (10.0, 1.0),
            (18.0, 0.5),
            (80.0, 1.0),
            (500.0, 1.2),
        ],
        melee: &[("Kick", 20.0, 3.0)],
        shoot: &[("Shoot", 0.0, 0.5, 0.1, 30.0, 10.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Albino",
        behavior: "Albino",
        health: 700.0,
        speed: (6.0, 6.0),
        bands: &[(8.0, 1.0), (16.0, 1.2), (60.0, 1.0), (500.0, 1.25)],
        melee: &[("Slap_LeftHand", 25.0, 8.0), ("Slap_RightHand", 25.0, 8.0)],
        shoot: &[("Shoot", 0.5, 0.0, 0.5, 40.0, 5.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Kamikaze",
        behavior: "Kamikaze",
        health: 15.0,
        speed: (7.0, 8.0),
        bands: &[(2.0, 1.0), (200.0, 1.0)],
        melee: &[],
        shoot: &[],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Rhino",
        behavior: "Rhino",
        health: 225.0,
        speed: (18.0, 22.0),
        bands: &[(6.0, 1.0), (15.0, 1.0), (700.0, 1.0)],
        melee: &[("Melee", 20.0, 5.0)],
        shoot: &[],
        leaps: &[],
        run_overs: &[("Kick", 1.0)],
        bullets: &[],
    },
    EnemyOracle {
        stem: "BullSoldier",
        behavior: "BullSoldier",
        health: 252.0,
        speed: (3.5, 3.5),
        bands: &[(2.0, 1.0), (16.0, 1.0), (125.0, 1.0), (700.0, 1.0)],
        melee: &[("HandKick", 25.0, 3.0)],
        shoot: &[("LaunchRockets", 0.0, 1.0, 0.5, 40.0, 20.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Tank",
        behavior: "Tank",
        health: 252.0,
        speed: (5.0, 5.0),
        bands: &[
            (4.0, 1.0),
            (20.0, 1.0),
            (35.0, 1.0),
            (90.0, 1.0),
            (700.0, 1.0),
        ],
        melee: &[("HandKick", 25.0, 4.0)],
        shoot: &[("TankRocket", 0.0, 1.0, 0.5, 80.0, 10.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Tank",
        behavior: "Tank_Fast",
        health: 252.0,
        speed: (5.0, 5.0),
        bands: &[
            (4.0, 1.0),
            (20.0, 1.5),
            (35.0, 1.5),
            (150.0, 1.5),
            (700.0, 1.0),
        ],
        melee: &[("HandKick", 25.0, 4.0)],
        shoot: &[("TankRocket", 0.0, 1.0, 0.5, 80.0, 10.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "SciFi_Gunner",
        behavior: "SciFi_Gunner",
        health: 40.0,
        speed: (6.0, 6.0),
        bands: &[
            (2.0, 1.0),
            (20.0, 1.0),
            (35.0, 0.5),
            (80.0, 1.0),
            (300.0, 1.2),
        ],
        melee: &[("Kick", 20.0, 3.0)],
        shoot: &[("Shoot", 0.0, 1.0, 0.5, 40.0, 5.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Spider_Big",
        behavior: "Spider_Big",
        health: 2500.0,
        speed: (6.0, 6.0),
        bands: &[(25.0, 1.0), (40.0, 1.0), (150.0, 1.0), (1000.0, 1.2)],
        melee: &[("Melee", 20.0, 18.0)],
        shoot: &[("Shoot", 0.25, 0.0, 0.75, 90.0, 10.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Centaur",
        behavior: "Centaur",
        health: 130.0,
        speed: (9.0, 9.0),
        bands: &[
            (3.0, 1.0),
            (15.0, 1.0),
            (40.0, 1.0),
            (100.0, 1.0),
            (600.0, 1.2),
        ],
        melee: &[("Melee", 20.0, 3.0)],
        shoot: &[("Shoot", 0.0, 0.0, 0.5, 30.0, 10.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Clown",
        behavior: "Clown",
        health: 61.0,
        speed: (8.0, 9.0),
        bands: &[(2.0, 1.0), (10.0, 1.1), (80.0, 1.0), (500.0, 1.25)],
        melee: &[],
        shoot: &[],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Footballer",
        behavior: "Footballer",
        health: 252.0,
        speed: (10.0, 10.0),
        bands: &[
            (3.0, 1.0),
            (14.0, 1.1),
            (40.0, 1.0),
            (80.0, 1.0),
            (700.0, 1.0),
        ],
        melee: &[("HandKick", 25.0, 4.0)],
        shoot: &[("ThrowBall", 0.0, 0.0, 0.0, 30.0, 20.0)],
        leaps: &[],
        run_overs: &[("RunOverFoe", 1.25)],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Tank_Monster",
        behavior: "Tank_Monster",
        health: 5000.0,
        speed: (5.0, 5.0),
        bands: &[(40.0, 1.0), (50.0, 1.0), (500.0, 1.0), (1000.0, 1.0)],
        melee: &[("HandKick", 100.0, 20.0)],
        shoot: &[("TankRocket", 0.0, 1.0, 0.5, 45.0, 50.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Tmech",
        behavior: "Tmech",
        health: 700.0,
        speed: (9.0, 9.0),
        bands: &[(25.0, 1.0), (150.0, 1.0), (1000.0, 1.0)],
        melee: &[],
        shoot: &[("Shoot", 0.0, 1.0, 0.5, 60.0, 20.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    // The first enemies of chapter 2 (`2_1_swamp`, `2_2_deserted_base`, `2_3_branchester`).
    EnemyOracle {
        stem: "Witch",
        behavior: "Witch",
        health: 140.0,
        speed: (6.0, 6.0),
        bands: &[
            (2.0, 1.0),
            (20.0, 1.0),
            (25.0, 0.5),
            (70.0, 1.0),
            (500.0, 1.2),
        ],
        melee: &[("Melee", 15.0, 2.0)],
        shoot: &[("Shoot", 0.5, 0.0, 0.5, 12.0, 10.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    // The zombie soldier stands still to fight: its first band has no mover, its second keeps
    // still, and it fires a one-bullet minigun burst of 2.
    EnemyOracle {
        stem: "ZombieSoldier",
        behavior: "ZombieSoldier",
        health: 130.0,
        speed: (2.5, 2.5),
        bands: &[(5.0, STILL), (20.0, STILL), (80.0, 1.0), (500.0, 1.0)],
        melee: &[("Melee", 20.0, 3.0)],
        shoot: &[],
        leaps: &[],
        run_overs: &[],
        bullets: &[("Minigun", 0.0, 0.5, 0.0, 1, 2.0)],
    },
    EnemyOracle {
        stem: "Cerberus",
        behavior: "Cerberus",
        health: 125.0,
        speed: (12.0, 12.0),
        bands: &[(3.5, STILL), (10.0, STILL), (40.0, 1.0), (500.0, 1.0)],
        melee: &[("Melee", 15.0, 4.0)],
        shoot: &[],
        leaps: &[("JumpAttack", 20.0)],
        run_overs: &[("JumpAttack", 1.1)],
        bullets: &[],
    },
    // The guards: a grunt and a gunner with the `SciFi_Guard` behavior, which keeps them where
    // they stand.
    EnemyOracle {
        stem: "SciFi_Grunt",
        behavior: "SciFi_Guard",
        health: 19.0,
        speed: (6.0, 6.0),
        bands: &[(50.0, STILL), (100.0, STILL)],
        melee: &[("Kick", 20.0, 3.0)],
        shoot: &[("Shoot", 0.0, 0.5, 0.1, 30.0, 10.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "SciFi_Gunner",
        behavior: "SciFi_Guard",
        health: 40.0,
        speed: (6.0, 6.0),
        bands: &[(50.0, STILL), (100.0, STILL)],
        melee: &[("Kick", 20.0, 3.0)],
        shoot: &[("Shoot", 0.0, 1.0, 0.5, 40.0, 5.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "SciFi_JetPack",
        behavior: "SciFi_JetPack",
        health: 80.0,
        // The jet-pack soldier flies (`MA_FLY`): it moves by the air record of its file, 5 m/s,
        // not the land record's 8, and its `Default` state has no land band.
        speed: (5.0, 5.0),
        bands: &[],
        melee: &[],
        shoot: &[("Shoot", 0.0001, 0.3, 0.0, 25.0, 10.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Fido",
        behavior: "Fido",
        health: 20.0,
        speed: (10.0, 10.0),
        bands: &[(2.0, STILL), (12.0, STILL), (40.0, 1.0), (300.0, 1.0)],
        melee: &[("Melee", 15.0, 2.0)],
        shoot: &[],
        leaps: &[("JumpAttack", 15.0)],
        run_overs: &[("JumpAttack", 1.25)],
        bullets: &[],
    },
    EnemyOracle {
        stem: "HellChick",
        behavior: "HellChick",
        health: 60.0,
        speed: (5.0, 5.0),
        bands: &[
            (4.0, 1.0),
            (10.0, 1.0),
            (18.0, 0.5),
            (80.0, 1.0),
            (300.0, 1.2),
        ],
        melee: &[("Melee", 10.0, 4.0)],
        shoot: &[
            ("Shoot", -1.0, 4.7, 0.0, 25.0, 10.0),
            ("Shoot_Riding", 0.5, 0.0, 0.5, 25.0, 10.0),
        ],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Neanderthal_Gigant",
        behavior: "Neanderthal_Gigant",
        health: 630.0,
        speed: (7.0, 7.0),
        bands: &[(8.0, STILL), (700.0, 1.0)],
        melee: &[("Kick", 40.0, 6.0)],
        shoot: &[],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Neanderthal_Gigant_KwongoArena",
        behavior: "Neanderthal_Gigant",
        health: 630.0,
        speed: (7.0, 7.0),
        bands: &[(8.0, STILL), (700.0, 1.0)],
        melee: &[("Kick", 40.0, 6.0)],
        shoot: &[],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "ZombieAgent",
        behavior: "ZombieAgent",
        health: 55.0,
        speed: (2.5, 2.5),
        bands: &[(2.0, STILL), (10.0, 1.0), (40.0, 1.0), (120.0, 1.0)],
        melee: &[("Kick", 20.0, 3.0)],
        shoot: &[],
        leaps: &[],
        run_overs: &[],
        bullets: &[("Shotgun", 0.0001, 1.0, 0.3, 6, 4.0)],
    },
    EnemyOracle {
        stem: "ZombieAgent_Big",
        behavior: "ZombieAgent",
        health: 200.0,
        speed: (3.5, 3.5),
        bands: &[(2.0, STILL), (10.0, 1.0), (40.0, 1.0), (120.0, 1.0)],
        melee: &[("Kick", 20.0, 3.0)],
        shoot: &[],
        leaps: &[],
        run_overs: &[],
        bullets: &[("Shotgun", 0.0001, 1.0, 0.3, 6, 4.0)],
    },
    // The first enemies met in `2_4_woodstock` and `2_5_land_of_giants`: the guard destroyer, the
    // small spider and the general's tank.
    EnemyOracle {
        stem: "SciFi_Destroyer",
        behavior: "SciFi_Guard",
        health: 35.0,
        speed: (6.0, 6.0),
        bands: &[(50.0, STILL), (100.0, STILL)],
        melee: &[("Kick", 20.0, 3.0)],
        shoot: &[("Shoot", 0.0, 0.8, 0.2, 20.0, 10.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Spider",
        behavior: "Spider",
        health: 70.0,
        speed: (8.0, 8.0),
        bands: &[(3.0, STILL), (25.0, 1.0), (70.0, 1.0), (600.0, 1.0)],
        melee: &[("Melee", 15.0, 3.0)],
        shoot: &[("Shoot", 0.0, 0.0, 0.0, 50.0, 10.0)],
        leaps: &[("Leap", 15.0)],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Tank_General",
        behavior: "Tank_General",
        health: 2000.0,
        speed: (5.0, 5.0),
        bands: &[(8.0, STILL), (30.0, 1.0), (500.0, 1.0), (1000.0, 1.0)],
        melee: &[("HandKick", 25.0, 4.0)],
        shoot: &[("TankRocket", 0.0, 1.0, 0.5, 45.0, 50.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    // The cast first met in chapter 4 (`4_1_wasteland`, `4_2_canyon`, `4_3_bone_yard`): the Kleer
    // and its flier, the bone snakes and the scorpions.
    EnemyOracle {
        stem: "Kleer",
        behavior: "Kleer",
        health: 96.0,
        speed: (8.5, 9.5),
        bands: &[
            (3.0, 1.0),
            (6.0, 1.0),
            (25.0, 1.0),
            (70.0, 1.0),
            (500.0, 1.0),
        ],
        melee: &[("Slash", 15.0, 3.0)],
        shoot: &[("Chainballs", 0.0, 0.0, 0.0, 30.0, 10.0)],
        leaps: &[("Jump", 20.0)],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Kleer_Flying",
        behavior: "Kleer_Flying",
        health: 100.0,
        speed: (7.0, 7.0),
        bands: &[],
        melee: &[],
        shoot: &[("Shoot", 0.7, 0.0, 0.0, 60.0, 10.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    // The flier first met in chapter 5 (`5_5_town_garden`, `5_6_skyislands`): it drops eggs. Its
    // bands are air bands; `the_cast_of_chapter_five_matches_the_originals_numbers` reads them.
    EnemyOracle {
        stem: "Harpy",
        behavior: "Harpy",
        health: 70.0,
        speed: (9.0, 9.0),
        bands: &[],
        melee: &[("Melee", 15.0, 3.0)],
        shoot: &[("Shoot", 0.7, 0.0, 0.0, 30.0, 10.0)],
        leaps: &[],
        run_overs: &[("RunOverFoe", 1.5)],
        bullets: &[],
    },
    EnemyOracle {
        stem: "BoneSnake",
        behavior: "BoneSnake",
        health: 70.0,
        speed: (3.5, 3.5),
        bands: &[(4.0, 1.0), (16.0, 1.2), (40.0, 1.0), (500.0, 1.0)],
        melee: &[("Melee", 15.0, 3.0)],
        shoot: &[("Shoot", 0.5, 0.0, 0.5, 30.0, 10.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "BoneSnake_Big",
        behavior: "BoneSnake_Big",
        health: 800.0,
        speed: (5.0, 5.0),
        bands: &[(16.0, 1.0), (80.0, 1.0), (700.0, 1.0)],
        melee: &[("Melee", 15.0, 10.0)],
        shoot: &[("Shoot", 0.5, 0.0, 0.5, 25.0, 5.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Scorp",
        behavior: "Scorp",
        health: 125.0,
        speed: (8.0, 8.0),
        bands: &[
            (4.25, 1.0),
            (10.0, 1.4),
            (30.0, 0.5),
            (80.0, 1.0),
            (500.0, 1.2),
        ],
        melee: &[("Melee", 20.0, 4.0)],
        shoot: &[("Shoot", 0.5, 0.0, 0.5, 100.0, 5.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "Scorp_Big",
        behavior: "Scorp_Big",
        health: 600.0,
        speed: (8.0, 8.0),
        bands: &[(6.0, 1.0), (20.0, 1.0), (120.0, 1.0), (700.0, 1.2)],
        melee: &[("Melee", 20.0, 6.0)],
        shoot: &[("Shoot", 0.2, 0.0, 0.0, 100.0, 10.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "KungFuZombie",
        behavior: "KungFuZombie",
        health: 70.0,
        speed: (8.5, 9.5),
        bands: &[
            (3.0, 1.0),
            (6.0, 1.0),
            (22.0, 1.0),
            (70.0, 1.0),
            (500.0, 1.0),
        ],
        melee: &[("Melee", 15.0, 3.0)],
        // StarBlades: speed 50, direct damage 10.
        shoot: &[("Shoot", 0.0, 0.0, 0.0, 50.0, 10.0)],
        leaps: &[("Jump", 20.0), ("JumpMaiGeri", 20.0)],
        run_overs: &[],
        bullets: &[],
    },
    // The cast first met in chapter 6 (`6_2_military_base` to `6_4_alliance_headquarters`): the big
    // general's tank (the file of the general with a bigger size and score), the boiling-ball
    // spawner and the guard destroyer under the grunt's behavior.
    EnemyOracle {
        stem: "Tank_General_Big",
        behavior: "Tank_General",
        health: 2000.0,
        speed: (5.0, 5.0),
        bands: &[(8.0, STILL), (30.0, 1.0), (500.0, 1.0), (1000.0, 1.0)],
        melee: &[("HandKick", 25.0, 4.0)],
        shoot: &[("TankRocket", 0.0, 1.0, 0.5, 45.0, 50.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    // The spawner's hand kick has no record in its file, so only the shot is read: the boiling
    // ball, 40 m/s for 5.
    EnemyOracle {
        stem: "Spawner",
        behavior: "Spawner",
        health: 1000.0,
        speed: (6.0, 6.0),
        bands: &[(2.0, STILL), (20.0, 1.5), (125.0, 1.0), (750.0, 1.0)],
        melee: &[],
        shoot: &[("Shoot", 0.1, 0.5, 0.5, 40.0, 5.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
    EnemyOracle {
        stem: "SciFi_Destroyer",
        behavior: "SciFi_Grunt",
        health: 35.0,
        speed: (6.0, 6.0),
        bands: &[
            (2.0, 1.0),
            (10.0, 1.0),
            (18.0, 0.5),
            (80.0, 1.0),
            (500.0, 1.2),
        ],
        melee: &[("Kick", 20.0, 3.0)],
        shoot: &[("Shoot", 0.0, 0.8, 0.2, 20.0, 10.0)],
        leaps: &[],
        run_overs: &[],
        bullets: &[],
    },
];

/// The speed a character of `e` takes for a random number `r` of its spawn.
fn speed_at(e: &EnemyOracle, r: f32) -> f32 {
    e.speed.0 + r * (e.speed.1 - e.speed.0)
}

/// `mpp_fSniperDamageMultiplier` of the parameter files that differ from 1 (the other cast is 1).
const SNIPER_MULTIPLIER: &[(&str, f32)] = &[
    ("Albino", 0.75),
    ("Neanderthal_Gigant", 0.5),
    ("BullSoldier", 0.5),
    ("Tank", 0.5),
    ("Tank_General", 0.5),
    ("Scorp_Big", 0.5),
    ("Spawner", 0.25),
    ("Tank_General_Big", 0.5),
    ("Spider_Big", 0.25),
    ("Tank_Monster", 0.5),
    ("Tmech", 0.5),
];

/// The levels whose cast this is.
const LEVELS: [&str; 42] = [
    "1_1_jungle",
    "1_2_approachingvillage",
    "1_3_village",
    "1_4_approachingcity",
    "5_2_seasidetownapproaching",
    "2_1_swamp",
    "2_2_deserted_base",
    "2_3_branchester",
    "1_5_city_suburbs",
    "1_6_inside_temple",
    "1_7_city_metropolis",
    "1_8_bossarena",
    "2_4_woodstock",
    "2_5_land_of_giants",
    "2_6_bossarena",
    "4_1_wasteland",
    "4_2_canyon",
    "4_3_bone_yard",
    "4_4_bossarena",
    "3_1_chifang_suburbs",
    "3_2_chifang_city",
    "3_3_chaolin_chambers",
    "3_4_chans_palace",
    "3_5_bossarena",
    "5_1_village",
    "5_3_town_city",
    "5_4_town_sewers",
    "5_5_town_garden",
    "5_6_skyislands",
    "5_7_bossarena",
    "6_1_compound",
    "6_2_military_base",
    "6_3_snow_base",
    "6_4_alliance_headquarters",
    "6_5_bossarena",
    "7_1_city_part_i",
    "7_2_city_part_ii",
    "7_3_arenas_desertstadium",
    "7_4_arenas_junglestadium",
    "7_5_arenas_lavastadium",
    "7_6_city_part_iii",
    "7_7_mental",
];

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1.0e-3 * b.abs().max(1.0)
}

/// Collects the differences instead of stopping at the first.
#[derive(Default)]
struct Diffs(Vec<String>);

impl Diffs {
    fn check(&mut self, what: impl std::fmt::Display, ours: f32, original: f32) {
        if !near(ours, original) {
            self.0
                .push(format!("{what}: ours {ours}, original {original}"));
        }
    }

    fn finish(self) {
        assert!(
            self.0.is_empty(),
            "ours differs from the original in {} places:\n{}",
            self.0.len(),
            self.0.join("\n")
        );
    }
}

/// The damage one shot of weapon `w` does to a target at point-blank, by plain arithmetic from the
/// original's numbers: every pellet, or the direct hit plus the whole range damage (a projectile's
/// own explosion hits what it touched with both, `docs/re/weapon-runtime-behaviour.md` section 4).
fn expected_shot(w: &WeaponOracle) -> f32 {
    if w.pellets > 0 {
        w.pellets as f32 * w.damage
    } else {
        w.damage + w.area
    }
}

/// Our puppet of a kind, made as a spawner would make it.
fn puppet_of(
    world: &mut GameplayWorld,
    vfs: &dyn Vfs,
    behavior: &str,
    stem: &str,
    serial: u32,
) -> PuppetRuntime {
    puppet_in(world, vfs, "Enemies", "Enemies", behavior, stem, serial, 1)
}

/// Our puppet of a kind of `Puppets/<group>` with the behavior `Behaviors/<behavior_group>/<behavior>.cb`,
/// of the alignment `alignment` (0 good, 1 evil).
#[allow(clippy::too_many_arguments)]
fn puppet_in(
    world: &mut GameplayWorld,
    vfs: &dyn Vfs,
    group: &str,
    behavior_group: &str,
    behavior: &str,
    stem: &str,
    serial: u32,
    alignment: i64,
) -> PuppetRuntime {
    let params = format!("{DB}/Puppets/{group}/{stem}.ep");
    let behavior = format!("{DB}/Behaviors/{behavior_group}/{behavior}.cb");
    let id = 910_000 + serial;
    let record = Record {
        placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(i64::from(id)))
    .member(
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::File(params),
    )
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(1))
    .member(
        "SPuppetEntity",
        "en_baAlignment",
        RecordValue::Int(alignment),
    )
    .member(
        "SPuppetEntity",
        "en_pcbCharacterBehavior",
        RecordValue::File(behavior),
    );
    let report = world.spawn_records(&[record]);
    let entity = report.entities[0].1.expect("the puppet spawned");
    world.resolve_enemy_attacks(vfs, &AiProfile::default());
    world.puppet(entity).expect("the puppet").clone()
}

/// How many shots of `weapon` kill `target`, by the real damage pipeline.
fn shots_to_kill(vfs: &dyn Vfs, weapon: u16, target: &PuppetRuntime) -> u32 {
    let mut puppet = target.clone();
    let mut shots = 0;
    let hitscan = load_hitscan_for_weapon(vfs, weapon, false).ok();
    let projectile = ss2_game::projectile_data::load_projectile_for_weapon(vfs, weapon, false).ok();
    while puppet.alive && shots < 1000 {
        shots += 1;
        if let Some(class) = &hitscan {
            for _ in 0..class.pellets {
                puppet.receive_damage(DamageHit {
                    impulse: None,
                    amount: class.damage,
                    damage_type: class.damage_type,
                    dealer: PLAYER_TARGET,
                    direction: Vec3::ZERO,
                    point: puppet.position,
                });
            }
        } else if let Some(class) = &projectile {
            let explosion = Explosion {
                push: None,
                position: puppet.position + Vec3::new(0.0, 1.0, 0.0),
                owner: PLAYER_TARGET,
                direct_hit: Some(DirectHit {
                    target: puppet.target_id(),
                }),
                direct_damage: class.direct_damage.lerp(0.0),
                area_damage: class.area_damage.lerp(0.0),
                damage_hotspot: class.damage_hotspot.lerp(0.0),
                damage_falloff: class.damage_falloff.lerp(0.0),
                damage_type: class.damage_type,
                range_damage_owner_multiplier: class.range_damage_owner_multiplier,
                direct_damage_owner_multiplier: class.direct_damage_owner_multiplier,
                shooter: 0,
            };
            apply_explosion(&explosion, &QueryWorld::new(), &mut [&mut puppet]);
        } else {
            return 0;
        }
    }
    shots
}

#[test]
fn the_weapons_match_the_originals_numbers() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut diffs = Diffs::default();
    println!(
        "{:<17} {:>7} {:>7} {:>9} {:>6} {:>7} {:>7} {:>5}",
        "weapon", "period", "shots/s", "damage", "area", "speed", "full", "cost"
    );
    for w in WEAPONS {
        let name = w.name;
        let data = load_weapon(&vfs, w.index, false).unwrap();
        let period = recoil_duration(&data.timing, 0.0);
        match w.period {
            Some(p) => diffs.check(format!("{name} period"), period, p),
            None => assert!(period > 0.0, "{name}: the recoil animation has a length"),
        }
        diffs.check(
            format!("{name} ammo per shot"),
            data.ammo_cost as f32,
            w.cost as f32,
        );

        // Damage per shot, from our loaders.
        let (damage, area, pellets) = if w.pellets > 0 {
            let class = load_hitscan_for_weapon(&vfs, w.index, false).unwrap();
            (class.damage, 0.0, class.pellets)
        } else {
            let class = ss2_game::projectile_data::load_projectile_for_weapon(&vfs, w.index, false)
                .unwrap();
            (class.direct_damage.at_zero, class.area_damage.at_zero, 0)
        };
        diffs.check(format!("{name} damage"), damage, w.damage);
        diffs.check(format!("{name} range damage"), area, w.area);
        diffs.check(format!("{name} pellets"), pellets as f32, w.pellets as f32);

        // Speed, from the projectile a shot really launches.
        let (mut speed, mut full) = (f32::NAN, f32::NAN);
        if let Some(expected) = w.speed {
            let launch = |power: f32| -> f32 {
                let mut world = ProjectileWorld::new();
                let outcome = fire_weapon(
                    w.index,
                    power,
                    1,
                    Placement {
                        position: Vec3::ZERO,
                        orientation: Quat::IDENTITY,
                        velocity: Vec3::ZERO,
                    },
                    PLAYER_TARGET,
                    None,
                    1.0,
                    false,
                    &mut ScatterLcg::new(1),
                    &vfs,
                    &QueryWorld::new(),
                    &mut world,
                    &mut [],
                )
                .unwrap();
                world.velocity(outcome.spawned[0]).unwrap().length()
            };
            speed = launch(0.0);
            diffs.check(format!("{name} projectile speed"), speed, expected);
            if let Some(expected) = w.speed_full {
                full = launch(1.0);
                diffs.check(
                    format!("{name} projectile speed at full charge"),
                    full,
                    expected,
                );
            }
        }
        println!(
            "{:<17} {:>6.3}s {:>7.2} {:>9} {:>6} {:>7.1} {:>7.1} {:>5}",
            name,
            period,
            1.0 / period,
            if pellets > 0 {
                format!("{pellets}x{damage}")
            } else {
                format!("{damage}")
            },
            area,
            speed,
            full,
            data.ammo_cost
        );
    }
    diffs.finish();
}

#[test]
fn the_enemies_of_the_four_levels_match_the_originals_numbers() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();

    // The cast is what the two levels place and spawn: every kind below must really be there.
    let levels = discover_levels(&vfs).unwrap();
    let mut placed = std::collections::BTreeSet::new();
    for id in LEVELS {
        let info = levels
            .iter()
            .find(|l| l.id.eq_ignore_ascii_case(id))
            .expect("the level");
        let mut world = GameplayWorld::new();
        world.spawn_level(&vfs.read(&info.wld).unwrap()).unwrap();
        placed.extend(world.puppet_kinds().into_iter().map(|(p, _)| p));
    }
    let mut diffs = Diffs::default();
    // What the spawners of both levels really make, on Normal: every enemy of the cast has the
    // health and the speed of its file, whichever spawner made it.
    let mut made = 0;
    for id in LEVELS {
        let info = levels
            .iter()
            .find(|l| l.id.eq_ignore_ascii_case(id))
            .expect("the level");
        let mut world = GameplayWorld::new();
        world.spawn_level(&vfs.read(&info.wld).unwrap()).unwrap();
        let effective = Effective::new(
            DifficultyTable::PC.get(Difficulty::Normal),
            &CoopScaling::NONE,
            1,
        )
        .unwrap();
        world.set_spawn_effective(effective);
        let spawners: Vec<_> = world.spawner_ids().collect();
        for spawner in spawners {
            world.trigger_spawner_simple(spawner, &effective);
        }
        for _ in 0..100 {
            world.think_spawners(0.1);
        }
        world.resolve_enemy_attacks(&vfs, &AiProfile::default());
        for puppet in world.alive_puppets() {
            let Some(path) = puppet.params_path.as_deref() else {
                continue;
            };
            let Some(e) = ENEMIES
                .iter()
                .find(|e| path == format!("{DB}/Puppets/Enemies/{}.ep", e.stem))
            else {
                continue;
            };
            made += 1;
            let stem = e.stem;
            diffs.check(format!("{id}: a {stem}'s health"), puppet.health, e.health);
            diffs.check(
                format!("{id}: a {stem}'s max health"),
                puppet.max_health,
                e.health,
            );
            let speed = puppet.nominal_speed(0.5, f32::NAN);
            diffs.check(format!("{id}: a {stem}'s speed"), speed, speed_at(e, 0.5));
        }
    }
    assert!(made > 20, "the levels make their enemies ({made} checked)");
    for e in ENEMIES {
        let path = format!("{DB}/Puppets/Enemies/{}.ep", e.stem);
        if !placed.contains(&path) {
            diffs
                .0
                .push(format!("{} is not in the two levels any more", e.stem));
        }
    }

    let mut world = GameplayWorld::new();
    println!(
        "{:<21} {:>6} {:>6}  shots to kill (ours/original) and seconds, per weapon",
        "enemy", "health", "speed"
    );
    for (serial, e) in ENEMIES.iter().enumerate() {
        let puppet = puppet_of(&mut world, &vfs, e.behavior, e.stem, serial as u32);
        let stem = e.stem;
        diffs.check(format!("{stem} health"), puppet.health, e.health);
        diffs.check(format!("{stem} max health"), puppet.max_health, e.health);
        let rnd = 0.25;
        let nominal = puppet.nominal_speed(rnd, f32::NAN);
        diffs.check(format!("{stem} nominal speed"), nominal, speed_at(e, rnd));

        // Walk and run: the speed each band of the `Default` state asks for.
        let brain = puppet
            .brain
            .as_ref()
            .unwrap_or_else(|| panic!("{stem} has a brain"));
        let state = brain.def.initial_state(None) as u16;
        let mut start = 0.0;
        for &(end, factor) in e.bands {
            let at = (start + end) / 2.0;
            let plan = brain::plan(brain, state, Some(at), nominal, 1.0, rnd, Medium::Land);
            if plan.matched.is_none() {
                diffs.0.push(format!("{stem}: no band at {at} m"));
            }
            if factor != STILL {
                diffs.check(
                    format!("{stem} speed at {at} m"),
                    plan.engagement.chase_speed,
                    speed_at(e, rnd) * factor,
                );
            }
            start = end;
        }
        let beyond = brain::plan(
            brain,
            state,
            Some(start + 1.0),
            nominal,
            1.0,
            rnd,
            Medium::Land,
        );
        if beyond.matched.is_some() {
            diffs.0.push(format!("{stem}: a band beyond {start} m"));
        }

        // Attacks.
        for &(id, damage, radius) in e.melee {
            match brain.attacks.melee_named(id) {
                Some(m) => {
                    diffs.check(format!("{stem} {id} damage"), m.damage, damage);
                    diffs.check(format!("{stem} {id} radius"), m.range, radius);
                }
                None => diffs.0.push(format!("{stem}: no melee attack {id}")),
            }
        }
        for &(id, before, aim, after, speed, direct) in e.shoot {
            match brain.attacks.shoot_named(id) {
                Some(s) => {
                    diffs.check(format!("{stem} {id} wait before"), s.wait_before, before);
                    diffs.check(format!("{stem} {id} aim time"), s.aim_time, aim);
                    diffs.check(format!("{stem} {id} wait after"), s.wait_after, after);
                    match &s.projectile {
                        Some(p) => {
                            diffs.check(
                                format!("{stem} {id} projectile speed"),
                                p.flying_speed,
                                speed,
                            );
                            diffs.check(
                                format!("{stem} {id} projectile damage"),
                                p.direct_damage.at_zero,
                                direct,
                            );
                        }
                        None => diffs.0.push(format!("{stem}: {id} launches nothing")),
                    }
                }
                None => diffs.0.push(format!("{stem}: no shooting process {id}")),
            }
        }
        for &(id, before, aim, after, count, damage) in e.bullets {
            match brain.attacks.shoot_named(id) {
                Some(s) => {
                    diffs.check(format!("{stem} {id} wait before"), s.wait_before, before);
                    diffs.check(format!("{stem} {id} aim time"), s.aim_time, aim);
                    diffs.check(format!("{stem} {id} wait after"), s.wait_after, after);
                    match &s.bullets {
                        Some(b) => {
                            diffs.check(
                                format!("{stem} {id} bullets"),
                                b.count as f32,
                                count as f32,
                            );
                            diffs.check(format!("{stem} {id} bullet damage"), b.damage, damage);
                        }
                        None => diffs.0.push(format!("{stem}: {id} fires no bullets")),
                    }
                }
                None => diffs.0.push(format!("{stem}: no shooting process {id}")),
            }
        }
        for &(id, damage) in e.leaps {
            match brain.attacks.leap_named(id) {
                Some(l) => diffs.check(format!("{stem} {id} damage"), l.damage, damage),
                None => diffs.0.push(format!("{stem}: no leap {id}")),
            }
        }
        for &(id, factor) in e.run_overs {
            match brain.attacks.run_over_named(id) {
                Some(r) => diffs.check(format!("{stem} {id} speed factor"), r.speed, factor),
                None => diffs.0.push(format!("{stem}: no run-over {id}")),
            }
        }

        // Time to kill with each weapon, one hit after the other at point-blank.
        let mut line = format!("{:<21} {:>6} {:>6} ", e.stem, e.health, e.speed.0);
        for w in WEAPONS.iter().filter(|w| w.index != 1) {
            let shots = shots_to_kill(&vfs, w.index, &puppet);
            let mut per_shot = expected_shot(w);
            if w.index == 13 {
                // A sniper bullet's damage is scaled by the victim's own multiplier, and the
                // whole-number damage of the original is truncated (`puppet-damage.md`, step 2).
                let multiplier = SNIPER_MULTIPLIER
                    .iter()
                    .find(|(n, _)| *n == e.stem)
                    .map_or(1.0, |(_, m)| *m);
                per_shot = (per_shot * multiplier).trunc();
            }
            let expected = (e.health / per_shot).ceil() as u32;
            let period = w.period.unwrap_or(0.0);
            if shots != expected {
                diffs.0.push(format!(
                    "{stem} with the {}: ours {shots} shots, original {expected}",
                    w.name
                ));
            }
            line += &format!(
                " {}:{}/{}={:.2}s",
                w.name.split(' ').next().unwrap(),
                shots,
                expected,
                shots.saturating_sub(1) as f32 * period
            );
        }
        println!("{line}");
    }
    diffs.finish();
}

/// One character of the village that is no enemy (`1_3_village`): a civilian or a warrior of the
/// Simba. Read from the retail files like the table above: health and the land speed of the
/// parameter file, and the speed factor and reach of each band of the behavior's `Default` state
/// that moves (towards the foe, away from it or around it; a band whose mover keeps still has no
/// speed to set against).
struct NpcOracle {
    /// The level that places it.
    level: &'static str,
    stem: &'static str,
    behavior: &'static str,
    health: f32,
    speed: (f32, f32),
    /// The bands of the `Default` state: where each ends, and the factor of the velocity adjuster
    /// of its mover (`None` where the mover keeps still).
    bands: &'static [(f32, Option<f32>)],
}

const VILLAGERS: &[NpcOracle] = &[
    // The Elvian townsfolk of chapter 5: 30 health, no weapon, they stand still whoever comes.
    NpcOracle {
        level: "5_1_village",
        stem: "Elvian_F_old",
        behavior: "NPC_Civilian",
        health: 30.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "5_1_village",
        stem: "Elvian_M_old",
        behavior: "NPC_Civilian",
        health: 30.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "5_1_village",
        stem: "Elvian_M_old",
        behavior: "NPC_Civilian_Good",
        health: 30.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "5_3_town_city",
        stem: "Elvian_F",
        behavior: "NPC_Civilian",
        health: 30.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "5_3_town_city",
        stem: "Elvian_M",
        behavior: "NPC_Civilian_Good",
        health: 30.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "5_4_town_sewers",
        stem: "Elvian_F",
        behavior: "NPC_Civilian_Good",
        health: 30.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "1_3_village",
        stem: "Simba_Chief",
        behavior: "Simba_Chief",
        health: 500.0,
        speed: (6.0, 6.0),
        bands: &[
            (2.0, Some(1.0)),
            (30.0, Some(1.0)),
            (50.0, Some(0.5)),
            (100.0, Some(1.0)),
            (300.0, Some(1.2)),
        ],
    },
    NpcOracle {
        level: "1_3_village",
        stem: "Simba_Warrior",
        behavior: "NPC_Warrior",
        health: 35.0,
        speed: (6.0, 6.0),
        bands: &[
            (2.0, None),
            (16.0, Some(1.0)),
            (30.0, Some(0.5)),
            (60.0, Some(1.0)),
            (200.0, Some(1.0)),
        ],
    },
    NpcOracle {
        level: "1_3_village",
        stem: "Simba_Female",
        behavior: "NPC_Civilian",
        health: 60.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "1_3_village",
        stem: "Simba_Child",
        behavior: "NPC_Civilian",
        health: 50.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    // The Simba child of `6_2_military_base`: the file of `1_3_village` under the good civilian's
    // behavior (stands still, runs away from a foe).
    NpcOracle {
        level: "6_2_military_base",
        stem: "Simba_Child",
        behavior: "NPC_Civilian_Good",
        health: 50.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    // The Zixie of `2_3_branchester`: villagers like the Simba of `1_3_village`; their fighters
    // have the bands of the Simba warrior and of the Simba chief.
    NpcOracle {
        level: "2_3_branchester",
        stem: "Zixie_Chief",
        behavior: "NPC_Civilian",
        health: 500.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "2_3_branchester",
        stem: "Zixie_Child",
        behavior: "NPC_Civilian_Good",
        health: 20.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "2_3_branchester",
        stem: "Zixie_F",
        behavior: "NPC_Civilian",
        health: 20.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "2_3_branchester",
        stem: "Zixie_F",
        behavior: "NPC_Civilian_Good",
        health: 20.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "2_3_branchester",
        stem: "Zixie_M",
        behavior: "NPC_Civilian",
        health: 20.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "2_3_branchester",
        stem: "Zixie_M",
        behavior: "NPC_Civilian_Good",
        health: 20.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "2_3_branchester",
        stem: "Zixie_Gunner",
        behavior: "NPC_Gunner",
        health: 35.0,
        speed: (6.0, 6.0),
        bands: &[
            (2.0, Some(1.0)),
            (25.0, Some(1.0)),
            (40.0, Some(0.5)),
            (100.0, Some(1.0)),
            (300.0, Some(1.2)),
        ],
    },
    // The gunner of `2_4_woodstock` is the same character.
    NpcOracle {
        level: "2_4_woodstock",
        stem: "Zixie_Gunner",
        behavior: "NPC_Gunner",
        health: 35.0,
        speed: (6.0, 6.0),
        bands: &[
            (2.0, Some(1.0)),
            (25.0, Some(1.0)),
            (40.0, Some(0.5)),
            (100.0, Some(1.0)),
            (300.0, Some(1.2)),
        ],
    },
    NpcOracle {
        level: "2_3_branchester",
        stem: "Zixie_M_Plasma",
        behavior: "NPC_Warrior",
        health: 35.0,
        speed: (6.0, 6.0),
        bands: &[
            (2.0, None),
            (16.0, Some(1.0)),
            (30.0, Some(0.5)),
            (60.0, Some(1.0)),
            (200.0, Some(1.0)),
        ],
    },
    // The people of Chi Fang: civilians of `3_1_chifang_suburbs` and `3_4_chans_palace`, and the
    // still ones of `3_2_chifang_city`.
    NpcOracle {
        level: "3_1_chifang_suburbs",
        stem: "ChiChe_Female",
        behavior: "NPC_Civilian",
        health: 30.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "3_1_chifang_suburbs",
        stem: "ChiChe_Male",
        behavior: "NPC_Civilian",
        health: 30.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "3_2_chifang_city",
        stem: "ChiChe_Female",
        behavior: "NPC_Civilian_Static",
        health: 30.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "3_2_chifang_city",
        stem: "ChiChe_Male",
        behavior: "NPC_Civilian_Static",
        health: 30.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "3_4_chans_palace",
        stem: "ChiChe_Female",
        behavior: "NPC_Civilian",
        health: 30.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
    NpcOracle {
        level: "3_4_chans_palace",
        stem: "ChiChe_Male",
        behavior: "NPC_Civilian",
        health: 30.0,
        speed: (6.0, 6.0),
        bands: &[(1000.0, None)],
    },
];

/// The villagers of `1_3_village` (the Simba and their chief, women and children) and of
/// `2_3_branchester` (the Zixie) have the health,
/// the speed and the bands of their files, whichever spawner makes them, and the level places
/// each kind of the table.
#[test]
fn the_villagers_of_the_village_match_the_originals_numbers() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = discover_levels(&vfs).unwrap();
    let mut placed = std::collections::BTreeMap::new();
    for n in VILLAGERS {
        placed.entry(n.level).or_insert_with(|| {
            let info = levels
                .iter()
                .find(|l| l.id.eq_ignore_ascii_case(n.level))
                .expect("the level");
            let mut world = GameplayWorld::new();
            world.spawn_level(&vfs.read(&info.wld).unwrap()).unwrap();
            world.puppet_kinds()
        });
    }
    let mut diffs = Diffs::default();
    let mut world = GameplayWorld::new();
    for (serial, n) in VILLAGERS.iter().enumerate() {
        let stem = n.stem;
        let params = format!("{DB}/Puppets/NPCs/{stem}.ep");
        let behavior = format!("{DB}/Behaviors/NPCs/{}.cb", n.behavior);
        if !placed[n.level]
            .iter()
            .any(|(p, b)| *p == params && b.as_deref() == Some(behavior.as_str()))
        {
            diffs
                .0
                .push(format!("{stem} with {} is not in {}", n.behavior, n.level));
        }
        let puppet = puppet_in(
            &mut world,
            &vfs,
            "NPCs",
            "NPCs",
            n.behavior,
            stem,
            serial as u32,
            0,
        );
        diffs.check(format!("{stem} health"), puppet.health, n.health);
        diffs.check(format!("{stem} max health"), puppet.max_health, n.health);
        let rnd = 0.25;
        let nominal = puppet.nominal_speed(rnd, f32::NAN);
        diffs.check(
            format!("{stem} nominal speed"),
            nominal,
            n.speed.0 + rnd * (n.speed.1 - n.speed.0),
        );
        let brain = puppet
            .brain
            .as_ref()
            .unwrap_or_else(|| panic!("{stem} has a brain"));
        let state = brain.def.initial_state(None) as u16;
        let mut start = 0.0;
        for &(end, factor) in n.bands {
            let at = (start + end) / 2.0;
            let plan = brain::plan(brain, state, Some(at), nominal, 1.0, rnd, Medium::Land);
            println!(
                "{stem} at {at} m: chase {} matched {:?}",
                plan.engagement.chase_speed,
                plan.matched.is_some()
            );
            if let Some(factor) = factor {
                diffs.check(
                    format!("{stem} speed at {at} m"),
                    plan.engagement.chase_speed,
                    nominal * factor,
                );
            }
            start = end;
        }
    }
    diffs.finish();
}

/// The shots a held trigger fires in `held` seconds at ticks of `dt`, by the original's rule
/// (`docs/re/weapon-timing.md` section 5): at each tick that finds a whole period gone since the
/// last shot, `trunc(elapsed / period)` shots go off at once and the last-shot time becomes that
/// tick, so a period that is not a whole number of ticks costs the rest of the tick. The first
/// shot is at `lead`.
fn shots_at_ticks(period: f32, lead: f32, held: f32, dt: f32) -> u32 {
    let (period, lead, held, dt) = (
        f64::from(period),
        f64::from(lead),
        f64::from(held),
        f64::from(dt),
    );
    let mut shots = 0;
    let mut last: Option<f64> = None;
    let mut t = 0.0;
    while t < held {
        if t >= lead {
            match last {
                None => {
                    shots += 1;
                    last = Some(t);
                }
                Some(at) if t - at >= period - 1.0e-9 => {
                    shots += ((t - at) / period + 1.0e-9) as u32;
                    last = Some(t);
                }
                Some(_) => {}
            }
        }
        t += dt;
    }
    shots
}

/// The rate of fire as the player feels it: the trigger held for a while on each weapon, through
/// the same inventory the app steps, counting the shots. The expected counts follow from the
/// original's fire periods alone.
#[test]
fn a_held_trigger_fires_at_the_originals_rate() {
    use ss2_game::weapon_data::WeaponDataCache;
    use ss2_game::weapon_state::WeaponEvent;
    use ss2_game::weapon_switch::{AutoChangeWeapon, InventoryEvent, OwnedWeapons, PlayerWeapons};

    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    const HELD: f32 = 12.0;
    const DT: f32 = 1.0 / 60.0;
    let mut diffs = Diffs::default();
    println!(
        "{:<17} {:>6} {:>9} {:>9}",
        "weapon", "shots", "per s", "nominal"
    );
    for w in WEAPONS {
        let mut cache = WeaponDataCache::new(false);
        let mut weapons = PlayerWeapons::new(
            OwnedWeapons::EMPTY,
            AutoChangeWeapon::Off,
            w.index,
            &mut cache,
            &vfs,
        );
        let data = *cache.get(&vfs, w.index).unwrap();
        data.configure_inventory(weapons.ammo_mut());
        if let Some(kind) = data.ammo_kind {
            weapons.ammo_mut().add(kind, data.ammo_cap);
        }
        let mut shots = 0u32;
        for _ in 0..((HELD / DT) as u32) {
            for event in weapons.step(DT, true, &mut cache, &vfs) {
                if let InventoryEvent::Weapon {
                    event: WeaponEvent::Fired { count, .. },
                    ..
                } = event
                {
                    shots += count;
                }
            }
        }
        // Weapons that charge or reload do not fire at their recoil period alone.
        let period = recoil_duration(&data.timing, 0.0);
        let charging = data.timing.charging_flag || data.timing.fires_to_reload > 0;
        // The minigun fires only once its barrel has spun up.
        let lead = if w.index == 5 {
            data.timing.spin_up_time
        } else {
            0.0
        };
        let expected = shots_at_ticks(period, lead, HELD, DT);
        println!(
            "{:<17} {:>6} {:>9.2} {:>9.2}{}",
            w.name,
            shots,
            shots as f32 / HELD,
            1.0 / period,
            if charging {
                "  (charges or reloads)"
            } else {
                ""
            }
        );
        if !charging && (shots as i64 - expected as i64).abs() > 1 {
            diffs.0.push(format!(
                "{}: {} shots in {HELD} s, the original's period gives {expected}",
                w.name, shots
            ));
        }
    }
    diffs.finish();
}

/// One of the cast of `1_4_approachingcity` that is no walking enemy: an aircraft, a turret or the
/// Simba gunner. Read from the retail files like the tables above (`SAircraftPuppetParams`
/// `app_fMaxFrontVel` is its speed; the helicopter's, the fighter's and the gunner's behaviors are
/// read for their bands and attacks).
struct CityOracle {
    /// The parameter file's folder under `Puppets/` and its stem.
    group: &'static str,
    stem: &'static str,
    /// The entity class the level places it as.
    class: &'static str,
    /// The behavior's folder under `Behaviors/` and its stem (`None`: the placed one has no brain
    /// of interest, only its parameter file is read).
    behavior: (&'static str, &'static str),
    /// 0 good, 1 evil.
    alignment: i64,
    health: f32,
    speed: f32,
    /// The bands of the `Default` state (or of the state its behavior starts in) with the factor of
    /// each band's mover; `None` for no check.
    bands: Option<&'static [Band]>,
    shoot: &'static [Shoot],
    /// Bullets of a shooting process by id: count per blast and damage of one.
    bullets: &'static [(&'static str, u32, f32)],
    /// `ka_slMinKickDamage`, `ka_slMaxKickDamage`, `ka_fMinKickPeriod` and `ka_fKickImpulse` of a
    /// kicker.
    kick: Option<(f32, f32, f32, f32)>,
    /// What the player shoots with when he rides it (`sp_pfPlayerFire` 1): the number of blasts,
    /// the bullets of each (count, damage) or the speed and direct damage of its projectile.
    ride: Option<RideOracle>,
}

/// The primary gun of a ridden machine.
struct RideOracle {
    blasts: usize,
    bullets: Option<(u32, f32)>,
    projectile: Option<(f32, f32)>,
}

const CITY: &[CityOracle] = &[
    CityOracle {
        group: "Vehicles",
        stem: "Helicopter",
        class: "SAircraftCharacterEntity",
        behavior: ("Vehicles", "Helicopter"),
        alignment: 1,
        health: 380.0,
        speed: 30.0,
        bands: Some(&[(30.0, 1.0), (64.0, 1.0), (200.0, 1.0), (2500.0, 1.0)]),
        shoot: &[
            ("ShootRockets", 0.5, 0.0, 0.5, 25.0, 15.0),
            ("DropBombs", 0.5, 0.0, 0.5, 0.0, 0.0),
        ],
        bullets: &[("ShootBullets", 2, 2.0)],
        kick: Some((500.0, 500.0, 1.0, 2000.0)),
        ride: None,
    },
    CityOracle {
        group: "Vehicles",
        stem: "Fighter02_Mental",
        class: "SAircraftCharacterEntity",
        behavior: ("Enemies", "Fighter02_Mental"),
        alignment: 1,
        health: 300.0,
        speed: 100.0,
        bands: Some(&[(5000.0, 1.0)]),
        shoot: &[("Bombs", 0.0, 0.0, 3.0, 30.0, 0.0)],
        bullets: &[("Bullets", 1, 5.0)],
        kick: Some((1000.0, 1000.0, 0.0, 3000.0)),
        ride: None,
    },
    CityOracle {
        group: "Vehicles",
        stem: "Simba_Bomber",
        class: "SAircraftCharacterEntity",
        behavior: ("Objects", "Ameba"),
        alignment: 0,
        health: 300.0,
        speed: 15.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: None,
        ride: None,
    },
    CityOracle {
        group: "Vehicles",
        stem: "Dropship_Mental",
        class: "SAircraftCharacterEntity",
        behavior: ("Objects", "Ameba"),
        alignment: 1,
        health: 999_999.0,
        speed: 30.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: None,
        ride: None,
    },
    CityOracle {
        group: "Turrets",
        stem: "AutoTurret_Rocket",
        class: "STurretCharacterEntity",
        behavior: ("Turrets", "AutoTurret_Rocket"),
        alignment: 1,
        health: 255.0,
        speed: 0.0,
        bands: None,
        shoot: &[("Shoot", 0.0, 0.0, 0.0, 35.0, 5.0)],
        bullets: &[],
        kick: None,
        ride: None,
    },
    CityOracle {
        group: "NPCs",
        stem: "Simba_Gunner",
        class: "SLeggedCharacterEntity",
        behavior: ("NPCs", "NPC_Gunner"),
        alignment: 0,
        health: 35.0,
        speed: 6.0,
        bands: Some(&[
            (2.0, 1.0),
            (25.0, 1.0),
            (40.0, 0.5),
            (100.0, 1.0),
            (300.0, 1.2),
        ]),
        shoot: &[("Shoot", 0.0, 0.5, 0.1, 25.0, 20.0)],
        bullets: &[],
        kick: None,
        ride: None,
    },
];

/// The machines and cast of `1_5_city_suburbs` to `1_7_city_metropolis` that no other table holds.
const LATE: &[CityOracle] = &[
    CityOracle {
        group: "Vehicles",
        stem: "Helicopter",
        class: "SAircraftCharacterEntity",
        behavior: ("Vehicles", "Helicopter"),
        alignment: 1,
        health: 380.0,
        speed: 30.0,
        bands: Some(&[(30.0, 1.0), (64.0, 1.0), (200.0, 1.0), (2500.0, 1.0)]),
        shoot: &[
            ("ShootRockets", 0.5, 0.0, 0.5, 25.0, 15.0),
            ("DropBombs", 0.5, 0.0, 0.5, 0.0, 0.0),
        ],
        bullets: &[("ShootBullets", 2, 2.0)],
        kick: Some((500.0, 500.0, 1.0, 2000.0)),
        ride: None,
    },
    CityOracle {
        group: "Turrets",
        stem: "AutoTurret_Rocket",
        class: "STurretCharacterEntity",
        behavior: ("Turrets", "AutoTurret_Rocket"),
        alignment: 1,
        health: 255.0,
        speed: 0.0,
        bands: None,
        shoot: &[("Shoot", 0.0, 0.0, 0.0, 35.0, 5.0)],
        bullets: &[],
        kick: None,
        ride: None,
    },
    CityOracle {
        group: "Turrets",
        stem: "Shooter_Mask",
        class: "STurretCharacterEntity",
        behavior: ("Objects", "Mask_Watcher"),
        alignment: 1,
        health: 140.0,
        speed: 0.0,
        bands: None,
        shoot: &[("Shoot", 0.0, 0.0, 0.0, 100.0, 20.0)],
        bullets: &[],
        kick: None,
        ride: None,
    },
    CityOracle {
        group: "Turrets",
        stem: "SpawnerMask",
        class: "STurretCharacterEntity",
        behavior: ("Objects", "Ameba"),
        alignment: 1,
        health: 140.0,
        speed: 0.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: None,
        ride: None,
    },
    CityOracle {
        group: "Turrets",
        stem: "Turret_MachineGun",
        class: "STurretCharacterEntity",
        behavior: ("", ""),
        alignment: 0,
        health: 500.0,
        speed: 0.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: None,
        ride: Some(RideOracle {
            blasts: 2,
            bullets: Some((1, 25.0)),
            projectile: None,
        }),
    },
    CityOracle {
        group: "Turrets",
        stem: "Turret_Plasma",
        class: "STurretCharacterEntity",
        behavior: ("", ""),
        alignment: 0,
        health: 500.0,
        speed: 0.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: None,
        ride: Some(RideOracle {
            blasts: 1,
            bullets: None,
            projectile: Some((200.0, 500.0)),
        }),
    },
    CityOracle {
        group: "Vehicles",
        stem: "HoverSaucer",
        class: "SHovercraftCharacterEntity",
        behavior: ("", ""),
        alignment: 0,
        health: 500.0,
        speed: 0.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: Some((150.0, 200.0, 0.01, 2000.0)),
        ride: Some(RideOracle {
            blasts: 2,
            bullets: None,
            projectile: Some((125.0, 35.0)),
        }),
    },
    CityOracle {
        group: "Vehicles",
        stem: "RollingBall",
        class: "SRollingBallCharacterEntity",
        behavior: ("Vehicles", "VehicleAttack_Simple"),
        alignment: 1,
        health: 325.0,
        speed: 0.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: Some((15.0, 15.0, 0.5, 2000.0)),
        ride: None,
    },
    CityOracle {
        group: "NPCs",
        stem: "Simba_Gunner",
        class: "SLeggedCharacterEntity",
        behavior: ("NPCs", "NPC_Gunner"),
        alignment: 0,
        health: 35.0,
        speed: 6.0,
        bands: Some(&[
            (2.0, 1.0),
            (25.0, 1.0),
            (40.0, 0.5),
            (100.0, 1.0),
            (300.0, 1.2),
        ]),
        shoot: &[("Shoot", 0.0, 0.5, 0.1, 25.0, 20.0)],
        bullets: &[],
        kick: None,
        ride: None,
    },
    CityOracle {
        group: "NPCs",
        stem: "Simba_Shaman",
        class: "SLeggedCharacterEntity",
        behavior: ("NPCs", "Simba_Shaman"),
        alignment: 0,
        health: 500.0,
        speed: 6.0,
        bands: Some(&[
            (2.0, 1.0),
            (30.0, 1.0),
            (50.0, 0.5),
            (100.0, 1.0),
            (300.0, 1.2),
        ]),
        shoot: &[("Shoot", 0.1, 0.0, 0.1, 15.0, 25.0)],
        bullets: &[],
        kick: None,
        ride: None,
    },
    CityOracle {
        group: "NPCs",
        stem: "Simba_Male",
        class: "SLeggedCharacterEntity",
        behavior: ("NPCs", "NPC_Civilian"),
        alignment: 3,
        health: 60.0,
        speed: 6.0,
        bands: Some(&[(1000.0, 1.0)]),
        shoot: &[],
        bullets: &[],
        kick: None,
        ride: None,
    },
];

/// The aircraft, the rocket turret and the Simba gunner of `1_4_approachingcity` (the cast
/// `the_enemies_of_the_four_levels_match_the_originals_numbers` leaves out, T09-427): health, the
/// flight speed, the bands of the behavior, the attacks and the kick of the aircraft against the
/// retail files, and the shots that bring each down.
#[test]
fn the_aircraft_turrets_and_gunners_of_the_city_match_the_originals_numbers() {
    check_machines(&["1_4_approachingcity"], &everything(CITY));
}

/// The machines and cast of `1_5_city_suburbs`, `1_6_inside_temple` and `1_7_city_metropolis` that
/// are no walking enemy: the mask turrets, the ridden turrets, the hover saucer, the rolling ball,
/// the helicopter and the Simba gunner, shaman and civilians. Read from the retail files like the
/// city's table.
#[test]
fn the_machines_of_the_last_city_levels_match_the_originals_numbers() {
    check_machines(
        &[
            "1_5_city_suburbs",
            "1_6_inside_temple",
            "1_7_city_metropolis",
        ],
        &everything(LATE),
    );
}

/// The kicks and the boss of chapter 2 that the tables above leave out (the numbers of the walking
/// enemies are in [`ENEMIES`], the boss's attacks in [`MACHINES`]): what each kicks with, and for
/// the boss its speed from the air record and its place in the arena.
const CHAPTER_TWO: &[CityOracle] = &[
    CityOracle {
        group: "Enemies",
        stem: "Tank_General",
        class: "SLeggedCharacterEntity",
        behavior: ("Enemies", "Tank_General"),
        alignment: 1,
        health: 2000.0,
        speed: 5.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: Some((20.0, 60.0, 1.0, 3000.0)),
        ride: None,
    },
    CityOracle {
        group: "Enemies",
        stem: "Spider",
        class: "SLeggedCharacterEntity",
        behavior: ("Enemies", "Spider"),
        alignment: 1,
        health: 70.0,
        speed: 8.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: Some((10.0, 10.0, 1.0, 1000.0)),
        ride: None,
    },
    CityOracle {
        group: "Bosses",
        stem: "ZumZum",
        class: "SLeggedCharacterEntity",
        behavior: ("Bosses", "ZumZum"),
        alignment: 1,
        health: 5000.0,
        speed: 0.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: Some((50.0, 50.0, 1.0, 4000.0)),
        ride: None,
    },
];

/// The boss of `4_4_bossarena`: its speed, the shot, the kick of its file. The bands of its two
/// states, its melee and run-over and its healing are read by
/// [`the_boss_of_the_kleer_arena_matches_the_originals_numbers`].
const CHAPTER_FOUR: &[CityOracle] = &[CityOracle {
    group: "Bosses",
    stem: "Kleerofski",
    class: "SLeggedCharacterEntity",
    behavior: ("Bosses", "Kleerofski"),
    alignment: 1,
    health: 5000.0,
    speed: 30.0,
    bands: None,
    shoot: &[("Fireball", 0.0, 0.0, 0.0, 30.0, 20.0)],
    bullets: &[],
    kick: Some((30.0, 30.0, 1.0, 3000.0)),
    ride: None,
}];

/// The kinds first met in chapter 5 that are no walking enemy of the tables above: the harpy's air
/// bands, the Elvian gunner, the plasma turret, the ridden cannon and crossbow, the slow hover
/// fighter and the dragon of `5_7_bossarena`. Read from the retail files like the city's table
/// (the dragon's speed and bands are its air record's: it flies).
const CHAPTER_FIVE: &[CityOracle] = &[
    CityOracle {
        group: "Enemies",
        stem: "Harpy",
        class: "SLeggedCharacterEntity",
        behavior: ("Enemies", "Harpy"),
        alignment: 1,
        health: 70.0,
        speed: 9.0,
        bands: Some(&[(2.0, 1.0), (14.0, 1.0), (70.0, 1.0), (600.0, 1.5)]),
        shoot: &[("Shoot", 0.7, 0.0, 0.0, 30.0, 10.0)],
        bullets: &[],
        kick: None,
        ride: None,
    },
    CityOracle {
        group: "NPCs",
        stem: "Elvian_Gunner",
        class: "SLeggedCharacterEntity",
        behavior: ("NPCs", "NPC_Gunner"),
        alignment: 0,
        health: 35.0,
        speed: 6.0,
        bands: Some(&[
            (2.0, 1.0),
            (25.0, 1.0),
            (40.0, 0.5),
            (100.0, 1.0),
            (300.0, 1.2),
        ]),
        shoot: &[("Shoot", 0.0, 0.5, 0.1, 25.0, 20.0)],
        bullets: &[],
        kick: None,
        ride: None,
    },
    CityOracle {
        group: "Turrets",
        stem: "AutoTurret_Plasma",
        class: "STurretCharacterEntity",
        behavior: ("Turrets", "AutoTurret_Plasma"),
        alignment: 1,
        health: 255.0,
        speed: 0.0,
        bands: None,
        shoot: &[("Shoot", 0.0, 0.0, 0.0, 30.0, 10.0)],
        bullets: &[],
        kick: None,
        ride: None,
    },
    CityOracle {
        group: "Turrets",
        stem: "Turret_Cannon",
        class: "STurretCharacterEntity",
        behavior: ("", ""),
        alignment: 0,
        health: 500.0,
        speed: 0.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: None,
        ride: Some(RideOracle {
            blasts: 1,
            bullets: None,
            projectile: Some((200.0, 600.0)),
        }),
    },
    CityOracle {
        group: "Vehicles",
        stem: "HoverFighter_SlowRate",
        class: "SHovercraftCharacterEntity",
        behavior: ("", ""),
        alignment: 0,
        health: 500.0,
        speed: 0.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: Some((150.0, 200.0, 0.1, 2000.0)),
        ride: Some(RideOracle {
            blasts: 2,
            bullets: None,
            projectile: Some((125.0, 80.0)),
        }),
    },
    CityOracle {
        group: "BossTurrets",
        stem: "Turret_CrossBow",
        class: "STurretCharacterEntity",
        behavior: ("", ""),
        alignment: 0,
        health: 250.0,
        speed: 0.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: None,
        ride: Some(RideOracle {
            blasts: 1,
            bullets: None,
            projectile: Some((300.0, 5000.0)),
        }),
    },
    // The boss of `5_7_bossarena`: two fire attacks from 150 m with five seconds between, and a
    // kick of 50 (impulse 4000).
    CityOracle {
        group: "Bosses",
        stem: "Dragon",
        class: "SLeggedCharacterEntity",
        behavior: ("Bosses", "Dragon"),
        alignment: 1,
        health: 50000.0,
        speed: 120.0,
        bands: Some(&[(30.0, 1.0), (5000.0, 0.75)]),
        shoot: &[
            ("FlyByFireBreath", 0.0, 0.0, 5.0, 140.0, 5.0),
            ("FlyByFireBall", 0.0, 0.0, 5.0, 100.0, 50.0),
        ],
        bullets: &[],
        kick: Some((50.0, 50.0, 1.0, 4000.0)),
        ride: None,
    },
];

/// The machines and the boss first met in chapter 6: the plasma and rocket turrets under the plain
/// `AutoTurret` behavior (the rocket turret of the city levels has its own), the helicopter the
/// player flies against the Transformer, and the Transformer himself (his speed, shots, kick and
/// the bands of his first state; the rest is read by
/// [`the_transformer_matches_the_originals_numbers`]).
const CHAPTER_SIX: &[CityOracle] = &[
    CityOracle {
        group: "Turrets",
        stem: "AutoTurret_Plasma",
        class: "STurretCharacterEntity",
        behavior: ("Turrets", "AutoTurret"),
        alignment: 1,
        health: 255.0,
        speed: 0.0,
        bands: None,
        // PlasmaBall_Turret: 30 m/s for 10.
        shoot: &[("Shoot", 0.0, 0.0, 0.0, 30.0, 10.0)],
        bullets: &[],
        kick: None,
        ride: None,
    },
    CityOracle {
        group: "Turrets",
        stem: "AutoTurret_Rocket",
        class: "STurretCharacterEntity",
        behavior: ("Turrets", "AutoTurret"),
        alignment: 1,
        health: 255.0,
        speed: 0.0,
        bands: None,
        shoot: &[("Shoot", 0.0, 0.0, 0.0, 35.0, 5.0)],
        bullets: &[],
        kick: None,
        ride: None,
    },
    // What the player flies in `6_5_bossarena`: its primary gun (`sp_pfPlayerFire` 1) is the two
    // rockets (Missile_Helicopter, 200 m/s for 5,000), the bullets (2 of 2) are its secondary.
    CityOracle {
        group: "BossVehicles",
        stem: "PlayerHelicopter",
        class: "SAircraftCharacterEntity",
        behavior: ("", ""),
        alignment: 0,
        health: 300.0,
        speed: 30.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: Some((100.0, 100.0, 1.0, 1000.0)),
        ride: Some(RideOracle {
            blasts: 2,
            bullets: None,
            projectile: Some((200.0, 5000.0)),
        }),
    },
    // The Transformer: 9 m/s on foot; the cannon ball (no launch speed of its own, 30), the rocket
    // (20 m/s, 50) and the laser (80 m/s, 20), none with a wait, and the two air shots that wait 2 s.
    CityOracle {
        group: "Bosses",
        stem: "Transformer",
        class: "SLeggedCharacterEntity",
        behavior: ("Bosses", "Transformer"),
        alignment: 1,
        health: 100_000.0,
        speed: 9.0,
        bands: Some(&[(50.0, 1.0), (80.0, 1.5), (5000.0, 2.0)]),
        shoot: &[
            ("Cannon", 0.0, 0.0, 0.0, 0.0, 30.0),
            ("Rockets", 0.0, 0.0, 0.0, 20.0, 50.0),
            ("Laser", 0.0, 0.0, 0.0, 80.0, 20.0),
            ("Fly_FireCannon", 0.0, 0.0, 2.0, 0.0, 30.0),
            ("FlyByLaser", 0.0, 0.0, 2.0, 80.0, 20.0),
        ],
        bullets: &[],
        kick: Some((300.0, 300.0, 1.0, 3000.0)),
        ride: None,
    },
];

/// The machines, the little fliers and the Pyramid first met in chapter 7. The fighters of the
/// Pyramid fight differ from the city fighter in their health, speed and shots; the player's own
/// air fighter, ball and hover fighter are the rides of `7_1_city_part_i`, `7_4_arenas_junglestadium`
/// and `7_7_mental`; the Pyramid's shots and states are read by
/// [`the_pyramid_matches_the_originals_numbers`].
const CHAPTER_SEVEN: &[CityOracle] = &[
    // The little flier of the city: three air bands, one blue laser (50 m/s for 10).
    CityOracle {
        group: "Enemies",
        stem: "Levitator_Air",
        class: "SAircraftCharacterEntity",
        behavior: ("Enemies", "Levitator_Air"),
        alignment: 1,
        health: 120.0,
        speed: 15.0,
        bands: Some(&[(20.0, 1.0), (35.0, 1.5), (500.0, 1.25)]),
        shoot: &[("Shoot", 0.5, 0.0, 0.2, 50.0, 10.0)],
        bullets: &[],
        kick: None,
        ride: None,
    },
    CityOracle {
        group: "Enemies",
        stem: "RobotFloater",
        class: "SAircraftCharacterEntity",
        behavior: ("Enemies", "RobotFloater"),
        alignment: 1,
        health: 28.0,
        speed: 30.0,
        bands: Some(&[(8.0, 1.0), (32.0, 1.0), (500.0, 1.0)]),
        // GreenLaserBeam: 50 m/s for 8.
        shoot: &[("Shoot", 0.0, 1.0, 1.0, 50.0, 8.0)],
        bullets: &[],
        kick: None,
        ride: None,
    },
    // The cactus of the desert stadium: a legged plant under the killer plant's behavior that
    // walks at its foe (6 m/s) and shoots the bazooka rocket (40 m/s for 5).
    CityOracle {
        group: "Objects",
        stem: "Cactus",
        class: "SLeggedCharacterEntity",
        behavior: ("Objects", "KillerPlant"),
        alignment: 1,
        health: 100.0,
        speed: 6.0,
        bands: Some(&[(8.0, 1.0), (100.0, 1.0), (300.0, 1.2)]),
        shoot: &[("Shoot", 0.1, 0.5, 0.5, 40.0, 5.0)],
        bullets: &[],
        kick: None,
        ride: None,
    },
    // The fighter of the Mental: lasers, bullets and bombs; its states are the script's to switch.
    CityOracle {
        group: "Vehicles",
        stem: "Fighter01_Mental",
        class: "SAircraftCharacterEntity",
        behavior: ("Enemies", "Fighter01_Mental"),
        alignment: 1,
        health: 300.0,
        speed: 50.0,
        bands: Some(&[(5000.0, 1.0)]),
        shoot: &[
            ("Laser", 0.0, 0.0, 2.0, 150.0, 5.0),
            ("Bombs", 0.5, 0.0, 0.5, 30.0, 0.0),
            ("Laser_Agressive", 0.0, 0.0, 0.5, 150.0, 5.0),
            ("Laser_Pyramid", 0.0, 0.0, 0.5, 150.0, 5.0),
        ],
        bullets: &[("Bullets", 1, 5.0)],
        kick: Some((1000.0, 1000.0, 0.0, 3000.0)),
        ride: None,
    },
    // The three fighters of the Pyramid fight: the laser fighter, the kamikaze (a kick of 50 and
    // no shot of its own) and the bombarder.
    CityOracle {
        group: "Vehicles",
        stem: "Fighter01_Mental_Pyramid",
        class: "SAircraftCharacterEntity",
        behavior: ("Enemies", "Fighter01_Mental_Pyramid"),
        alignment: 1,
        health: 100.0,
        speed: 50.0,
        bands: Some(&[(5000.0, 1.0)]),
        shoot: &[("Laser_Pyramid", 0.0, 0.0, 0.75, 150.0, 5.0)],
        bullets: &[],
        kick: Some((1000.0, 1000.0, 0.0, 3000.0)),
        ride: None,
    },
    CityOracle {
        group: "Vehicles",
        stem: "Fighter01_Mental_Pyramid_Kamikaze",
        class: "SAircraftCharacterEntity",
        behavior: ("Enemies", "Fighter01_Mental_Pyramid_Kamikaze"),
        alignment: 1,
        health: 100.0,
        speed: 60.0,
        bands: Some(&[(5000.0, 1.0)]),
        shoot: &[],
        bullets: &[],
        kick: Some((50.0, 50.0, 0.0, 3000.0)),
        ride: None,
    },
    CityOracle {
        group: "Vehicles",
        stem: "Fighter02_Mental_Pyramid",
        class: "SAircraftCharacterEntity",
        behavior: ("Enemies", "Fighter02_Mental_Pyramid"),
        alignment: 1,
        health: 100.0,
        speed: 100.0,
        bands: Some(&[(5000.0, 1.0)]),
        // Bomb_Fighter_Pyramid: 30 m/s, no direct damage (a blast of 75).
        shoot: &[("Bombs", 0.0, 0.0, 3.0, 30.0, 0.0)],
        bullets: &[],
        kick: Some((1000.0, 1000.0, 0.0, 3000.0)),
        ride: None,
    },
    // The turret of the city under the laser turret's behavior (15 shots to a series): 100 m/s
    // for 10 (Laser_Turret_Plasma).
    CityOracle {
        group: "Turrets",
        stem: "AutoTurret_PlasmaLaser",
        class: "STurretCharacterEntity",
        behavior: ("Turrets", "Turret_Laser"),
        alignment: 1,
        health: 255.0,
        speed: 0.0,
        bands: None,
        shoot: &[("Shoot", 0.0, 0.0, 0.0, 100.0, 10.0)],
        bullets: &[],
        kick: None,
        ride: None,
    },
    // What the player flies or rolls in: the air fighter of `7_1_city_part_i` (two guided
    // rockets, 200 m/s for 60), the ball of the jungle stadium and the hover fighter of the
    // Pyramid fight (two plasma shots, 300 m/s for 1,000).
    CityOracle {
        group: "Vehicles",
        stem: "AirFighter_Rockets",
        class: "SAircraftCharacterEntity",
        behavior: ("Objects", "Ameba"),
        alignment: 0,
        health: 200.0,
        speed: 15.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: Some((5.0, 30.0, 1.0, 1000.0)),
        ride: Some(RideOracle {
            blasts: 2,
            bullets: None,
            projectile: Some((200.0, 60.0)),
        }),
    },
    CityOracle {
        group: "Vehicles",
        stem: "RollingBall_Player",
        class: "SRollingBallCharacterEntity",
        behavior: ("Objects", "Ameba"),
        alignment: 0,
        health: 500.0,
        speed: 0.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: Some((700.0, 700.0, 0.1, 2000.0)),
        ride: None,
    },
    CityOracle {
        group: "Vehicles",
        stem: "HoverFighter_PyramidFight",
        class: "SHovercraftCharacterEntity",
        behavior: ("", ""),
        alignment: 0,
        health: 500.0,
        speed: 0.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: Some((150.0, 200.0, 0.1, 2000.0)),
        ride: Some(RideOracle {
            blasts: 2,
            bullets: None,
            projectile: Some((300.0, 1000.0)),
        }),
    },
    // The cars that fly through the city (15 m/s, 200 health, a kick of 5 to 30).
    CityOracle {
        group: "Vehicles",
        stem: "Sirius_Car05_Blue",
        class: "SAircraftCharacterEntity",
        behavior: ("Objects", "Ameba"),
        alignment: 0,
        health: 200.0,
        speed: 15.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: Some((5.0, 30.0, 1.0, 1000.0)),
        ride: None,
    },
    CityOracle {
        group: "Vehicles",
        stem: "Sirius_Car05_Red",
        class: "SAircraftCharacterEntity",
        behavior: ("Objects", "Ameba"),
        alignment: 0,
        health: 200.0,
        speed: 15.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: Some((5.0, 30.0, 1.0, 1000.0)),
        ride: None,
    },
    CityOracle {
        group: "Vehicles",
        stem: "Sirius_Car05_Green",
        class: "SAircraftCharacterEntity",
        behavior: ("Objects", "Ameba"),
        alignment: 0,
        health: 200.0,
        speed: 15.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: Some((5.0, 30.0, 1.0, 1000.0)),
        ride: None,
    },
    CityOracle {
        group: "Vehicles",
        stem: "Sirius_Car05_Yellow",
        class: "SAircraftCharacterEntity",
        behavior: ("Objects", "Ameba"),
        alignment: 0,
        health: 200.0,
        speed: 15.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: Some((5.0, 30.0, 1.0, 1000.0)),
        ride: None,
    },
    // The Pyramid: 1,000,000 health, 2.35 m/s, a kick of 10,000,000. His three shooting processes
    // (the cannon ball has no launch speed of its own and hits for 30, the fireball 20 m/s for
    // 25, the rocket 40 m/s for 25) all start at once and have no wait.
    CityOracle {
        group: "Bosses",
        stem: "PyramidSlow",
        class: "SLeggedCharacterEntity",
        behavior: ("Bosses", "Pyramid"),
        alignment: 1,
        health: 1_000_000.0,
        speed: 2.35,
        bands: None,
        shoot: &[
            ("FireCannons", 0.0, 0.0, 0.0, 0.0, 30.0),
            ("FireFireballs", 0.0, 0.0, 0.0, 20.0, 25.0),
            ("FireRockets", 0.0, 0.0, 0.0, 40.0, 25.0),
        ],
        bullets: &[],
        kick: Some((10_000_000.0, 10_000_000.0, 0.01, 1000.0)),
        ride: None,
    },
];

/// All of `table`.
fn everything(table: &'static [CityOracle]) -> Vec<&'static CityOracle> {
    table.iter().collect()
}

/// The entries of the city tables `stems` name (the first of that name).
fn picked(stems: &[&str]) -> Vec<&'static CityOracle> {
    stems
        .iter()
        .map(|stem| {
            CITY.iter()
                .chain(LATE)
                .chain(CHAPTER_TWO)
                .chain(CHAPTER_FOUR)
                .chain(CHAPTER_FIVE)
                .chain(CHAPTER_SIX)
                .chain(CHAPTER_SEVEN)
                .find(|o| o.stem == *stem)
                .unwrap_or_else(|| panic!("{stem} is in a city table"))
        })
        .collect()
}

/// The helicopter and the plasma turret of `2_4_woodstock` and the rolling ball of
/// `2_5_land_of_giants` are the machines of the city levels: the numbers of their entries in the
/// tables above hold for the levels that place them.
#[test]
fn the_machines_of_woodstock_and_the_land_of_giants_match_the_originals_numbers() {
    check_machines(
        &["2_4_woodstock"],
        &picked(&["Helicopter", "Turret_Plasma"]),
    );
    check_machines(
        &["2_5_land_of_giants"],
        &picked(&["RollingBall", "Tank_General", "Spider"]),
    );
    check_machines(&["2_6_bossarena"], &picked(&["ZumZum"]));
}

/// The kinds first met in chapter 5, each by the numbers of its files: the harpy with its air bands,
/// the Elvian gunner, the turrets and the hover fighter the player can ride, and the dragon (its
/// healing 200 to 500 at 1 a second and its melee and run-over, which the table has no column for).
#[test]
fn the_cast_of_chapter_five_matches_the_originals_numbers() {
    check_machines(
        &[
            "5_1_village",
            "5_5_town_garden",
            "5_6_skyislands",
            "5_7_bossarena",
        ],
        &everything(CHAPTER_FIVE),
    );

    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut world = GameplayWorld::new();
    let dragon = CHAPTER_FIVE.iter().find(|o| o.stem == "Dragon").unwrap();
    let boss = machine_puppet(&mut world, &vfs, dragon, 0);
    let mut diffs = Diffs::default();
    match boss.body.and_then(|b| b.healing) {
        Some(h) => {
            diffs.check("dragon healing start", h.start, 200.0);
            diffs.check("dragon healing end", h.end, 500.0);
            diffs.check("dragon healing per second", h.per_second, 1.0);
        }
        None => diffs.0.push("the dragon has no healing".to_string()),
    }
    let brain = boss.brain.as_ref().expect("the dragon has a brain");
    match brain.attacks.run_over_named("FlyOverGrab") {
        Some(r) => diffs.check("dragon run-over speed factor", r.speed, 2.0),
        None => diffs.0.push("the dragon has no FlyOverGrab".to_string()),
    }
    diffs.finish();
}

/// The two turrets of `1_8_bossarena`, which the player fires at Kwongo.
const KWONGOS_ARENA: &[CityOracle] = &[
    CityOracle {
        group: "BossTurrets",
        stem: "Kwongo_MachineGun",
        class: "STurretCharacterEntity",
        behavior: ("", ""),
        alignment: 0,
        health: 500.0,
        speed: 0.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: None,
        // The file has two attacks: that of the player's key, whose bullets do 50, and one for a
        // character at the gun, whose bullets do 10.
        ride: Some(RideOracle {
            blasts: 2,
            bullets: Some((1, 50.0)),
            projectile: None,
        }),
    },
    CityOracle {
        group: "BossTurrets",
        stem: "KwongoCatapult",
        class: "STurretCharacterEntity",
        behavior: ("", ""),
        alignment: 0,
        health: 10_000.0,
        speed: 0.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: None,
        // No seat: its crew of Simba fires it.
        ride: None,
    },
];

/// Kwongo and what is fired at him in `1_8_bossarena`: the turrets through the machine table, then
/// what the table has no column for, and the boss by the numbers of his files.
#[test]
fn kwongos_arena_matches_the_originals_numbers() {
    check_machines(
        &["1_8_bossarena"],
        &KWONGOS_ARENA.iter().collect::<Vec<_>>(),
    );

    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut world = GameplayWorld::new();
    let mut diffs = Diffs::default();
    let turret = |stem: &str| format!("{DB}/Puppets/BossTurrets/{stem}.ep");
    let machine_gun = ss2_game::rides::read_ride(&vfs, &turret("Kwongo_MachineGun"))
        .and_then(|ride| ride.gun)
        .expect("the machine gun is a ride with a gun");
    diffs.check("machine gun period", machine_gun.passes[0].period, 0.2);
    for (n, blast) in machine_gun.blasts.iter().enumerate() {
        let bullets = blast.bullets.as_ref().expect("bullets");
        diffs.check(format!("machine gun {n} reach"), bullets.reach, 800.0);
    }
    let fire_ball = ss2_game::enemy_attacks::resolve_tables(&vfs, &turret("KwongoCatapult"))
        .expect("the catapult's attacks")
        .shoot_named("Shoot")
        .and_then(|s| s.projectile)
        .expect("a shot");
    diffs.check("fire ball speed", fire_ball.flying_speed, 30.0);
    diffs.check(
        "fire ball direct damage",
        fire_ball.direct_damage.at_zero,
        6000.0,
    );
    diffs.check(
        "fire ball range damage",
        fire_ball.area_damage.at_zero,
        10.0,
    );
    diffs.check("fire ball hot spot", fire_ball.damage_hotspot.at_zero, 2.0);
    diffs.check("fire ball fall-off", fire_ball.damage_falloff.at_zero, 4.0);
    let catapult = machine_puppet(&mut world, &vfs, &KWONGOS_ARENA[1], 0);
    let healing = catapult.body.and_then(|b| b.healing).expect("it mends");
    diffs.check("catapult healing start", healing.start, 5000.0);
    diffs.check("catapult healing end", healing.end, 10_000.0);
    diffs.check("catapult healing per second", healing.per_second, 1000.0);

    let boss = puppet_in(
        &mut world, &vfs, "Bosses", "Bosses", "Kwongo", "Kwongo", 1, 1,
    );
    diffs.check("Kwongo's health", boss.health, 100_000.0);
    let rnd = 0.25;
    let nominal = boss.nominal_speed(rnd, f32::NAN);
    diffs.check("Kwongo's speed", nominal, 15.0);
    let body = boss.body.expect("a body");
    if body.healing.is_some_and(|h| h.per_second > 0.0) {
        diffs.0.push("Kwongo mends himself".into());
    }
    match body.kick {
        Some(k) => {
            diffs.check("Kwongo's least kick", k.min_damage, 1.0);
            diffs.check("Kwongo's most kick", k.damage, 1.0);
            diffs.check("Kwongo's kick period", k.period, 60.0);
            diffs.check("Kwongo's kick impulse", k.impulse, 3000.0);
        }
        None => diffs.0.push("Kwongo does not kick".into()),
    }
    let brain = boss.brain.as_ref().expect("the boss has a brain");
    diffs.check("Kwongo's active range", brain.def.active_range, 2500.0);
    diffs.check("Kwongo's sense range", brain.def.sense_range, 5000.0);
    diffs.check("Kwongo's threat range", brain.def.threat_range, 5000.0);
    match brain.attacks.shoot_named("Shoot") {
        Some(s) => {
            diffs.check("house wait after", s.wait_after, 0.5);
            let house = s.projectile.expect("he throws a house");
            diffs.check("house speed", house.flying_speed, 500.0);
            diffs.check("house direct damage", house.direct_damage.at_zero, 0.0);
            diffs.check("house range damage", house.area_damage.at_zero, 300.0);
            diffs.check("house hot spot", house.damage_hotspot.at_zero, 8.0);
            diffs.check("house fall-off", house.damage_falloff.at_zero, 8.0);
            if !house.falls_under_gravity {
                diffs.0.push("the house does not fall".into());
            }
        }
        None => diffs.0.push("Kwongo throws nothing".into()),
    }
    // Both states keep him where he is at every distance (the script walks him from marker to
    // marker); `Default` throws a house once in four choices, `UpClose` leaves all to the script.
    for (name, wanted) in [("Default", &[0.75, 0.25][..]), ("UpClose", &[])] {
        let state = brain.def.state_index(name).expect("the state") as u16;
        for at in [5.0, 400.0, 99_999.0] {
            let plan = brain::plan(brain, state, Some(at), nominal, 1.0, rnd, Medium::Land);
            if plan.matched.is_none() || plan.mover != ss2_game::movers::MoverKind::DontMove {
                diffs.0.push(format!("{name} at {at} m: {:?}", plan.mover));
            }
            let handlers = brain::handlers(brain, state, &plan);
            let entries = handlers.band.map_or_else(Vec::new, |band| {
                band.lists.iter().flat_map(|l| l.actions.iter()).collect()
            });
            let weights: Vec<f32> = entries.iter().map(|e| e.weight).collect();
            if weights != wanted {
                diffs
                    .0
                    .push(format!("{name}: choices {weights:?}, original {wanted:?}"));
            }
        }
    }
    diffs.finish();
}

/// The boss of `4_4_bossarena` as the file's numbers have him: the shot and kick through the
/// machine table, then what the table has no column for.
#[test]
fn the_boss_of_the_kleer_arena_matches_the_originals_numbers() {
    check_machines(&["4_4_bossarena"], &picked(&["Kleerofski"]));

    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut world = GameplayWorld::new();
    let boss = machine_puppet(&mut world, &vfs, &CHAPTER_FOUR[0], 0);
    let mut diffs = Diffs::default();
    // Healing 4,999 to 5,000 at 200 a second: the boss mends itself as soon as it is hurt.
    match boss.body.and_then(|b| b.healing) {
        Some(h) => {
            diffs.check("boss healing start", h.start, 4999.0);
            diffs.check("boss healing end", h.end, 5000.0);
            diffs.check("boss healing per second", h.per_second, 200.0);
        }
        None => diffs.0.push("the boss has no healing".to_string()),
    }
    let brain = boss.brain.as_ref().expect("the boss has a brain");
    match brain.attacks.melee_named("Melee") {
        Some(m) => {
            diffs.check("boss melee damage", m.damage, 40.0);
            diffs.check("boss melee radius", m.range, 12.0);
        }
        None => diffs.0.push("the boss has no melee".to_string()),
    }
    match brain.attacks.run_over_named("RunOverFoe") {
        Some(r) => diffs.check("boss run-over speed factor", r.speed, 1.6),
        None => diffs.0.push("the boss has no run-over".to_string()),
    }
    // The two states and the speed each band's mover asks for (`Default` stays near the diamond,
    // `Agressive` circles and backs away at one and a half times the speed).
    let nominal = boss.nominal_speed(0.25, f32::NAN);
    /// One band of a state: its far end, the speed factor of its mover and the mover.
    type StateBand = (f32, f32, &'static str);
    let states: &[(&str, &[StateBand])] = &[
        (
            "Default",
            &[
                (12.0, STILL, "DontMove"),
                (20.0, 1.0, "AwayFromFoe"),
                (70.0, 1.0, "StayInArea"),
                (100_000.0, 1.0, "TowardsFoe"),
            ],
        ),
        (
            "Agressive",
            &[
                (20.0, 1.5, "AwayFromFoe"),
                (70.0, 1.0, "CircleAroundFoe"),
                (1000.0, 1.0, "TowardsFoe"),
            ],
        ),
    ];
    for &(name, bands) in states {
        let Some(state) = brain.def.state_index(name) else {
            diffs.0.push(format!("the boss has no {name} state"));
            continue;
        };
        let mut start = 0.0;
        for &(end, factor, mover) in bands {
            let at = (start + end) / 2.0;
            let plan = brain::plan(
                brain,
                state as u16,
                Some(at),
                nominal,
                1.0,
                0.25,
                Medium::Land,
            );
            if plan.matched.is_none() {
                diffs.0.push(format!("{name}: no band at {at} m"));
            }
            if !format!("{:?}", plan.mover).starts_with(mover) {
                diffs.0.push(format!(
                    "{name} at {at} m: mover {:?}, original {mover}",
                    plan.mover
                ));
            }
            if factor != STILL {
                diffs.check(
                    format!("{name} speed at {at} m"),
                    plan.engagement.chase_speed,
                    nominal * factor,
                );
            }
            start = end;
        }
    }
    diffs.finish();
}

/// The machines of chapter 3 that are in no table above: the flying kung fu master, the ninja
/// chicken and Prince Chan (the boss of `3_5_bossarena`). The hover saucer, the rolling ball and the
/// rocket turret of the chapter are the files of [`LATE`] (the same parameter and behavior files).
const CHIFANG: &[CityOracle] = &[
    CityOracle {
        group: "Enemies",
        stem: "KungFuMaster",
        class: "SAircraftCharacterEntity",
        behavior: ("Enemies", "KungFuMaster"),
        alignment: 1,
        health: 100.0,
        speed: 0.0,
        bands: None,
        // DragonHead: speed 13, direct damage 10.
        shoot: &[("Shoot", 0.0, 0.0, 0.0, 13.0, 10.0)],
        bullets: &[],
        kick: None,
        ride: None,
    },
    CityOracle {
        group: "Animals",
        stem: "Chicken_Ninja",
        class: "SLeggedCharacterEntity",
        behavior: ("Objects", "Ameba"),
        alignment: 2,
        health: 50.0,
        speed: 6.0,
        bands: None,
        shoot: &[],
        bullets: &[],
        kick: None,
        ride: None,
    },
    CityOracle {
        group: "Bosses",
        stem: "PrincChan",
        class: "SLeggedCharacterEntity",
        behavior: ("Bosses", "PrincChan"),
        alignment: 1,
        health: 50_000.0,
        speed: 8.0,
        bands: None,
        // The breath: 0.5 s before and after, no aim; PrincChan_Breath, speed 120, direct damage 50.
        shoot: &[("Breath", 0.5, 0.0, 0.5, 120.0, 50.0)],
        bullets: &[],
        kick: Some((10.0, 10.0, 1.0, 3000.0)),
        ride: None,
    },
];

/// The flying kung fu master, the ninja chicken and Prince Chan of chapter 3 against the retail
/// files (the rest of the chapter's machines are `LATE`'s, placed again by these levels).
#[test]
fn the_machines_and_the_boss_of_chapter_3_match_the_originals_numbers() {
    check_machines(
        &[
            "3_1_chifang_suburbs",
            "3_2_chifang_city",
            "3_3_chaolin_chambers",
            "3_4_chans_palace",
            "3_5_bossarena",
        ],
        &everything(CHIFANG),
    );
}

/// The boss of `3_5_bossarena` in the state he fights in (`Agressive`, which a script turns him to
/// when half his health is gone): both hand sweeps, the breath of fire he starts from 300 m, and the
/// walk the far band asks of him. Read from the retail files like the tables above.
#[test]
fn prince_chan_fights_by_the_numbers_of_his_files() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut world = GameplayWorld::new();
    let boss = puppet_in(
        &mut world,
        &vfs,
        "Bosses",
        "Bosses",
        "PrincChan",
        "PrincChan",
        0,
        1,
    );
    let mut diffs = Diffs::default();
    diffs.check("Prince Chan's health", boss.health, 50_000.0);
    let rnd = 0.25;
    let nominal = boss.nominal_speed(rnd, f32::NAN);
    diffs.check("Prince Chan's speed", nominal, 8.0);
    let brain = boss.brain.as_ref().expect("the boss has a brain");
    for id in ["MeleeLeft", "MeleeRight"] {
        match brain.attacks.melee_named(id) {
            Some(m) => {
                diffs.check(format!("{id} damage"), m.damage, 40.0);
                diffs.check(format!("{id} radius"), m.range, 30.0);
            }
            None => diffs.0.push(format!("no melee attack {id}")),
        }
    }
    match brain.attacks.shoot_named("Breath") {
        Some(b) => {
            diffs.check("Breath start distance", b.start_distance, 300.0);
            diffs.check("Breath wait before", b.wait_before, 0.5);
            diffs.check("Breath wait after", b.wait_after, 0.5);
        }
        None => diffs.0.push("no breath".into()),
    }
    // He starts still (`Default`: one band whose mover keeps still); `Agressive` has a close band of 35 m
    // that stays in its area and a far one that walks at his speed.
    let initial = brain.def.initial_state(None) as u16;
    let calm = brain::plan(brain, initial, Some(100.0), nominal, 1.0, rnd, Medium::Land);
    if calm.mover != ss2_game::movers::MoverKind::DontMove {
        diffs.0.push(format!(
            "Prince Chan moves in his first state: {:?}",
            calm.mover
        ));
    }
    let angry = brain
        .def
        .state_index("Agressive")
        .expect("the Agressive state") as u16;
    let far = brain::plan(brain, angry, Some(100.0), nominal, 1.0, rnd, Medium::Land);
    diffs.check(
        "Prince Chan's far walk",
        far.engagement.chase_speed,
        nominal,
    );
    let beyond = brain::plan(brain, angry, Some(501.0), nominal, 1.0, rnd, Medium::Land);
    if beyond.matched.is_some() {
        diffs.0.push("a band beyond 500 m".into());
    }
    diffs.finish();
}

/// The attacks the `Action` list of the band a foe `at` metres away falls in runs, named by their
/// ids in the puppet's file (`"missing"` for an id the file has no record of).
fn band_attacks(brain: &brain::PuppetBrain, state: u16, at: f32, medium: Medium) -> Vec<String> {
    let plan = brain::plan(brain, state, Some(at), 9.0, 1.0, 0.25, medium);
    brain::handlers(brain, state, &plan)
        .band
        .map_or_else(Vec::new, |band| action_names(brain, band))
}

/// The attacks the `Action` list of the state itself runs (the Pyramid's states have no band that
/// does), named by their ids.
fn state_attacks(brain: &brain::PuppetBrain, state: u16) -> Vec<String> {
    let plan = brain::plan(brain, state, Some(50.0), 2.35, 1.0, 0.25, Medium::Land);
    brain::handlers(brain, state, &plan)
        .state
        .map_or_else(Vec::new, |handler| action_names(brain, handler))
}

/// The attacks a handler's `Action` lists run, named by their ids in the puppet's file.
fn action_names(
    brain: &brain::PuppetBrain,
    band: &ss2_game::action_select::MomentHandler<ss2_game::enemy_attacks::AttackAction>,
) -> Vec<String> {
    use ss2_game::action_select::{ActionKind, Moment};
    use ss2_game::enemy_attacks::AttackAction;
    let mut names = Vec::new();
    for list in band.lists.iter().filter(|l| l.moment == Moment::Action) {
        for entry in &list.actions {
            let ActionKind::Act(AttackAction::Behavior(index)) = &entry.kind else {
                continue;
            };
            names.push(match brain::resolve_action(brain, *index) {
                brain::Resolved::Shoot(s) => brain
                    .attacks
                    .shoot
                    .iter()
                    .find(|(_, a)| std::ptr::eq(a, s))
                    .map_or_else(|| "?".to_string(), |(n, _)| n.clone()),
                brain::Resolved::Melee(m) => brain
                    .attacks
                    .melee
                    .iter()
                    .find(|(_, a)| std::ptr::eq(a, m))
                    .map_or_else(|| "?".to_string(), |(n, _)| n.clone()),
                brain::Resolved::Missing => "missing".to_string(),
                other => format!("{other:?}"),
            });
        }
    }
    names
}

/// The machines, the little fliers and the fighters first met in chapter 7, each by the numbers of
/// its files, with the Pyramid (his own test reads his states).
#[test]
fn the_cast_of_chapter_seven_matches_the_originals_numbers() {
    check_machines(
        &[
            "7_1_city_part_i",
            "7_2_city_part_ii",
            "7_3_arenas_desertstadium",
            "7_4_arenas_junglestadium",
            "7_5_arenas_lavastadium",
            "7_6_city_part_iii",
            "7_7_mental",
        ],
        &everything(CHAPTER_SEVEN),
    );
}

/// The last boss of `7_7_mental` as his files have him: 1,000,000 health and no healing, a kick that
/// kills what it touches, and four states: `Default` does nothing, and each of the three others
/// walks at the foe at the plain speed from any distance and runs its one shooting process of
/// three blasts at the state's own `Action` moment (cannon balls, fireballs, rockets).
#[test]
fn the_pyramid_matches_the_originals_numbers() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut world = GameplayWorld::new();
    let oracle = CHAPTER_SEVEN
        .iter()
        .find(|o| o.stem == "PyramidSlow")
        .expect("the Pyramid is in the table");
    let boss = machine_puppet(&mut world, &vfs, oracle, 0);
    let mut diffs = Diffs::default();
    if let Some(h) = boss.body.and_then(|b| b.healing) {
        diffs.check("Pyramid healing per second", h.per_second, 0.0);
    }
    let brain = boss.brain.as_ref().expect("the Pyramid has a brain");
    let nominal = boss.nominal_speed(0.25, f32::NAN);
    diffs.check("Pyramid speed", nominal, 2.35);

    for (id, blasts) in [
        ("FireCannons", 3.0),
        ("FireFireballs", 3.0),
        ("FireRockets", 3.0),
    ] {
        match brain.attacks.shoot_named(id) {
            Some(s) => {
                diffs.check(format!("{id} blasts"), s.blast_count as f32, blasts);
                diffs.check(format!("{id} start distance"), s.start_distance, -1.0);
            }
            None => diffs
                .0
                .push(format!("the Pyramid has no shooting process {id}")),
        }
    }

    // The state names and what each runs: the idle state nothing, the others one shot each.
    let states: &[(&str, &[&str])] = &[
        ("Default", &[]),
        ("ShootingCannonballs", &["FireCannons"]),
        ("ShootingFireballs", &["FireFireballs"]),
        ("ShootingRockets", &["FireRockets"]),
    ];
    for &(name, shots) in states {
        let Some(state) = brain.def.state_index(name) else {
            diffs.0.push(format!("the Pyramid has no {name} state"));
            continue;
        };
        let state = state as u16;
        let ours = state_attacks(brain, state);
        if ours != shots {
            diffs
                .0
                .push(format!("{name}: runs {ours:?}, original {shots:?}"));
        }
        // The one band of a shooting state reaches out 100,000,000 m and walks at the foe.
        for at in [5.0, 500.0, 50_000.0] {
            let plan = brain::plan(brain, state, Some(at), nominal, 1.0, 0.25, Medium::Land);
            if shots.is_empty() {
                if plan.matched.is_some() {
                    diffs.0.push(format!("{name}: a band at {at} m"));
                }
                continue;
            }
            if plan.matched.is_none() {
                diffs.0.push(format!("{name}: no band at {at} m"));
            }
            if !format!("{:?}", plan.mover).starts_with("TowardsFoe") {
                diffs
                    .0
                    .push(format!("{name} at {at} m: mover {:?}", plan.mover));
            }
            diffs.check(
                format!("{name} speed at {at} m"),
                plan.engagement.chase_speed,
                nominal,
            );
        }
    }
    diffs.finish();
}

/// The boss of `6_5_bossarena` as the files have him: the speed, shots and kick through the
/// machine table, then the three kinds of swing, the run-over, the start distances and blasts of
/// his shooting processes, and the speed each band of his four states asks for.
#[test]
fn the_transformer_matches_the_originals_numbers() {
    check_machines(&["6_5_bossarena"], &picked(&["Transformer"]));

    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut world = GameplayWorld::new();
    let boss_oracle = CHAPTER_SIX
        .iter()
        .find(|o| o.stem == "Transformer")
        .expect("the Transformer is in the table");
    let boss = machine_puppet(&mut world, &vfs, boss_oracle, 0);
    let mut diffs = Diffs::default();
    // No healing, no bar of armour: 100,000 health, 5,000 points of score are the file's.
    if let Some(h) = boss.body.and_then(|b| b.healing) {
        diffs.check("boss healing per second", h.per_second, 0.0);
    }
    let brain = boss.brain.as_ref().expect("the boss has a brain");

    // The swings: (name, [(damage, radius, attachment, kick impulse, launch pitch, environment)]).
    type Blast = (f32, f32, &'static str, f32, f32, Option<f32>);
    let swings: &[(&str, &[Blast])] = &[
        (
            "RightHandKick",
            &[(30.0, 15.0, "BarrelCannon", 4000.0, 15.0, None)],
        ),
        (
            "RightHandSmash",
            &[(30.0, 15.0, "BarrelCannon", 4000.0, 15.0, Some(500.0))],
        ),
        (
            "EngineBurn",
            &[
                (10_000.0, 50.0, "EngineKicker", 4000.0, 15.0, None),
                (10_000.0, 20.0, "BarrelCannon", 4000.0, 15.0, None),
                (10_000.0, 20.0, "Hand", 4000.0, 15.0, None),
            ],
        ),
    ];
    for &(name, blasts) in swings {
        let Some(swing) = brain.attacks.swing_named(name) else {
            diffs.0.push(format!("the boss has no swing {name}"));
            continue;
        };
        diffs.check(
            format!("{name} blasts"),
            swing.blasts.len() as f32,
            blasts.len() as f32,
        );
        for (n, (b, &(damage, radius, attachment, impulse, pitch, env))) in
            swing.blasts.iter().zip(blasts).enumerate()
        {
            diffs.check(format!("{name} blast {n} damage"), b.damage, damage);
            diffs.check(format!("{name} blast {n} radius"), b.radius, radius);
            diffs.check(format!("{name} blast {n} impulse"), b.kick_impulse, impulse);
            diffs.check(format!("{name} blast {n} pitch"), b.launch_pitch, pitch);
            if b.attachment != attachment {
                diffs.0.push(format!(
                    "{name} blast {n}: attachment {}, original {attachment}",
                    b.attachment
                ));
            }
            if b.environment_damage != env {
                diffs.0.push(format!(
                    "{name} blast {n}: environment damage {:?}, original {env:?}",
                    b.environment_damage
                ));
            }
        }
    }
    match brain.attacks.run_over_named("RunOverFoe") {
        Some(r) => {
            diffs.check("run-over speed factor", r.speed, 1.5);
            diffs.check("run-over time least", r.time_min, 0.8);
            diffs.check("run-over time most", r.time_max, 0.8);
            diffs.check("run-over run-through", r.run_through, 50.0);
            diffs.check("run-over kick distance", r.kick_distance, 1000.0);
            diffs.check("run-over wait after", r.post_wait, 1.0);
        }
        None => diffs.0.push("the boss has no run-over".to_string()),
    }

    // The shooting processes: start distance and the blasts of each.
    for (id, start, blasts) in [
        ("Cannon", -1.0, 1),
        ("Rockets", -1.0, 3),
        ("Laser", -1.0, 3),
        ("FlyOver", 75.0, 1),
        ("Fly_FireCannon", 150.0, 1),
        ("FlyByLaser", 150.0, 3),
    ] {
        match brain.attacks.shoot_named(id) {
            Some(s) => {
                diffs.check(format!("{id} start distance"), s.start_distance, start);
                diffs.check(format!("{id} blasts"), s.blast_count as f32, blasts as f32);
            }
            None => diffs
                .0
                .push(format!("the boss has no shooting process {id}")),
        }
    }

    // The four states and what each band's mover asks for: he walks at his foe, faster as it gets
    // further (x1, x1.5, x2); `Static` keeps him still; `Flying` has no bands.
    let nominal = boss.nominal_speed(0.25, f32::NAN);
    type StateBand = (f32, f32, &'static str);
    let walking: &[StateBand] = &[
        (50.0, 1.0, "TowardsFoe"),
        (80.0, 1.5, "TowardsFoe"),
        (5000.0, 2.0, "TowardsFoe"),
    ];
    let states: &[(&str, &[StateBand])] = &[
        ("Default", walking),
        ("Outside", walking),
        ("Flying", &[]),
        (
            "Static",
            &[
                (50.0, STILL, "DontMove"),
                (200.0, STILL, "DontMove"),
                (2000.0, STILL, "DontMove"),
            ],
        ),
    ];
    for &(name, bands) in states {
        let Some(state) = brain.def.state_index(name) else {
            diffs.0.push(format!("the boss has no {name} state"));
            continue;
        };
        let mut start = 0.0;
        for &(end, factor, mover) in bands {
            let at = (start + end) / 2.0;
            let plan = brain::plan(
                brain,
                state as u16,
                Some(at),
                nominal,
                1.0,
                0.25,
                Medium::Land,
            );
            if plan.matched.is_none() {
                diffs.0.push(format!("{name}: no band at {at} m"));
            }
            if !format!("{:?}", plan.mover).starts_with(mover) {
                diffs.0.push(format!(
                    "{name} at {at} m: mover {:?}, original {mover}",
                    plan.mover
                ));
            }
            if factor != STILL {
                diffs.check(
                    format!("{name} speed at {at} m"),
                    plan.engagement.chase_speed,
                    nominal * factor,
                );
            }
            start = end;
        }
        let beyond = brain::plan(
            brain,
            state as u16,
            Some(start + 1.0),
            nominal,
            1.0,
            0.25,
            Medium::Land,
        );
        if beyond.matched.is_some() {
            diffs.0.push(format!("{name}: a band beyond {start} m"));
        }
    }

    // What each band runs at the `Action` moment, in the stored order. The air bands of `Flying`
    // name `FlyByRockets`, which his file has no record of (the original's action fails there too).
    let melees = ["RightHandKick", "EngineBurn"];
    let runs: &[(&str, Medium, f32, &[&str])] = &[
        ("Default", Medium::Land, 25.0, &melees),
        ("Default", Medium::Land, 65.0, &["Laser", "Cannon"]),
        ("Default", Medium::Land, 1000.0, &[]),
        ("Outside", Medium::Land, 25.0, &melees),
        (
            "Outside",
            Medium::Land,
            65.0,
            &["Laser", "Cannon", "Rockets"],
        ),
        ("Static", Medium::Land, 25.0, &["Cannon"]),
        ("Static", Medium::Land, 100.0, &["Rockets", "Laser"]),
        ("Static", Medium::Land, 1000.0, &["Laser", "Rockets"]),
        (
            "Flying",
            Medium::Air,
            100.0,
            &["FlyOver", "FlyByLaser", "missing", "Fly_FireCannon"],
        ),
        ("Flying", Medium::Air, 1000.0, &[]),
    ];
    for &(name, medium, at, expected) in runs {
        let state = brain.def.state_index(name).expect("the state") as u16;
        let ours = band_attacks(brain, state, at, medium);
        if ours != expected {
            diffs.0.push(format!(
                "{name} at {at} m ({medium:?}): runs {ours:?}, original {expected:?}"
            ));
        }
    }
    // The air band of `Flying` walks at the foe at the plain speed.
    let flying = brain.def.state_index("Flying").expect("Flying") as u16;
    let plan = brain::plan(brain, flying, Some(100.0), 90.0, 1.0, 0.25, Medium::Air);
    if !format!("{:?}", plan.mover).starts_with("TowardsFoe") {
        diffs
            .0
            .push(format!("Flying at 100 m: mover {:?}", plan.mover));
    }
    diffs.check("Flying speed at 100 m", plan.engagement.chase_speed, 90.0);
    diffs.finish();
}

/// A puppet of `o` made as the levels' spawners make it, with its attacks resolved.
fn machine_puppet(
    world: &mut GameplayWorld,
    vfs: &dyn Vfs,
    o: &CityOracle,
    serial: usize,
) -> PuppetRuntime {
    let stem = o.stem;
    let params = format!("{DB}/Puppets/{}/{stem}.ep", o.group);
    let behavior = format!("{DB}/Behaviors/{}/{}.cb", o.behavior.0, o.behavior.1);
    let id = 920_000 + serial as u32;
    let record = Record {
        placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
        ..Record::new(id, o.class)
    }
    .member("CEntity", "1", RecordValue::Int(i64::from(id)))
    .member(
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::File(params),
    )
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(1))
    .member(
        "SPuppetEntity",
        "en_baAlignment",
        RecordValue::Int(o.alignment),
    );
    let record = if o.behavior.0.is_empty() {
        record
    } else {
        record.member(
            "SPuppetEntity",
            "en_pcbCharacterBehavior",
            RecordValue::File(behavior),
        )
    };
    let report = world.spawn_records(&[record]);
    let entity = report.entities[0].1.expect("the puppet spawned");
    world.resolve_enemy_attacks(vfs, &AiProfile::default());
    world.puppet(entity).expect("the puppet").clone()
}

/// Spawns each machine of `table` as the levels' spawners make it and sets its numbers against the
/// originals; every kind must be among what `levels` place.
fn check_machines(level_ids: &[&str], table: &[&CityOracle]) {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = discover_levels(&vfs).unwrap();
    let mut kinds = Vec::new();
    for id in level_ids {
        let info = levels
            .iter()
            .find(|l| l.id.eq_ignore_ascii_case(id))
            .expect("the level");
        let mut placed = GameplayWorld::new();
        placed.spawn_level(&vfs.read(&info.wld).unwrap()).unwrap();
        kinds.extend(placed.puppet_kinds());
    }
    let mut diffs = Diffs::default();
    let mut world = GameplayWorld::new();
    for (serial, o) in table.iter().enumerate() {
        let stem = o.stem;
        let params = format!("{DB}/Puppets/{}/{stem}.ep", o.group);
        let behavior = format!("{DB}/Behaviors/{}/{}.cb", o.behavior.0, o.behavior.1);
        let wanted = (!o.behavior.0.is_empty()).then_some(behavior.as_str());
        if !kinds
            .iter()
            .any(|(p, b)| *p == params && b.as_deref() == wanted)
        {
            diffs
                .0
                .push(format!("{stem} with {behavior} is not in the levels"));
        }
        let puppet = machine_puppet(&mut world, &vfs, o, serial);
        diffs.check(format!("{stem} health"), puppet.health, o.health);
        diffs.check(format!("{stem} max health"), puppet.max_health, o.health);
        let rnd = 0.25;
        let nominal = puppet.nominal_speed(rnd, f32::NAN);
        if o.speed > 0.0 {
            diffs.check(format!("{stem} nominal speed"), nominal, o.speed);
        }
        if puppet.brain.is_none()
            && (o.bands.is_some() || !o.shoot.is_empty() || !o.bullets.is_empty())
        {
            diffs.0.push(format!("{stem} has no brain"));
        }
        if let Some(brain) = puppet.brain.as_ref() {
            if let Some(bands) = o.bands {
                let medium = puppet.medium();
                let state = brain.def.initial_state(None) as u16;
                let mut start = 0.0;
                for &(end, factor) in bands {
                    let at = (start + end) / 2.0;
                    let plan = brain::plan(brain, state, Some(at), nominal, 1.0, rnd, medium);
                    diffs.check(
                        format!("{stem} speed at {at} m"),
                        plan.engagement.chase_speed,
                        nominal * factor,
                    );
                    start = end;
                }
            }
            for &(id, before, aim, after, speed, direct) in o.shoot {
                match brain.attacks.shoot_named(id) {
                    Some(s) => {
                        diffs.check(format!("{stem} {id} wait before"), s.wait_before, before);
                        diffs.check(format!("{stem} {id} aim time"), s.aim_time, aim);
                        diffs.check(format!("{stem} {id} wait after"), s.wait_after, after);
                        match &s.projectile {
                            Some(p) => {
                                diffs.check(
                                    format!("{stem} {id} projectile speed"),
                                    p.flying_speed,
                                    speed,
                                );
                                diffs.check(
                                    format!("{stem} {id} projectile damage"),
                                    p.direct_damage.at_zero,
                                    direct,
                                );
                            }
                            None => diffs.0.push(format!("{stem}: {id} launches nothing")),
                        }
                    }
                    None => diffs.0.push(format!("{stem}: no shooting process {id}")),
                }
            }
            for &(id, count, damage) in o.bullets {
                match brain
                    .attacks
                    .shoot_named(id)
                    .and_then(|s| s.bullets.as_ref())
                {
                    Some(b) => {
                        diffs.check(format!("{stem} {id} bullets"), b.count as f32, count as f32);
                        diffs.check(format!("{stem} {id} bullet damage"), b.damage, damage);
                    }
                    None => diffs.0.push(format!("{stem}: {id} fires no bullets")),
                }
            }
        }
        match (o.kick, puppet.body.and_then(|b| b.kick)) {
            (Some((min, max, period, impulse)), Some(k)) => {
                diffs.check(format!("{stem} least kick"), k.min_damage, min);
                diffs.check(format!("{stem} most kick"), k.damage, max);
                diffs.check(format!("{stem} kick period"), k.period, period);
                diffs.check(format!("{stem} kick impulse"), k.impulse, impulse);
            }
            (Some(_), None) => diffs.0.push(format!("{stem} has no kick")),
            (None, _) => {}
        }
        if let Some(r) = &o.ride {
            match ss2_game::rides::read_ride(&vfs, &params) {
                Some(profile) => match profile.gun.as_ref() {
                    Some(gun) => {
                        diffs.check(
                            format!("{stem} gun blasts"),
                            gun.blasts.len() as f32,
                            r.blasts as f32,
                        );
                        for (n, b) in gun.blasts.iter().enumerate() {
                            if let Some((count, damage)) = r.bullets {
                                match b.bullets.as_ref() {
                                    Some(bullets) => {
                                        diffs.check(
                                            format!("{stem} gun blast {n} bullets"),
                                            bullets.count as f32,
                                            count as f32,
                                        );
                                        diffs.check(
                                            format!("{stem} gun blast {n} damage"),
                                            bullets.damage,
                                            damage,
                                        );
                                    }
                                    None => diffs
                                        .0
                                        .push(format!("{stem}: gun blast {n} fires no bullets")),
                                }
                            }
                            if let Some((speed, direct)) = r.projectile {
                                match b.projectile.as_ref() {
                                    Some(p) => {
                                        diffs.check(
                                            format!("{stem} gun blast {n} projectile speed"),
                                            p.flying_speed,
                                            speed,
                                        );
                                        diffs.check(
                                            format!("{stem} gun blast {n} projectile damage"),
                                            p.direct_damage.at_zero,
                                            direct,
                                        );
                                    }
                                    None => diffs
                                        .0
                                        .push(format!("{stem}: gun blast {n} launches nothing")),
                                }
                            }
                        }
                    }
                    None => diffs.0.push(format!("{stem}: the ride has no primary gun")),
                },
                None => diffs.0.push(format!("{stem} is no ride")),
            }
        }
        // The shots that bring it down, one hit after the other at point-blank (the player's
        // shots do not hurt the good side, the Simba plane and gunner, in either game).
        if o.health < 10_000.0 && o.alignment == 1 {
            let mut line = format!("{stem:<18} {:>6}", o.health);
            for w in WEAPONS.iter().filter(|w| w.index != 1 && w.index != 13) {
                let shots = shots_to_kill(&vfs, w.index, &puppet);
                let expected = (o.health / expected_shot(w)).ceil() as u32;
                if shots != expected {
                    diffs.0.push(format!(
                        "{stem} with the {}: ours {shots} shots, original {expected}",
                        w.name
                    ));
                }
                line += &format!(" {}:{shots}/{expected}", w.name.split(' ').next().unwrap());
            }
            println!("{line}");
        }
    }
    diffs.finish();
}

/// What the original's files give for the death of a character of `5_2_seasidetownapproaching` (the
/// retail reading, as above): the accumulated damage a death needs to blow up the body
/// (`pdp_slExplodingDamage`), whether bullets count towards it, the blast's damage, fall-off and
/// hot spot, and the push it gives (`pdp_fExplosionForceImpulse`).
struct DeathOracle {
    stem: &'static str,
    threshold: i32,
    ignore_bullets: bool,
    damage: f32,
    falloff: f32,
    hotspot: f32,
    impulse: f32,
}

const DEATHS: &[DeathOracle] = &[
    // Chapter 5: the harpy bursts without damage, the turrets and the hover fighter blast for 0
    // (10 m fall-off, 5 m hot spot) and throw what is near.
    DeathOracle {
        stem: "Harpy",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "Turrets/AutoTurret_Plasma",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 10.0,
        hotspot: 5.0,
        impulse: 1500.0,
    },
    DeathOracle {
        stem: "Turrets/Turret_Cannon",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 10.0,
        hotspot: 5.0,
        impulse: 1500.0,
    },
    DeathOracle {
        stem: "BossTurrets/Turret_CrossBow",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 10.0,
        hotspot: 5.0,
        impulse: 1500.0,
    },
    DeathOracle {
        stem: "Vehicles/HoverFighter_SlowRate",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 10.0,
        hotspot: 5.0,
        impulse: 1000.0,
    },
    DeathOracle {
        stem: "Centaur",
        threshold: 80,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    // The clown is a bomb: it blows up for 40 at its own feet, full up to 2 m, none beyond 8.
    DeathOracle {
        stem: "Clown",
        threshold: 0,
        ignore_bullets: false,
        damage: 40.0,
        falloff: 8.0,
        hotspot: 2.0,
        impulse: 2000.0,
    },
    DeathOracle {
        stem: "Footballer",
        threshold: 120,
        ignore_bullets: true,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "Tank_Monster",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 10.0,
        hotspot: 5.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "Tmech",
        threshold: 200,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    // The cast of chapter 2: every body bursts without damage (a blast of 0, 0 and 0 m).
    DeathOracle {
        stem: "Witch",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "Witch_Flying",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "ZombieSoldier",
        threshold: 120,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "Cerberus",
        threshold: 125,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "SciFi_Grunt",
        threshold: 100,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "SciFi_Gunner",
        threshold: 100,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "SciFi_JetPack",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    // The cast first met in chapter 7: the little fliers burst without a blast, the fighters of the
    // Mental, the air fighter, the cars and the ball with one that throws what is near, the
    // turret and the hover fighter with a harmless one; the cactus bursts without damage too.
    DeathOracle {
        stem: "Levitator_Air",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "RobotFloater",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "Objects/Cactus",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "Vehicles/Fighter01_Mental",
        threshold: 0,
        ignore_bullets: false,
        damage: 25.0,
        falloff: 10.0,
        hotspot: 5.0,
        impulse: 2000.0,
    },
    DeathOracle {
        stem: "Vehicles/Fighter01_Mental_Pyramid",
        threshold: 0,
        ignore_bullets: false,
        damage: 25.0,
        falloff: 10.0,
        hotspot: 5.0,
        impulse: 2000.0,
    },
    DeathOracle {
        stem: "Vehicles/Fighter01_Mental_Pyramid_Kamikaze",
        threshold: 0,
        ignore_bullets: false,
        damage: 25.0,
        falloff: 10.0,
        hotspot: 5.0,
        impulse: 2000.0,
    },
    DeathOracle {
        stem: "Vehicles/Fighter02_Mental_Pyramid",
        threshold: 0,
        ignore_bullets: false,
        damage: 25.0,
        falloff: 10.0,
        hotspot: 5.0,
        impulse: 2000.0,
    },
    DeathOracle {
        stem: "Turrets/AutoTurret_PlasmaLaser",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 10.0,
        hotspot: 5.0,
        impulse: 1500.0,
    },
    DeathOracle {
        stem: "Vehicles/AirFighter_Rockets",
        threshold: 0,
        ignore_bullets: false,
        damage: 25.0,
        falloff: 12.0,
        hotspot: 4.0,
        impulse: 2000.0,
    },
    DeathOracle {
        stem: "Vehicles/RollingBall_Player",
        threshold: 0,
        ignore_bullets: false,
        damage: 20.0,
        falloff: 4.0,
        hotspot: 0.0,
        impulse: 2000.0,
    },
    DeathOracle {
        stem: "Vehicles/HoverFighter_PyramidFight",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 10.0,
        hotspot: 5.0,
        impulse: 1000.0,
    },
    DeathOracle {
        stem: "Vehicles/Sirius_Car05_Blue",
        threshold: 0,
        ignore_bullets: false,
        damage: 25.0,
        falloff: 12.0,
        hotspot: 4.0,
        impulse: 2000.0,
    },
    DeathOracle {
        stem: "Levitator",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    // The cast first met in `2_4_woodstock` to `2_6_bossarena`: the guard destroyer bursts at 100,
    // the general's tank like the monster tank, the spider and the little flier without a blast
    // of their own, the little flier and the fly with one that hurts. The worm and the boss do not
    // blow up (see `NO_BLAST`).
    DeathOracle {
        stem: "SciFi_Destroyer",
        threshold: 100,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "Tank_General",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 10.0,
        hotspot: 5.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "Spider",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "ZumZumFly",
        threshold: 0,
        ignore_bullets: false,
        damage: 10.0,
        falloff: 10.0,
        hotspot: 5.0,
        impulse: 1000.0,
    },
    DeathOracle {
        stem: "Animals/Fly",
        threshold: 0,
        ignore_bullets: false,
        damage: 25.0,
        falloff: 12.0,
        hotspot: 4.0,
        impulse: 2000.0,
    },
    // The cast first met in chapter 4: all six burst into nothing that hurts or throws.
    DeathOracle {
        stem: "Kleer",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "Kleer_Flying",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "BoneSnake",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "BoneSnake_Big",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "Scorp",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "Scorp_Big",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    // The cast first met in chapter 6: the spawner and the big tank burst without hurting or
    // throwing, the turrets throw a little, the helicopter the player flies blows up with a blast.
    DeathOracle {
        stem: "Spawner",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "Tank_General_Big",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 10.0,
        hotspot: 5.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "Turrets/AutoTurret_Rocket",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 10.0,
        hotspot: 5.0,
        impulse: 1500.0,
    },
    DeathOracle {
        stem: "BossVehicles/PlayerHelicopter",
        threshold: 0,
        ignore_bullets: false,
        damage: 25.0,
        falloff: 12.0,
        hotspot: 4.0,
        impulse: 2000.0,
    },
    DeathOracle {
        stem: "NPCs/Zixie_Chief",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "NPCs/Zixie_M",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
    DeathOracle {
        stem: "NPCs/Zixie_Gunner",
        threshold: 0,
        ignore_bullets: false,
        damage: 0.0,
        falloff: 0.0,
        hotspot: 0.0,
        impulse: 0.0,
    },
];

/// The bodies that blow up when the cast of `5_2_seasidetownapproaching` and of the first levels of
/// chapter 2 die do so by the numbers of their files (the clown's blast hurts, the others burst
/// without damage, the footballer's threshold ignores bullets).
#[test]
fn the_deaths_of_the_seaside_cast_match_the_originals_numbers() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut diffs = Diffs::default();
    for d in DEATHS {
        let path = if d.stem.contains('/') {
            format!("{DB}/Puppets/{}.ep", d.stem)
        } else {
            format!("{DB}/Puppets/Enemies/{}.ep", d.stem)
        };
        let Some(ours) = ss2_game::enemy_attacks::resolve_death(&vfs, &path) else {
            diffs.0.push(format!("{}: does not explode", d.stem));
            continue;
        };
        let stem = d.stem;
        diffs.check(
            format!("{stem} threshold"),
            ours.threshold as f32,
            d.threshold as f32,
        );
        if ours.ignore_bullets != d.ignore_bullets {
            diffs.0.push(format!(
                "{stem}: bullets count {}, original {}",
                !ours.ignore_bullets, !d.ignore_bullets
            ));
        }
        diffs.check(format!("{stem} blast damage"), ours.damage, d.damage);
        diffs.check(format!("{stem} blast fall-off"), ours.falloff, d.falloff);
        diffs.check(format!("{stem} blast hot spot"), ours.hotspot, d.hotspot);
        diffs.check(format!("{stem} blast impulse"), ours.impulse, d.impulse);
    }
    // The bodies whose file says they do not blow up: the worm and the boss.
    for stem in NO_BLAST {
        let path = format!("{DB}/Puppets/{stem}.ep");
        if ss2_game::enemy_attacks::resolve_death(&vfs, &path).is_some() {
            diffs
                .0
                .push(format!("{stem}: blows up, the original's does not"));
        }
    }
    diffs.finish();
}

/// The bodies of the cast that do not blow up when they die (`pdp_bExplodes` 0): the worm and the
/// bosses of chapters 2, 4, 5, 6 and 7.
const NO_BLAST: [&str; 6] = [
    "Animals/Worm",
    "Bosses/ZumZum",
    "Bosses/Kleerofski",
    "Bosses/Dragon",
    "Bosses/Transformer",
    "Bosses/PyramidSlow",
];

/// One shooting process of a machine of `5_2_seasidetownapproaching` (an aircraft, a turret): its id,
/// start distance, the waits before, for the aim and after, and the speed and direct damage of the
/// projectile its first blast launches (`None`: it fires bullets instead).
type MachineShoot = (&'static str, f32, f32, f32, f32, Option<(f32, f32)>);

/// A machine of the level: its parameter file under `Puppets/` and its health on Normal.
struct MachineOracle {
    file: &'static str,
    health: f32,
    shoot: &'static [MachineShoot],
}

const MACHINES: &[MachineOracle] = &[
    MachineOracle {
        file: "Vehicles/Helicopter",
        health: 380.0,
        shoot: &[
            ("ShootBullets", -1.0, 0.0, 0.0, 0.0, None),
            ("ShootRockets", -1.0, 0.5, 0.0, 0.5, Some((25.0, 15.0))),
            ("DropBombs", -1.0, 0.5, 0.0, 0.5, Some((0.0, 0.0))),
        ],
    },
    MachineOracle {
        file: "Vehicles/Fighter01_Mental",
        health: 300.0,
        shoot: &[
            ("Bullets", 100.0, 0.0, 0.0, 2.0, None),
            ("Laser", 100.0, 0.0, 0.0, 2.0, Some((150.0, 5.0))),
            ("Bombs", -1.0, 0.5, 0.0, 0.5, Some((30.0, 0.0))),
        ],
    },
    MachineOracle {
        file: "Vehicles/Fighter02_Mental",
        health: 300.0,
        shoot: &[
            ("Bullets", 300.0, 0.0, 0.0, 3.0, None),
            ("Bombs", 200.0, 0.0, 0.0, 3.0, Some((30.0, 0.0))),
        ],
    },
    MachineOracle {
        file: "Vehicles/HoverFighter",
        health: 500.0,
        shoot: &[
            ("ShootPlayer", -1.0, 0.0, 0.0, 0.0, Some((125.0, 35.0))),
            ("Shoot", -1.0, 0.0, 0.0, 0.0, Some((50.0, 10.0))),
        ],
    },
    MachineOracle {
        file: "Turrets/AutoTurret_Cannon",
        health: 255.0,
        shoot: &[("Shoot", -1.0, 0.0, 0.0, 0.0, Some((0.0, 15.0)))],
    },
    MachineOracle {
        file: "Turrets/AutoTurret_Rocket",
        health: 255.0,
        shoot: &[("Shoot", -1.0, 0.0, 0.0, 0.0, Some((35.0, 5.0)))],
    },
    MachineOracle {
        file: "Vehicles/RollingBall",
        health: 325.0,
        shoot: &[],
    },
    // The flying witch and the levitator of the first levels of chapter 2.
    MachineOracle {
        file: "Enemies/Witch_Flying",
        health: 120.0,
        shoot: &[("Shoot", -1.0, 0.0, 1.0, 1.0, Some((30.0, 10.0)))],
    },
    MachineOracle {
        file: "Enemies/Levitator",
        health: 120.0,
        shoot: &[("Shoot", -1.0, 0.5, 0.0, 0.2, Some((50.0, 10.0)))],
    },
    // The boss of `2_6_bossarena`: two spits that start at 100 m (the slime, 80 m/s, 25) and the
    // needle (100 m/s, 30) that it must stand still to fire, with no wait after (-1).
    MachineOracle {
        file: "Bosses/ZumZum",
        health: 5000.0,
        shoot: &[
            ("FlyByFire", 100.0, 0.0, 0.0, 3.0, Some((80.0, 25.0))),
            ("FlyFire", 100.0, 0.0, 0.0, 3.0, Some((80.0, 25.0))),
            ("FireNeedle", -1.0, 0.5, 0.0, -1.0, Some((100.0, 30.0))),
        ],
    },
    // The boss of `4_4_bossarena`: one fireball (30 m/s, 20), fired from any distance, no waits.
    MachineOracle {
        file: "Bosses/Kleerofski",
        health: 5000.0,
        shoot: &[("Fireball", -1.0, 0.0, 0.0, 0.0, Some((30.0, 20.0)))],
    },
    // The plasma turret of chapter 6, and the boss of `6_5_bossarena`: the cannon ball, the three
    // rockets and the three lasers from any distance with no waits, the air shots from 150 m with
    // 2 s after (and a fly-over from 75 m that launches nothing).
    MachineOracle {
        file: "Turrets/AutoTurret_Plasma",
        health: 255.0,
        shoot: &[("Shoot", -1.0, 0.0, 0.0, 0.0, Some((30.0, 10.0)))],
    },
    MachineOracle {
        file: "Bosses/Transformer",
        health: 100_000.0,
        shoot: &[
            ("Cannon", -1.0, 0.0, 0.0, 0.0, Some((0.0, 30.0))),
            ("Rockets", -1.0, 0.0, 0.0, 0.0, Some((20.0, 50.0))),
            ("Laser", -1.0, 0.0, 0.0, 0.0, Some((80.0, 20.0))),
            ("FlyOver", 75.0, 0.0, 0.0, 2.0, None),
            ("Fly_FireCannon", 150.0, 0.0, 0.0, 2.0, Some((0.0, 30.0))),
            ("FlyByLaser", 150.0, 0.0, 0.0, 2.0, Some((80.0, 20.0))),
        ],
    },
    // The little flier the boss's flies spawner makes, the giant worms of `2_5_land_of_giants`
    // (one bullet of 5 a shot) and the harmless flies of the same level.
    MachineOracle {
        file: "Enemies/ZumZumFly",
        health: 10.0,
        shoot: &[],
    },
    MachineOracle {
        file: "Animals/Worm",
        health: 100.0,
        shoot: &[("Shoot", -1.0, 0.0, 0.0, 0.0, None)],
    },
    // The Zixie that stroll about `2_4_woodstock` (no weapon: the behavior has no states).
    MachineOracle {
        file: "NPCs/Zixie_M",
        health: 20.0,
        shoot: &[],
    },
    MachineOracle {
        file: "Animals/Fly",
        health: 140.0,
        shoot: &[
            ("ShootSpit", -1.0, 0.5, 0.0, 0.5, Some((30.0, 5.0))),
            ("ShootHands", -1.0, 0.5, 0.0, 0.5, Some((30.0, 10.0))),
            ("ShootButt", -1.0, 0.5, 0.0, 0.5, Some((30.0, 5.0))),
        ],
    },
];

/// The levels whose machines are checked.
const MACHINE_LEVELS: [&str; 19] = [
    "5_2_seasidetownapproaching",
    "2_1_swamp",
    "2_2_deserted_base",
    "2_4_woodstock",
    "2_5_land_of_giants",
    "2_6_bossarena",
    "4_4_bossarena",
    "6_1_compound",
    "6_2_military_base",
    "6_3_snow_base",
    "6_4_alliance_headquarters",
    "6_5_bossarena",
    "7_1_city_part_i",
    "7_2_city_part_ii",
    "7_3_arenas_desertstadium",
    "7_4_arenas_junglestadium",
    "7_5_arenas_lavastadium",
    "7_6_city_part_iii",
    "7_7_mental",
];

/// The aircraft, turrets and balls the spawners of `5_2_seasidetownapproaching` make have the
/// health and the shooting processes of their files, and every machine of the table is placed.
#[test]
fn the_machines_of_the_seaside_and_swamp_levels_match_the_originals_numbers() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = discover_levels(&vfs).unwrap();
    let mut diffs = Diffs::default();
    let mut made = 0;
    let mut with_brain = 0;
    let mut placed = std::collections::BTreeSet::new();
    for level in MACHINE_LEVELS {
        let info = levels
            .iter()
            .find(|l| l.id.eq_ignore_ascii_case(level))
            .expect("the level");
        let mut world = GameplayWorld::new();
        world.spawn_level(&vfs.read(&info.wld).unwrap()).unwrap();
        placed.extend(world.puppet_kinds().into_iter().map(|(p, _)| p));
        let effective = Effective::new(
            DifficultyTable::PC.get(Difficulty::Normal),
            &CoopScaling::NONE,
            1,
        )
        .unwrap();
        world.set_spawn_effective(effective);
        let spawners: Vec<_> = world.spawner_ids().collect();
        for spawner in spawners {
            world.trigger_spawner_simple(spawner, &effective);
        }
        for _ in 0..100 {
            world.think_spawners(0.1);
        }
        world.resolve_enemy_attacks(&vfs, &AiProfile::default());

        for puppet in world.alive_puppets() {
            let Some(path) = puppet.params_path.as_deref() else {
                continue;
            };
            let Some(m) = MACHINES
                .iter()
                .find(|m| path == format!("{DB}/Puppets/{}.ep", m.file))
            else {
                continue;
            };
            made += 1;
            let name = m.file;
            diffs.check(format!("a {name}'s health"), puppet.health, m.health);
            let Some(brain) = puppet.brain.as_ref() else {
                continue;
            };
            with_brain += 1;
            for &(id, start, before, aim, after, projectile) in m.shoot {
                let Some(s) = brain.attacks.shoot_named(id) else {
                    diffs.0.push(format!("{name}: no shooting process {id}"));
                    continue;
                };
                diffs.check(
                    format!("{name} {id} start distance"),
                    s.start_distance,
                    start,
                );
                diffs.check(format!("{name} {id} wait before"), s.wait_before, before);
                diffs.check(format!("{name} {id} aim time"), s.aim_time, aim);
                diffs.check(format!("{name} {id} wait after"), s.wait_after, after);
                match (&s.projectile, projectile) {
                    (Some(p), Some((speed, direct))) => {
                        diffs.check(
                            format!("{name} {id} projectile speed"),
                            p.flying_speed,
                            speed,
                        );
                        diffs.check(
                            format!("{name} {id} projectile damage"),
                            p.direct_damage.at_zero,
                            direct,
                        );
                    }
                    (None, None) => {}
                    (Some(_), None) => diffs
                        .0
                        .push(format!("{name} {id}: launches, original fires bullets")),
                    (None, Some(_)) => diffs.0.push(format!("{name} {id}: launches nothing")),
                }
            }
        }
    }
    println!("{made} machines checked, {with_brain} with a brain");
    assert!(made > 10, "the level makes its machines ({made} checked)");
    for m in MACHINES {
        if !placed.contains(&format!("{DB}/Puppets/{}.ep", m.file)) {
            diffs
                .0
                .push(format!("{} is not in the level any more", m.file));
        }
    }
    diffs.finish();
}

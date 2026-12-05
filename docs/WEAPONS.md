# Player weapons: parity with the original

Roadmap task T09-015 (the umbrella line "one task per weapon") keeps this page. It says, per player weapon, what the game does like the original, what it does not, and where the numbers come from. Prose and numbers only; the specs are `re/weapons.md`, `re/weapon-runtime-behaviour.md`, `re/weapon-timing.md`, `re/projectile-launch.md`, `re/projectile-classes.md`, `re/hitscan-shot.md` and `re/weapon-view.md`. Where this page differs from a spec, the decompiled classes and the retail data win, and the difference is named.

## How a shot works here

- **Timing.** One state machine per held weapon (`ss2_game::weapon_state`), driven by the fire key: the shot period is `lerp(min recoil, max recoil, fire power)` from the weapon's file, or the length of the model's `Fire` animation when the minimum is 0 (the sniper in single player). Bring-up, put-down, boring and reload wait for model animations. The model lengths are read once when a weapon is first held (`ss2_game::weapon_data`), never in a tick.
- **Bullets** (`ss2_game::hitscan`): one ray per pellet, the pellet pattern and scatter of the file, the damage truncated toward zero.
- **Projectiles** (`ss2_game::projectile`): launched at `lerp(launch velocity min, max, charge)` or the file's own speed, flown against the level geometry, exploding on a touch, on a puppet or at the end of the life time; the direct and splash damage are pairs interpolated by the fire power.
- **Homing** (new in T09-015): a projectile whose file says `PF_SEEK_TARGET` looks for a hostile puppet every `bp_fSeekFrequency` seconds inside its seeking cone and range, scored by angle and distance, then turns towards it by at most `turn rate x step`.

## Audit

State after T09-015's first pull request. "Parity" means the numbers and the rules of the original are in and tested; the open items are named in `roadmap/T09-gameplay.md` as `T09-015g` onwards.

| Index | Weapon | State | What the original does, and what is still different |
|---|---|---|---|
| 0 | Circular saw | **parity** (T09-015g), contact effect open | Spins up in 0.6 s (down in 0.8 s; a new press starts from the speed left), then cuts every 0.05 s while the trigger is held, free of ammunition. A cut is three thin rays: to the point 3 m ahead and to the points 2 m left and right of it. Each ray that meets something does 10 damage (20 in deathmatch: 200 or 400 a second, set by the entity's constructor, no data member), cutting type, so up close all three hit. The view shakes (3 cm times 0.85 when the middle ray meets something, 0.2 through air). Engine start, loop and stop and cutting start, loop and stop are the file's own sounds. The impulse of 1 is reported but nothing takes it. The blades weapon file exists (projectile 100 m/s, 50 direct) but nothing in the retail game can hold it, so nothing throws blades. Open: the `ChainSaw` effect and sound of the material touched, and the turning chain (follow-ups). |
| 1 | Zap gun | **parity** (T09-015a) | Charges 0.8 s (a tap is power 0, a charge power 1: discrete), fires itself at 1.1 s. Bolt speed `lerp(40, 25, power)`, direct damage 14 or 80, no splash, plasma damage, homes in a 10 degree cone out to 75 m at 45 degrees a second aiming 0.8 of the way ahead of a moving target. Free of ammunition. Recoil 0.25 s or 0.5 s. |
| 2 | Auto shotgun | parity | 7 pellets of 12 (10 in deathmatch), 1 shell a shot, period 1.0 s (0.819). Measured on the original by T01-433 (period and ammunition). |
| 3 | Double shotgun | parity | 14 pellets of 12 (7), 2 shells, period 1.3 s (1.078); measured by T01-433. |
| 4 | Uzi | parity, dual wield open | 10 damage (13), 0.12 s (0.2 s), 1 bullet. The doubled pair is `T09-037`. |
| 5 | Minigun | parity, sounds open | Barrel spins up 0.5 s to 550 degrees a second; shots only once at full speed, every 0.035 s (0.1 s), 10 damage (12); spin-down 1.5 s, and a new press starts from the speed left (T09-015g). Its spin, click and fire loops are `T06-030`. |
| 6 | Rocket launcher | parity | 60 m/s, direct 50, splash 80 with a 4 m hot spot and 10 m fall-off, period 0.6 s (0.665 s). New: the player's own splash hurts the player (below). The wall test that moves a muzzle behind a wall, and the explosion's push, are `T09-015j` and `T09-122`. |
| 7 | Grenade launcher | **partial** | Charge 0.5 s sets the speed `lerp(10, 130)`, fire power 0, direct 35, splash 100. New: it bounces off the level during its first 1.5 s instead of flying through it, and bursts on a puppet at once. Open: the bounce itself (restitution comes from the physics materials in the original; here a fixed 0.5 and 8 bounces) and the 1.5 s fuse shape, `T09-015j`. |
| 8 | Plasma rifle | **parity** (T09-015e) | 100 m/s, direct 35 (15), no splash, 0.15 s (0.1 s). New: the ray homes (cone 10 degrees, 40 m, 40 degrees a second), which the earlier code did not do. The ampule animation is cosmetic. |
| 9 | Klodovik gun | **parity** (T09-015b) | 25 m/s plus the shooter's velocity, direct 600, splash 100 with an 8 m hot spot and 16 m fall-off, homes (cone 45 degrees, 60 m, 75 degrees a second), bounces off the level and bursts on a puppet, 6 s life, period 1.0 s, 1 Klodovik a shot. |
| 10 | Cannon | **partial** | Charge 1.25 s, speed `lerp(40, 140)`, fire power = the charge, direct `600..700` (deathmatch `0..750`), splash 100. Same bounce question as the grenade launcher (`T09-015j`). |
| 11 | Serious Bomb | **parity** (T09-015d) | One bomb a shot; the fuse is the model's `Fire` animation (2.033 s) and the weapon cannot be switched away while it burns; then every living puppet is hit by an instant-kill blow of type serious bomb. Open: the white-out glare, the sound, the boss rule (`T09-015k`). |
| 12 | Colt | parity | 10 damage (15), 0.5 s, a magazine of 6 and a reload. |
| 13 | Sniper | **parity** (T09-015i) | 75 damage (25), 300 (150) zoomed; the right mouse button toggles the zoom, which ramps the main view's field of view from 0.5 to 0.25 of its value over 0.8 s (to 1/6 over 1.0 s in deathmatch), the weapon model is hidden while zoomed and a put-down zooms out. Open: the scope overlay, the zoom sound and the hidden crosshair (`T09-015m`). |
| 15 | Beam gun | **missing** | A continuous beam: 14 damage (7) every 0.05 s within range; the miss effect and the looping model are cosmetic. Nothing fires here. `T09-015h`. |
| 16 | Flamer | **parity** (T09-015c) | A flame every 0.1 s at 30 m/s plus the shooter's velocity, 6 heat damage, 1 s life, 1 napalm a shot; a puppet it touches burns: one flame per hit (at most 5, renewed when full), 5 damage a second while a flame lives (4 s), the fire itself ends after 7.5 s. The fire and burning sound are cosmetic and not wired. |

## Own explosions hurt the player

A projectile's splash reaches its own owner scaled by the file's `bp_fRangeDamageOwnerMultiplier`: rocket 0.5 (1.0 in deathmatch), grenade 0.25, cannon ball 0.2, Klodovik 0.1, plasma ray and zap bolt 1.0. The distance is measured from the eye; the direct-hit term never applies, the player is not something a projectile touches. The push of the explosion (`T09-122`) is not in yet.

## What was verified how

- By unit test on the numbers: the saw's rays, damage, volume edges, shake and held trigger (`circular_saw_tests.rs`) and its sound rules (`weapon_loops_tests.rs`), the seek search and the turn (`projectile_tests.rs`), the flame arithmetic (`flames_tests.rs`), the owner splash and the bomb and flame through a whole play session (`play_tests.rs`).
- The saw on the retail files (data-gated): its volume, six sounds, timing and blades projectile (`circular_saw_tests.rs`); a held trigger killing a puppet through a play session (`play_tests.rs`); in the app on a null sound device, the target losing health and both sound sources playing (`app_sound_tests.rs`, nobody listened); offscreen frames with a Kleer in `1_1_jungle` (`weapon_frames_tests.rs`).
- By data-gated test on the retail files: every number in the table above for the zap gun, Klodovik gun, flamer and plasma rifle projectiles (`projectile_data_tests.rs`), the launch velocity and shooter velocity of each through the real dispatch (`weapon_fire_tests.rs`), and the bomb's fuse through the real weapon machine (`weapon_switch_tests.rs`).
- Not run against the original: nothing here was compared with a live capture. The numbers come from the weapon and projectile files; the rules (the seek search and turn, the collision rule, the bomb, the saw's cut and sounds) from the decompiled classes `CBaseProjectileEntity`, `CSeriousBombWeaponEntity`, `CCircularSawWeaponEntity` and the weapon entities' `OnFire`; the saw's damage expression and the constants of its shake were read from the machine code.

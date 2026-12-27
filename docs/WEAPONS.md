# Player weapons: parity with the original

Roadmap task T09-015 (the umbrella line "one task per weapon") keeps this page. It says, per player weapon, what the game does like the original, what it does not, and where the numbers come from. Prose and numbers only; the specs are `re/weapons.md`, `re/weapon-runtime-behaviour.md`, `re/weapon-timing.md`, `re/projectile-launch.md`, `re/projectile-classes.md`, `re/hitscan-shot.md` and `re/weapon-view.md`. Where this page differs from a spec, the decompiled classes and the retail data win, and the difference is named.

## How a shot works here

- **Timing.** One state machine per held weapon (`ss2_game::weapon_state`), driven by the fire key: the shot period is `lerp(min recoil, max recoil, fire power)` from the weapon's file, or the length of the model's `Fire` animation when the minimum is 0 (the sniper in single player). Bring-up, put-down, boring and reload wait for model animations. The model lengths are read once when a weapon is first held (`ss2_game::weapon_data`), never in a tick.
- **Bullets** (`ss2_game::hitscan`): one ray per pellet, the pellet pattern and scatter of the file, the damage truncated toward zero.
- **Projectiles** (`ss2_game::projectile`): launched at `lerp(launch velocity min, max, charge)` or the file's own speed, flown against the level geometry, exploding on a touch, on a puppet or at the end of the life time; the direct and splash damage are pairs interpolated by the fire power.
- **Homing** (new in T09-015): a projectile whose file says `PF_SEEK_TARGET` looks for a hostile puppet every `bp_fSeekFrequency` seconds inside its seeking cone and range, scored by angle and distance, then turns towards it by at most `turn rate x step`.

## Audit

State after T09-015's first pull request. "Parity" means the numbers and the rules of the original are in and tested; the open items are named in `roadmap/T09-gameplay.md` as `T09-015j` onwards.

| Index | Weapon | State | What the original does, and what is still different |
|---|---|---|---|
| 0 | Circular saw | **parity** (T09-015g) | Spins up in 0.6 s (down in 0.8 s; a new press starts from the speed left), then cuts every 0.05 s while the trigger is held, free of ammunition. A cut is three thin rays: to the point 3 m ahead and to the points 2 m left and right of it. Each ray that meets something does 10 damage (20 in deathmatch: 200 or 400 a second, set by the entity's constructor, no data member), cutting type, so up close all three hit. The view shakes (3 cm times 0.85 when the middle ray meets something, 0.2 through air). Engine start, loop and stop and cutting start, loop and stop are the file's own sounds. What the middle ray touches plays its material's `ChainSaw` effect and sound (the level and puppets; a door, mover or prop has no material, `T04-057`). The impulse of 1 is reported but nothing takes it. The blades weapon file exists (projectile 100 m/s, 50 direct) but nothing in the retail game can hold it, so nothing throws blades. Open: the turning chain (`T09-155`). |
| 1 | Zap gun | **parity** (T09-015a) | Charges 0.8 s (a tap is power 0, a charge power 1: discrete), fires itself at 1.1 s. Bolt speed `lerp(40, 25, power)`, direct damage 14 or 80, no splash, plasma damage, homes in a 10 degree cone out to 75 m at 45 degrees a second aiming 0.8 of the way ahead of a moving target. Free of ammunition. Recoil 0.25 s or 0.5 s. |
| 2 | Auto shotgun | parity | 7 pellets of 12 (10 in deathmatch), 1 shell a shot, period 1.0 s (0.819). Measured on the original by T01-433 (period and ammunition). |
| 3 | Double shotgun | parity | 14 pellets of 12 (7), 2 shells, period 1.3 s (1.078); measured by T01-433. |
| 4 | Uzi | parity | 10 damage (13), 0.12 s (0.2 s), 1 bullet. One in each hand (`T09-037`, below). |
| 5 | Minigun | parity, sounds open | Barrel spins up 0.5 s to 550 degrees a second; shots only once at full speed, every 0.035 s (0.1 s), 10 damage (12); spin-down 1.5 s, and a new press starts from the speed left (T09-015g). Its spin, click and fire loops are `T06-030`. |
| 6 | Rocket launcher | parity | 60 m/s, direct 50, splash 80 with a 4 m hot spot and 10 m fall-off, period 0.6 s (0.665 s). New: the player's own splash hurts the player (below). The wall test that moves a muzzle behind a wall, and the explosion's push, are `T09-015j` and `T09-122`. Its screen shows the rocket and counts it down after a shot (`T09-890`). |
| 7 | Grenade launcher | **partial** | Charge 0.5 s sets the speed `lerp(10, 130)`, fire power 0, direct 35, splash 100. New: it bounces off the level during its first 1.5 s instead of flying through it, and bursts on a puppet at once. Open: the bounce itself (restitution comes from the physics materials in the original; here a fixed 0.5 and 8 bounces) and the 1.5 s fuse shape, `T09-015j`. Its screen and the grenade in its tube follow the shot (`T09-890`). |
| 8 | Plasma rifle | **parity** (T09-015e) | 100 m/s, direct 35 (15), no splash, 0.15 s (0.1 s). New: the ray homes (cone 10 degrees, 40 m, 40 degrees a second), which the earlier code did not do. The ampule animation is cosmetic. |
| 9 | Klodovik gun | **parity** (T09-015b) | 25 m/s plus the shooter's velocity, direct 600, splash 100 with an 8 m hot spot and 16 m fall-off, homes (cone 45 degrees, 60 m, 75 degrees a second), bounces off the level and bursts on a puppet, 6 s life, period 1.0 s, 1 Klodovik a shot. |
| 10 | Cannon | **partial** | Charge 1.25 s, speed `lerp(40, 140)`, fire power = the charge, direct `600..700` (deathmatch `0..750`), splash 100. Same bounce question as the grenade launcher (`T09-015j`). |
| 11 | Serious Bomb | **parity** (T09-015d) | One bomb a shot; the fuse is the model's `Fire` animation (2.033 s) and the weapon cannot be switched away while it burns; then every living puppet is hit by an instant-kill blow of type serious bomb. The white-out glare, the sound and the boss rule are `T09-015k`; the lighter's flame and the spark on the fuse `T09-890`. |
| 12 | Colt | parity | 10 damage (15), 0.5 s, a magazine of 6 and a reload each. One in each hand (`T09-037`, below). |
| 13 | Sniper | **parity** (T09-015i) | 75 damage (25), 300 (150) zoomed; the right mouse button toggles the zoom, which ramps the main view's field of view from 0.5 to 0.25 of its value over 0.8 s (to 1/6 over 1.0 s in deathmatch), the weapon model is hidden while zoomed and a put-down zooms out. The scope overlay (mask, wheel, LED, zoom and distance readouts), the zoom sound at the end of the ramp and the hidden crosshair are in (T09-015m); the readouts show the distance to the first surface the view ray meets and the wheel takes the aimed puppet's health colour (T09-323); open: the wheel's real turn, the readouts' format and font and the deathmatch zoom in play (`T09-365`). |
| 15 | Beam gun | **parity** (T09-015h), beam not drawn | The part spins up 0.25 s (0.5 s; down 0.75 s, 3 s), then the beam comes on and ticks at once and every 0.05 s: 14 damage (7), plasma type, to everything on a 100 m (50 m) line with a 0.1 m radius, through up to 4 puppets and breakable props, ending at a wall or door. One plasma every 0.1 s and one more on release (noticed at the next tick). What is met plays its material's `BeamHit` effect and sound; a beam that meets nothing plays `Beam_NoHit.pfx` at its end. Start, loop and stop sounds are the view model's `FireStart`, `Fire`, `FireStop` events. Stand-ins: the thick ray is five thin ones; a prop's piercing resilience is taken to be its model's health. Open: the beam model itself is not drawn (`T09-156`). |
| 16 | Flamer | **parity** (T09-015c) | A flame every 0.1 s at 30 m/s plus the shooter's velocity, 6 heat damage, 1 s life, 1 napalm a shot; a puppet it touches burns: one flame per hit (at most 5, renewed when full), 5 damage a second while a flame lives (4 s), the fire itself ends after 7.5 s. The fire and burning sound are cosmetic and not wired. |

## Two weapons (T09-037)

The Uzi and the Colt are held one in each hand whenever they are chosen, with no key and no pickup. The left one is
the right one's picture mirrored. Both draw from the same ammunition, and each Colt has its own magazine. They share
the trigger and take turns, the right one first: the second starts 0.25 s (Colt) or 0.08 s (Uzi) later and a held
trigger keeps that phase (so the Uzis, 0.12 s each, fire in uneven pairs).

**Combo weapons** (any weapon in each hand) are a session option of the original, off by default; here
`ss2-app --combo-weapons` or the "Combo weapons" row of the Options menu (also `combo_weapons = true` in
`settings.toml`; the row works at once, mid-level). With it, **Z** switches combo wielding on and off, holding **Left Alt** makes the number
keys and the wheel choose the left hand's weapon (never the Serious Bomb), and while combo wielding is on each
hand has its own fire button: with the mouse the left button fires the left hand and the right button the right one, on a gamepad
the right trigger the right hand and the left trigger the left one. "Flip fire buttons" in Options, Game swaps them (on, as in a new
profile of the original; T09-891). A second row of ammunition shows left of the first
when the two weapons use different kinds. The weapon list leaves out the Serious Bomb's key while the left hand
is being chosen. The saw's, the minigun's and the beam's sounds and the charge sound have sources for each hand. The
combo weapons pickup is not made: no level places one (`docs/re/weapon-pickups.md` section 5).

A projectile (rocket, grenade, plasma, zap, Klodovik, cannon, flame) leaves from the barrel of the weapon that fires
it, so a left weapon's leaves from the left; if the barrel is behind a wall the projectile starts half a metre in
front of the wall. Hitscan shots, the saw and the beam still start at the eye (a stand-in: the original starts them at
the barrel too).

## Choosing a weapon (T09-185, T09-186)

- A number key `1` to `9` belongs to fixed weapons (two to a key: a second press toggles); next and previous walk the
  strength order over the weapons that can fire (mouse wheel, `B` and `V`, or the shoulder buttons of a gamepad).
  The keys `B`, `V` and the shoulder buttons act when they are **released**, as the original's do; the wheel at
  once. "Toggle last weapon" goes back to the weapon chosen before the present one (if it can fire); it has no key
  in the original and none here until you bind one.
- **Rebinding.** `bindings.toml` next to `settings.toml` holds a table `[actions]`; an action it names replaces that
  action's default bindings, an empty list unbinds it. The actions are `weapon_slot_1` to `weapon_slot_9`,
  `next_weapon`, `previous_weapon` and `toggle_last_weapon`; a binding is `{ Key = "Q" }`, `{ Mouse = "Forward" }` or
  `{ GamepadButton = "RightBumper" }` (the names of `ss2_platform_api::KeyCode`, `MouseButton`, `GamepadButton`).
  `revision` over the table says which standard bindings the file knows; one without it gets the later ones where they are free.
  There is no screen for it yet.
- **The weapon list** comes up for two seconds at a change. The profile option "weapons list" picks its form:
  **horizontal** (default; nine columns across the top) or **vertical** (one frame per owned weapon at the right
  edge, the strongest at the bottom, the ammunition gauge at the frame's right). Here the option is
  `vertical_weapons_list` of `settings.toml` (`--set vertical_weapons_list=on`) and a row of the Options menu.
- **The radial weapon menu** (`WeaponRing`, `WeaponArrow`) is **not ported because the retail game never shows it**:
  the original asks for it after next or previous is held for a quarter of a second, but the call that opens it is an
  empty function, so a held key only waits for its release. The code that draws it and chooses with the movement keys
  is in the game, unreachable.

## Ammunition rules and the empty weapon (T09-774)

- A weapon that cannot fire changes to the first owned weapon of the original's favourites that can (plasma rifle, minigun, uzi, double and auto shotgun, rocket and grenade launcher, cannon, zap gun, Colt), else to the strongest one. The Serious Bomb is not a favourite.
- With an enemy multiplier above 1 every ammunition cap and every amount picked up is that many times larger. With infinite ammunition no weapon needs or spends any (hand grenades still do).
- With rocket jumping on, the player's own blast also throws him while he looks more than 0.6 radians down. The limit and the three-quarter share are the original's; the impulse is a stand-in (the one a blast gives a prop, over the player's 100 kg).

## Own explosions hurt the player

A projectile's splash reaches its own owner scaled by the file's `bp_fRangeDamageOwnerMultiplier`: rocket 0.5 (1.0 in deathmatch), grenade 0.25, cannon ball 0.2, Klodovik 0.1, plasma ray and zap bolt 1.0. The distance is measured from the eye; the direct-hit term never applies, the player is not something a projectile touches. The push of the explosion (`T09-122`) is not in yet.

## What was verified how

- By unit test on the numbers: the beam's reach, piercing, damage and held trigger (`beam_gun_tests.rs`) and its sound sources (`weapon_loops_tests.rs`), the saw's rays, damage, volume edges, shake and held trigger (`circular_saw_tests.rs`) and its sound rules (`weapon_loops_tests.rs`), the seek search and the turn (`projectile_tests.rs`), the flame arithmetic (`flames_tests.rs`), the owner splash and the bomb and flame through a whole play session (`play_tests.rs`).
- The beam gun on the retail files (data-gated): its numbers, effects and timing (`beam_gun_tests.rs`); a held trigger through a play session with plasma and the miss effect (`play_tests.rs`); in the app on a null sound device (`app_sound_tests.rs`, nobody listened); offscreen frames in `1_1_jungle` (`weapon_frames_tests.rs`).
- The saw on the retail files (data-gated): its volume, six sounds, timing and blades projectile (`circular_saw_tests.rs`); a held trigger killing a puppet through a play session (`play_tests.rs`); in the app on a null sound device, the target losing health and both sound sources playing (`app_sound_tests.rs`, nobody listened); offscreen frames with a Kleer in `1_1_jungle` (`weapon_frames_tests.rs`).
- By data-gated test on the retail files: every number in the table above for the zap gun, Klodovik gun, flamer and plasma rifle projectiles (`projectile_data_tests.rs`), the launch velocity and shooter velocity of each through the real dispatch (`weapon_fire_tests.rs`), and the bomb's fuse through the real weapon machine (`weapon_switch_tests.rs`).
- Not run against the original: nothing here was compared with a live capture. The numbers come from the weapon and projectile files; the rules (the seek search and turn, the collision rule, the bomb, the saw's cut and sounds) from the decompiled classes `CBaseProjectileEntity`, `CSeriousBombWeaponEntity`, `CCircularSawWeaponEntity`, `CBeamGunWeaponEntity` and the weapon entities' `OnFire`; the saw's damage expression and the constants of its shake, and the beam's damage expression, its ray walk and the start of its loop sound, were read from the machine code.

# Adding an entity class, a weapon or an enemy

For contributors. The entity model itself is in [ENTITIES.md](ENTITIES.md), the weapons in [WEAPONS.md](WEAPONS.md). All
paths below are under `crates/`.

First decide what is new. A level places **records**: a class name and named members. Numbers and references come from
the player's own data (`.wld`, `.ep`, `.cb`). Code is only needed for a class or a behaviour the engine does not have.
Read the original's behaviour as [CLEANROOM.md](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/CLEANROOM.md) allows,
and write it down in `docs/re/` when others will need it.

## An entity class

The gameplay crate does not use the `Behavior` trait of `ss2-sim`. A class is registered for its **record bindings**;
its runtime state is a struct in a map on `GameplayWorld`, stepped from the play loop. Placed props (`SPropEntity`,
`ss2-game/src/entities_props.rs`) are a complete example.

1. **Register** it in `register` (`ss2-game/src/entities.rs`): a `ClassDesc` (`base_desc`) with its properties and a
   `ClassSpec` (`bind_common`) with a `MemberKey` for each bound member. Add its `ClassId` to `GameClasses`. A record
   of an unregistered class becomes a placeholder, counted in `SpawnReport::unknown`.

```rust
let thing = {
    let desc = base_desc("SThingEntity").property(PropertyDesc::new("delay", PropertyType::F32));
    let spec = bind_common(ClassSpec::new(desc))
        .bind("delay", MemberKey::named("SThingProperties", "3"));
    classes.register(spec)?
};
```

2. **Build the runtime** in `GameplayWorld::spawn_records` (`registry.is_a(class, self.classes.thing)`). Read what the
   property system has no type for straight from the record.
3. **Put the code** in a new `ss2-game/src/entities_<name>.rs` module, not in `entities.rs`.
4. **Load data** in a `resolve_*` pass called from `GameplayWorld::resolve_enemy_attacks`, where the `Vfs` is at hand.
5. **Step it** from `PlaySession::update` (`ss2-game/src/play.rs`), with the tick's `dt`. No wall clock, no
   `HashMap`/`HashSet` in sim-safe crates.
6. **React to triggers and scripts**: a `GameEvent::Trigger` whose target is yours (`entities.rs`, where events are
   delivered; an unhandled class is counted), and named events if scripts use them.
7. **Spawners**: if a spawner can make it, look at `entities_spawners.rs` (templates, `is_dormant_template`).
8. **Save**: state that play changes must be on `GameplayWorld` or in the save. Every new saved field needs
   `#[serde(default)]`. The test `a_save_without_a_field_still_loads` checks that for a session and a world, not for a
   level's entities: for your runtime struct, write a test of your own (`ss2-app/src/save_round_trip_tests.rs` round
   trips a real level and needs the game).
9. **Co-op**: the host decides. If a client must see the change, it has to be replicated (`entities_replica*.rs`,
   `coop_replication.rs`). Say in the PR if it is not.
10. **Draw and sound** in `ss2-app` (for example `item_render.rs`, `door_render.rs`, `puppet_render.rs`). `ss2-game`
    has no GPU.

A **pickup** is smaller: add the class name to `ITEM_LEAVES` (`entities.rs`) and its effect to `effect_for_class`
(`items.rs`).

## A weapon

The original's weapons are a fixed set, addressed by `WeaponIndex`. Adding one means adding a row to every table that
is indexed by it:

| Where (`ss2-game/src/`) | What |
|---|---|
| `weapon_data.rs` `WEAPON_STEMS` | name of its `.ep` files (parameters and rendering) |
| `weapon_data.rs` `WEAPON_FIXED`, `WEAPON_SLOT_COUNT` | ammunition, cost, cap, charging, spin-up |
| `weapon_data.rs` `AmmoKind`, `AMMO_KIND_COUNT`, `AmmoKind::ALL`, `ammo_cap` | only for a new ammunition kind |
| `weapon_fire.rs` `fire_kind` | hitscan, projectile or its own path |
| `hitscan_data.rs` (`ray_radius`), `projectile_data.rs` | the shot's data |
| `combat_fx.rs` `trail_moves` | tracers of a hitscan weapon |
| `weapon_slots.rs` `WEAPON_SLOTS` | the number key it is on |
| `weapon_switch.rs` `STRENGTH_ORDER` | automatic switching |
| `auto_aim.rs` `weapon_supports` | whether auto-aim works with it |
| `items.rs` `effect_for_class` | its pickup, and `ITEM_LEAVES` |

In `ss2-app/src/`: `viewmodel.rs` (first-person model), `muzzle.rs` (muzzle flash), `hud_assets.rs` `WEAPON_FILES`
(icon), `hud_view.rs` (name), `weapon_loops.rs` and `game_sound.rs` (sounds), `level_preload.rs` loads every entry of
`WEAPON_STEMS` by itself. A weapon with its own state (the sniper's zoom, the beam, the saw) has its own module; follow
`sniper_zoom.rs`.

## An enemy

Most enemies need **no new class and often no code**. A placed puppet is one of the five movement classes in
`PUPPET_LEAVES` (`entities.rs`). What it is comes from the two files its record names:

- the parameters `.ep` (`en_pppPuppetParams`): model, attacks, score;
- the behaviour `.cb` (`en_pcbCharacterBehavior`): states, distance bands, movers, actions.

Health, armour and alignment come from the record itself (`SPuppetEntity`), not from the `.ep`.

So try the level first and look at what is missing:

1. **It spawns and draws.** `ss2-app/src/puppet_render.rs` follows the `.ep` to the model. A puppet whose model does
   not load is a debug box.
2. **It moves.** Movers are compiled in `behavior.rs` and run by the movement modules (`motion.rs`, `steer.rs`,
   `tactics.rs`).
3. **It attacks.** Melee blows and shots come from the `.ep` (`enemy_attacks.rs`), projectiles from
   `enemy_bullets.rs` and `projectile.rs`.
4. **Its actions run.** Every action class `ss2-format-cb` knows is run. One it does not know is
   `ActionKind::Unknown`, and `brain::resolve_action` answers `Unsupported`. A new one is parsed in `ss2-format-cb`,
   run in `action_run.rs`, and specified from [behavior-action-classes](https://github.com/Ihor-Ihorevych/SS2RS/blob/main/docs/re/behavior-action-classes.md).
5. **A new movement class** goes into `PUPPET_LEAVES` and needs its own step, like `turret.rs` or `hover.rs`.

## Tests and checks

- One unit test per behaviour, without game data: build records by hand
  (`Record::new(1, "SThingEntity").member(..)`), call `spawn_records` on `GameplayWorld::new()`, step, assert.
  `ss2_sim::scenario` ([SCENARIOS.md](SCENARIOS.md)) helps with timing.
- A test that needs the game starts with `ss2_testkit::require_game_data!()`.
- `cargo fmt --all --check`, `cargo clippy -p ss2-game --all-targets -- -D warnings`,
  `cargo test -p ss2-game --lib <filter>`, `cargo check -p ss2-app --all-targets`, `cargo xtask guard`.
- Say in the PR what is a stand-in and what was not compared with the original.

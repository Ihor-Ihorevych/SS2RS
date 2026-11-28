# The entity model

`ss2-sim` (T08-002) gives entities behaviour on top of the data contract of RFC 0009 (`World`, `ClassRegistry`, properties). It is
engine-generic: the game's classes are registered by gameplay code (T09). The boundary is RFC 0014. Everything is sim-safe: ordered maps
and vectors, no clock.

```rust
let mut classes = Classes::new();                       // holds only the placeholder class
let thing = classes.register(
    ClassSpec::new(ClassDesc::new("SThing").property(PropertyDesc::new("health", PropertyType::F32)))
        .bind("health", MemberKey::named("SThingProperties", "ep_fHealth"))   // by name
        .behavior(|_record| Box::new(Thing::default())),                     // init / step / think / destroy
)?;
let mut model = EntityModel::simple(classes, 60);
let report = model.spawn_records(&ss2_sim::wld_records::world_records(&wld_bytes)?);
EntityModel::register_systems(sim.schedule_mut())?;    // or model.tick(&ctx) by hand
```

## Parts

- **Storage.** `EntityId` is an index plus a generation; the world (`SimpleWorld` today, a faster store behind the same `World` trait later)
  reuses free slots lowest first, so the same calls give the same handles. The model keeps a creation-ordered list of entities next to it.
- **Classes** (`Classes`, `ClassSpec`): the schema (a `ClassDesc`), **record bindings** (`MemberKey::named(owner, name)`, `MemberKey::any(name)`, or
  `MemberKey::at(owner, index)` for a class that declares one name twice) and an optional constructor of the class's `Behavior`. A class inherits its
  parent's bindings and constructor unless it gives its own; one without a constructor is inert data. A binding to a property the class does not
  have is refused at registration.
- **Records** (`Record`): a class name and qualified members (declaring class, name, value), base class first, the shape of a `.wld` entity and its
  property record and of an `.ep` root object. `wld_records::world_records` makes one record per entity of a world's entity list (`CWorld.1`), in that
  order: the entity object's members, then its property record's, the parent record (`CEntityProperties.5`), the name (`.4`) and the placement (`.3`).
  **The placement of a record with a parent is relative to the parent**: checked on the retail data, where parent × placement equals the world
  placement of the entity's renderable for 94 of 94 child static models of `2_3_Branchester`.
- **Spawning from records** (`EntityModel::spawn_records`): one entity per record in record order, bound properties converted to the property type
  (integers range-checked; a member that is missing or does not fit leaves the default and is counted), then parents, then entity references between
  records. **A record of an unregistered class becomes a placeholder** (`engine.Placeholder`, which keeps the class name and record id) and is counted
  in `SpawnReport::unknown`; nothing here is fatal.
- **Lifecycle.** `spawn` → `init` → `step` every tick → `destroy`. One tick: (1) `init` of everything spawned since the last tick, in spawn order
  (what an `init` spawns is initialised in the same loop); (2) `step` of every initialised entity in creation order (`main-loop.md` 5.1);
  (3) the think queue drained for this tick; (4) **destroys requested during the tick happen at its end**, descendants first, children before parents;
  until then a doomed entity is alive and readable but is no longer stepped or thought. `destroy` runs for entities whose `init` ran.
  `register_systems` puts (1)–(2) at order −100 and (3) at order 100 of `Phase::Ai`, and (4) in `Phase::Cleanup`.
- **Parenting.** `attach(child, parent, keep_world)`, a local `Transform` (quaternion `(x, y, z, w)` and translation) per entity, and
  `world_transform` = parent's world × local (`wld-root.md`, "Placement"). Cycles are refused. Destroying a parent destroys its children.
- **Think queue** (`ThinkQueue`, `main-loop.md` 7): one pending entry per entity, keyed by `(due_tick, sequence)`. `think_after(seconds)` is due at
  `now + round(seconds × tick_hz)` (on `f32`, ties to even, as the original converts a float to its time unit); it drains every entry due at or
  before the tick, and entries due at the same tick run in the order they were scheduled, so a same-tick re-arm goes after what is already waiting
  and still runs in the same drain.

## Tests

Unit tests (`model_tests.rs`, `think.rs`, `record.rs`): lifecycle order, deferred destroy, a destroy before `init`, cascading destroy deepest first,
parent and child transforms (the worked example of `wld-root.md`), think ties and same-tick re-arms, the schedule systems, a 200-tick random
scenario run twice with identical logs and transform bits, spawning from records (bindings by name and position, placeholders, references, parents,
counts) and refused bindings. Five deliberate breakages (parent-first destroy, doomed entities still stepped, LIFO ties, inits out of order, the world
transform multiplied the wrong way) each fail a test.

Data-gated (`tests/spawn_install.rs`, `SS2_DATA_DIR`): every entity record of `DockingBay` (3) and `2_3_Branchester` (1,534 records of 54 classes; 50
classes and 940 records become placeholders, since the test registers only five classes, four of which occur there) spawns, with no member that does not fit, no unresolved chapter
link and every parent found; the docking bay's chapter info entity is at the world placement `wld-root.md` gives; spawning twice gives the same
handles and placements. An `.ep` a puppet links to is reflected member by member, by name and by position.

## Not covered

T08-033: the store behind `World` for speed (RFC 0005), entities that register for stepping (the original steps only some, `CEntityStepper`),
saving and restoring the think queue and runtime state, replicating transforms, and the `.ep` record adapter in product code.

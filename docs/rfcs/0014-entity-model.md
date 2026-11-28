# RFC 0014: The entity model: records, classes with behaviour, lifecycle

- **Number:** 0014 (`docs/rfcs/0014-entity-model.md`)
- **Authors:** @Ihor-Ihorevych/agent
- **Status:** in review
- **Approvers:** owner of `ss2-sim` **plus one** other maintainer
- **Review SLA:** 3 working days after "in review"
- **Roadmap tasks:** T08-002; unblocks T09-001 (gameplay classes), T08-013b and T08-022b (which need the real model)

## Summary

`ss2-sim` gets an `EntityModel` over the RFC 0009 `World`: classes with record bindings and a `Behavior` (init, step, think, destroy), spawning
from engine-generic `Record`s with placeholders for unknown classes, a deferred destroy, parenting with transforms and the think queue of
`docs/re/main-loop.md`. Details and tests: `docs/ENTITIES.md`. This RFC records only the **cross-crate boundary**.

## Detailed design

1. **`ss2-sim` depends on `ss2-meta`** (whose only dependency is `ss2-core`) for `wld_records::world_records(bytes) -> Vec<Record>`, the one place a
   `.wld` becomes records. Nothing else in `ss2-sim` touches file formats.
2. **`Record` is the boundary type.** Producers outside `ss2-sim` (the level loader in `ss2-world`, an `.ep` adapter in `ss2-game`) build
   `Record`s; `ss2-sim` never depends on a format crate beyond `ss2-meta`. An `.ep` root (`ss2_format_ep::ParamObject`) maps member for member
   (the data test has the twelve-line adapter).
3. **Gameplay code registers classes** (`Classes::register(ClassSpec)`) in the same order on every machine, as RFC 0009 requires; class id 0 is the
   engine's placeholder.
4. **Behaviour is a trait object per entity** (`Box<dyn Behavior<W>>`), called with the entity's handle and `&mut EntityModel`. This answers RFC
   0009's open question "trait object, function table or systems": trait objects for per-entity logic, systems (`Schedule`) for whole-world passes.

## Alternatives considered

- **Keep `ss2-sim` free of dependencies and convert worlds in `ss2-world`.** Clean, but then the T08 task could not deliver or test
  spawn-from-record by itself, and the conversion is format-generic, not level logic. It can move later without changing `Record`.
- **Behaviour as systems over components only.** Natural for an ECS, but the original's classes are virtual-call objects with per-entity state
  machines and think callbacks; a trait object maps them one to one and keeps T09 ports readable.

## Compatibility and migration

Additive: no existing type changes. `ss2-server` (the only crate using `ss2-sim`) is unaffected.

## Open questions

- Whether the world store behind `World` becomes `hecs` (RFC 0005): the model is generic over `W: World` so it does not care. Owner of `ss2-sim`.
- Whether `Behavior` needs `Send` for a threaded server. Owner of `ss2-server`.

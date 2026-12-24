# RFC 0015: References inside game files for the mod check

- **Number:** 0015
- **Authors:** SS2RS mods track
- **Status:** draft (proposed; built as described here)
- **Approvers:** the owner of `ss2-vfs` and of `ss2-world` plus one other maintainer
- **Review SLA:** 3 working days after "in review"
- **Roadmap tasks:** T13-009b

## Summary

`ss2-vfs` gets a trait, `ReferenceReader`, that the mod check asks for the files a game file names. `ss2-world`
implements it with `ss2-meta` and ships the command that uses it, `ss2-modcheck`.

## Motivation

The mod check (T13-009) reads only `.mod` and `.nfo` files. A missing texture of a model or a missing model of a level
is found by the player. The readers of those formats depend on `ss2-vfs`, so `ss2-vfs` (and `ss2-doctor`) cannot call them.

## Detailed design

```rust
pub trait ReferenceReader {
    fn references(&self, path: &VfsPath, bytes: &[u8]) -> Result<Vec<String>, String>;
}
pub fn check_mods_with(env, mods, context, reader: Option<&dyn ReferenceReader>) -> ModReport;
pub fn check_install_mods_with(dir, specs, reader: Option<&dyn ReferenceReader>) -> ModReport;
```

`context` holds mods that are required (`REQUIRES_MOD`) and not checked: their files resolve names. The reader is asked
for `.ctl`, `.ep`, `.mat`, `.mdl`, `.rsc` and `.wld` files. All of them are `CTSEMETA` containers, whose file table lists
what they refer to, so `ss2_world::mod_refs::MetaReferences` reads that table and needs no class decoder.

New lints: MOD037 (a name that leads nowhere), MOD047 (a file that cannot be read), MOD048 (loose files the game does not
load). `ss2-doctor` and `ss2-modcheck` take `--json`; the MODS page does not read it.

## Alternatives considered

- Move `ss2-doctor` above the format crates: changes the documented command and its tests for no gain.
- Each format crate's typed `referenced_files`: not all of them have one, and a class they do not know would look damaged.

## Compatibility and migration

`check_mods` and `check_install_mods` keep their signatures and results, except for MOD048.

## Open questions

- Where a mod's version comes from (today our optional `REQUIRES_PATCH`): to be decided with mod authors (owner).
- Whether `ss2-doctor` and `ss2-modcheck` should become one command (owner of `ss2-vfs`).

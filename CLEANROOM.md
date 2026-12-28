# Clean-room policy

SS2RS must be an **independent** implementation. We replicate *behavior*, never *code*. This protects the project legally and keeps the codebase ours.

## Roles

| Role | Does | Must not |
|---|---|---|
| **Spec author** (roadmap track T01) | Analyzes the original game's binaries and data (Ghidra, hex editors, instrumentation) and writes **prose specs** in `docs/re/`: formats, rules, measured numbers, test vectors. | Commit decompiler output, disassembly, or Ghidra projects. |
| **Implementer** (every other track) | Writes our own Rust that behaves as the original does, from the specs, public documentation, our own measurements and, as a reference for behaviour, a local decompile of the original. | Copy or transliterate original or SS1 code; commit decompiler text, disassembly, addresses, offsets or the decompiler's generated names. |

### Behaviour port (owner's decisions, 2026-11-29 to 2026-12-05)

- An implementation task does **not** need a spec first. The implementer may read the decompiled original to learn
  formulas, state machines, constants, timings and the order of effects.
- The code is still our own: idiomatic Rust in our own structure, never a function-by-function translation.
- Where the decompiler fails (a function missing, cut short or without its constants), machine code may be read,
  read-only. It is a fallback, not a first resort.
- Nothing decompiled or disassembled is ever committed, and the original's files are never modified.
- The pull request says which specs were consulted, whether the decompiled tree was, and which behaviour came
  from machine code.
- One person or agent may write both the spec and the code of a topic.

## Allowed sources

- Specs in `docs/re/` (reviewed under `CODEOWNERS`).
- Public documentation and file-format knowledge; our own black-box measurements.
- The Serious Sam 1 (Serious Engine 1, **GPL**) source for **concepts and architecture only** — read it, then close it; never copy or translate its code. Anything derived from GPL code would force the GPL onto this project.
- Standard algorithms and well-known libraries with compatible licenses (`cargo deny` enforces the allow-list).

## Forbidden

- Copying or mechanically translating SS1 source or decompiler output.
- Committing game files: `Serious Sam 2/`, `*.gro`, `*.dll`, `*.exe`, original textures/models/worlds, captures of the game outside the few in `docs/images/`, or Ghidra projects. `cargo xtask guard` (pre-commit hook and CI) enforces this.
- Redistributing the game's data, binaries, or Croteam's help files verbatim.

## In every pull request

The PR template asks you to state what you consulted, that the code is your own and not copied or translated from decompiled output or SS1 code, and to sign off the commits (DCO, `git commit -s`).

## When unsure

Stop, and open an issue describing what you were about to use and where it came from. A delay is cheap; a tainted commit is not.

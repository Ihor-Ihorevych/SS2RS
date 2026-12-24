# Cheat and developer commands

The console (`ss2_core::console`) gets a set of cheat commands from `ss2_game::cheats` (T09-028). They are for testing
and for playing around; they are **off by default**.

## Turning them on

Every command refuses to run until the console variable `sv_cheats` is `1`:

```
sv_cheats 1
```

With `sv_cheats 0` (the default) a cheat command answers `cheats are disabled (set sv_cheats 1 to allow them)` and does
nothing. In a co-op game every command is refused; see "Co-op" below.

## The commands

| Command | Effect | Notes |
|---|---|---|
| `god [on\|off]` | the player takes no damage | no value: toggles |
| `noclip [on\|off]` | the player flies through walls | no value: toggles |
| `notarget [on\|off]` | enemies do not notice the player | no value: toggles |
| `give <item> [amount]` | adds an item to the inventory | amount 1 to 9,999 (default 1); `give all` is the usual "everything" request |
| `spawn <character> [count]` | makes enemies of this level in front of the player | the character's file name or entity class; count 1 to 64 (default 1) |
| `killall` | kills every enemy of the level | |
| `skip` | finishes the level at once | |
| `slowmotion` | the world runs at an eighth of its speed, or at 1 again | single player |
| `timeslower`, `timefaster` | halve or double the speed of the world | single player; sounds keep their pitch |

Names are lower-cased and may contain letters, digits, `_` and `.`; anything else is refused. The console says what it
understood (`give shotgun x3`). Whether the item or class exists is decided when the game applies the request, because the
cheat layer does not know the game's data.

## How it works (for developers)

The commands **change nothing themselves**. Each valid command appends a `CheatRequest` to a queue and the sticky switches
are kept in `CheatFlags`:

```rust
let mut console = Console::new();
let cheats = Cheats::register(&mut console)?;       // declares sv_cheats and the commands
console.execute("sv_cheats 1")?;
console.execute("give shotgun 3")?;
for request in cheats.take_requests() {              // once per frame, in the game loop
    apply(request);                                  // CheatRequest::Give { item: "shotgun", amount: 3 }
}
```

`take_requests` drains the queue oldest first; `flags()` reads the switches. A refused command (cheats off, a bad value,
the wrong number of arguments) queues nothing.

## Co-op

A client must not change game state on its own, and no cheat is a co-op command yet: a co-op game, hosted or joined, refuses
every command (`Cheats::set_locked`). Allowing them would need each `CheatRequest` to be a **simulation command** that the
host validates, so that the host and all clients apply the same change on the same tick.

## Not covered

- Level selection by name (`map <name>`): needs the level list (T02, T09-027); `skip` goes to the next level only.
- Saving the switches (a level a cheat was used in is marked as cheated, also in its saves).
- Cheats in the menu, and key bindings for them (the action map of T03-005 can bind console lines later).

## In `ss2-app` (T10-134)

The developer console (`docs/DEV_CONSOLE_UI.md`) registers the commands and `app_cheats.rs` applies them to the level, in the single-player
game only (`Cheats::set_locked` refuses everything in co-op and on a dedicated server). `god` and `notarget` hold for the following levels;
`noclip` is the fly mode and ends with the level. `give` takes `health`, `armor`, `all` (every weapon, full ammunition), a weapon by name
(`rocketlauncher`) or an ammunition kind (`cannonballs`). `spawn` makes what the level itself uses (its spawners' templates and its placed characters), as a spawner makes
its copies; a name it does not know is answered with the list. Stand-ins: that limit (another character's files are not
loaded), these names, `killall` sparing a puppet
told to be invulnerable, and `skip` taking the first next level the chapters name.

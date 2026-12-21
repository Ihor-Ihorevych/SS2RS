# Co-op rules (T08-023)

What the original does in a co-op game, and what SS2RS does. Behaviour only, learned from the existing specs
(`docs/re/`) and a read of the reference; none of its code or names is copied. The code is
`ss2_game::coop_rules` (small pure functions, host only) and its uses in `play_seats.rs`. A client is a replica and never
decides a rule. **Stand-in** marks what is our own guess.

## What the original does (and what we do)

| Rule | The original | SS2RS now |
|---|---|---|
| **Death and respawn** | Lives are per player (3 by default, `sgp_ctMaxLives`; used when the session says so, default yes). In a networked co-op game a respawn does **not** reset the world: only that player is booted again, keeping his lives; health, armour and ammunition come from the current chapter, weapons are the larger of what he had and the chapter's. With the option "respawn in place" (default **on**) he comes back **where he died**, except after a fall into an abyss and similar deaths, where the chapter's placement is used. A short invulnerability follows a boot (its length is not known). | Per-seat lives and no world reset while a teammate lives (T08-035, T08-055). **New:** the respawn is in place, except after an abyss or while riding (then the chapter's start). Health and armour from the chapter as before. The 1.5 s protection is a **stand-in**. |
| **Team wipe / no lives left** | A player with no life left does not respawn. What happens when all are out is not in the specs. | The chapter restarts and everybody gets full lives: a **stand-in**. |
| **Enemy scaling by player count** | An enemy takes `1 / (1 + 0.01 * (players - 1) * strength_per_player)` of the damage (default 50 per cent per extra player), and a second term for a session-wide "extra enemy strength" (default 0). It is the same as a health factor of `1 + 0.5 * (players - 1)`. Nothing scales the damage a player takes. | **New:** the host sets the game's co-op health step to 50 per cent when a second seat joins (`CoopRules::scaling`), so 2 players = x1.5 enemy health, 4 = x2.5. It is applied to enemies spawned from then on (the original applies it on every hit, so enemies spawned before the second player joined are not scaled: a difference). The extra-strength option is not wired (no menu). |
| **Spawn counts by player count** | The session has an enemy multiplier, a per-player multiplier and a maximum (defaults -1, -1, 100) and a spawner multiplier (1.0). The formula is not in the specs. | Not scaled (step 0). **Open: T08-023b.** |
| **Friendly fire** | Session option `sgp_bFriendlyFire`, default **off**; a menu option of the co-op setup. | Off; `set_coop_friendly_fire` turns it on (no menu entry). Blasts of a teammate are skipped when off (T08-052). Direct shots between players: not checked, **open**. |
| **Pickups** | Three options, defaults **on**: weapons stay, ammunition stays, health and armour stay. A pickup that "stays" is not removed when taken; it is hidden for the taker only, so every player can take it once. With the option off the first taker removes it for all. Nothing respawns in co-op by itself. (The setup screen's own defaults say NO; which of the two wins in a real game is not known.) | Done (T09-052): with more than one seat a pickup that stays is given to the taker only and hidden for that seat (a taken mask per item, replicated, snapshot VERSION 7); each seat can take it once. Classes with "only the first player picks" and one-seat sessions remove it. The setup screen has no entry for the three options yet (the original's defaults, all on, are used). No respawn (deathmatch only). |
| **A player far behind at a level change** | The level change is a world change that boots every player again with the "level changed" type: weapons kept, health and armour the larger of current and chapter's, ammunition the larger. No separate ghosting rule was found. | Everybody travels together (T08-049). No ghosting. |
| **Extra life pickup** | Gives every player a life. | Not checked here, **open**. |

## What was verified

Unit tests of the rule module and of the two uses (`cargo test -p ss2-game --lib coop`). Not verified: a real two-process
game (the owner tests), that the in-place respawn never puts a body inside geometry, and the numbers against the original
running (the formula is read from its code, medium confidence).

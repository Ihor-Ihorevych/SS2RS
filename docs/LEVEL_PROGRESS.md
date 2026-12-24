# Level progress: retired model

`ss2_game::level_progress` (T09-023) was a model of one level's bookkeeping (kills with per-player credit, secrets, a tick
clock, checkpoints, a summary and a byte format). Nothing in the game ever called it, so T09-375 removed it with its part of
the `game_state_bytes` fuzz target. What the game does instead:

- **Kills, secrets, score, lives and play time** are counted by `PlaySession` and the gameplay world.
  `PlaySession::level_statistics` hands them to the statistics screen at a level's end (`ss2_game::level_statistics`,
  `ss2_ui::statistics_screen`).
- **Checkpoints** are the chapters: the session keeps a snapshot of the level as each chapter becomes current
  (`play_checkpoint.rs`), and it is part of the save.
- **Kills are the team's.** The session keeps no per-player credit; co-op's per-player numbers belong to its own code.

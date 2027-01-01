# Joining a game in progress

`ss2_net::join` (T08-013) is the machinery for letting a player into a session that is already running: **streaming the full state** to them, **tracking where each joiner is**, and **keeping the events consistent** across the hand-over from snapshot to live play. It is pure logic like the rest of `ss2-net` (time is a number of microseconds passed in, no randomness, no `HashMap`) and the app uses it as a toolbox, not as its wire: see "How a join works in the game today" below.

## Chunked transfer

A full state is one big blob (the encoded world: how it is encoded is the simulation's business, see `docs/SAVES.md`). `ChunkSender` cuts it into numbered **`Chunk`s** of 1,024 bytes (the transport's packet size is the limit), each carrying the transfer id, its index, the total count, the blob's length and a checksum. `ChunkReceiver` takes them in any order and any number of times, and answers with a **`ChunkAck`**: one bit per chunk. The sender then repeats **only the missing chunks**, and **cycles** through them (a call continues after the chunks the last call sent and wraps, so a lost chunk comes round again within one pass of the missing ones instead of the first ones being resent forever). When every chunk has arrived, `finish()` checks the length and the **checksum** (FNV-1a, an integrity check, not a defence against tampering: the transport authenticates) and returns the blob; a corrupt blob resets the receiver so a clean copy can be taken.

The receiver is **strict about what it accepts**: the first chunk fixes the transfer id, the count, the length and the checksum, and an impossible header (zero chunks, a length over the limit, a count that does not match the length at the chunk size) is refused before anything is allocated; every later chunk must agree, its index must be in range and its data must have exactly the right length (the last chunk is the remainder). A refused chunk changes nothing (a bad *first* chunk does not even fix the header). Tested with loss, reordering, duplicated chunks and lost acknowledgements together: a 100-chunk blob arrives intact having sent under three copies of each chunk, with one third of them dropped.

## Tracking joiners: `JoinManager`

Per joiner the manager keeps a **phase**: `Queued` -> `LoadingLevel` -> `AwaitingBaseline` -> `Transferring` -> `CatchingUp` -> `InGame`, and refuses a step in the wrong phase (`WrongPhase`) without changing anything.

- **Admission.** `begin(peer)` queues; `tick(now)` admits queued joiners **oldest first, up to `max_active` (2) at a time** (snapshots are expensive; the rest wait, and `queue_position` says where). At most `max_tracked` (16) are tracked.
- **Level sync.** `level_ready(peer, hash)` compares the joiner's level hash with the server's: a mismatch **fails the join** (`LevelMismatch`) and frees the place. `set_level(hash)` (the server changed level) cancels everyone in progress.
- **The snapshot.** `start_transfer(peer, baseline_tick, event_seq, blob)` records the tick the snapshot was taken at and **the last event sequence number it contains**, and starts a `ChunkSender` for the joiner; `next_chunks`, `on_ack` and `snapshot_applied` carry it through. `snapshot_applied` is refused until every chunk is acknowledged.
- **Catching up.** `progress(peer, joiner_tick, server_tick)` moves the joiner in once it is within `catch_up_ticks` (3) of the server (exactly 3 behind counts; 4 does not; a joiner ahead of the server counts).
- **Timeouts**, in `tick`: 120 s to load the level, **10 s without new transfer progress** (an acknowledgement of nothing new does not reset the timer), 15 s to catch up. A failed join frees its place **in the same tick**, so the next queued joiner is admitted at once.

## Late-joiner event suppression

The reliable event stream (`docs/EVENTS.md`) already lets a client that joins *now* start after the events so far. For a joiner who spends seconds receiving a snapshot that is not enough: events happen **while the snapshot is in flight**, and they must neither be lost nor replayed. So the baseline is **the event sequence number at the moment the snapshot was taken**: `event_cursor(peer)` returns an `EventCursor` that has "acknowledged" exactly that much. The events inside the snapshot (their effects are in the state) are never sent; the events after it are sent once the joiner is ready. A test runs that with a real `EventLog` and `EventReceiver`: five old events are skipped and the two that happened during the transfer arrive in order.

One more failure: if the log was **pruned** past the first event the joiner needs while the snapshot was in flight (a slow joiner), the snapshot is too old and `snapshot_applied` fails the join (`SnapshotTooOld`); the joiner must start a new transfer. The check is exact: a log that still starts at the first needed event is fine.

## How it was tested

Twenty-two unit tests and two doctests: blobs of eleven awkward sizes round-tripping, the lossy channel above, the cycling of repeats (and that only the one missing chunk is repeated), a dozen kinds of bad chunk and a bad header, a corrupt blob, impossible blobs and foreign acknowledgements, acknowledgement bits beyond the total, the checksum against the published FNV-1a values, every phase in order, every out-of-order step, the placement limits, a level mismatch, the queue order, the exact times of the three timeouts, a failed join making room in the same tick, a snapshot too old (three log positions), the event cursor against a real log, a level change, and a joiner ahead of the server. **Twenty-six deliberate breakages: twenty-two failed a test and one was caught by hanging; three survived my first tests**: two real (the bounds of `ChunkAck::has`, and exactly the allowed number of ticks behind), now covered, and one equivalent (dropping the sender after the snapshot is applied only frees memory). The first run of the tests also found a **real bug in my first `next_chunks`**: it recomputed the scan position from a cursor that the loop itself was moving, so it skipped chunks.

## How a join works in the game today (T08-013b)

`ss2_net::join` stays the tested toolbox (chunks, selective acknowledgements, the `JoinManager` phases and the event
baseline). The app does **not** call it: the co-op transport already cuts a whole snapshot into fragments, merges the ones
that arrive, repeats a whole snapshot four times, and the whole snapshot **is** the join state (see "What a whole snapshot
holds" below), so a second chunk protocol would only send the same bytes twice. What was missing was the order of things:

1. **Seat.** The host seats the joiner at once (`add_player`: the current chapter's start place, a step to the side per
   seat, the chapter's weapons and vitals, protection that lasts 3 s from his first action) and sends the level announcement. From then on the seat is
   **loading**: the host sends it **no snapshots**, and while it loads, its body is kept protected every tick
   (`CoopHost::protect_joiner`), because nobody is steering it yet.
2. **Load.** The client loads the announced level itself (as before). Its transport used to confirm the host's snapshots
   while the game threw them away, so the host believed the world had been delivered and sent only changes: the joiner saw
   an empty world that filled in over seconds. Now the host sends nothing until step 3.
3. **Ready.** When the client's game is built for the level start (`session_counter` set, the announcement adopted or the
   game rebound), it sends the wire message `Ready { stamp }` (the level-start counter) with every flush until its first
   snapshot of that level start arrives. The host takes the first matching one: the seat stops loading, the seat's relevancy
   state is reset (`CoopHost::resync_client`) and so is its transport baseline (`reset_snapshot_baseline`), so the next
   snapshot is a **whole** one. A `Ready` of another level start, from a seat that is not loading, or a repeat is ignored.
4. **Pace.** A whole snapshot of more than 16 fragments (16 kB) goes out as fast as the joiner's line takes it (T08-188,
   `ss2-transport/src/whole.rs`): 16 fragments at once, then more as an event put behind them is confirmed, which says that
   they have left the line. How many leave it in how long is its speed: they go out twice as fast at first, a little faster than
   the speed while the confirmations are prompt and slower while they are late, at most 1000 fragments a second and 64 per
   flush. What was lost is made good by sending the snapshot again, up to 8 times, from its end and from its beginning in turn;
   slower when the line was seen to be full; when it only loses some, as fast and without waiting for the
   confirmations in between. Meanwhile events are repeated only when their
   confirmation is overdue for a line this busy. Nothing newer is started for that client until it
   has it (the other clients' streams are not touched). A level change does the same for every client (`begin_level` marks
   them loading).
5. **Give up.** A seat that never says it is ready (another build) is streamed to anyway after 120 s.

**What a whole snapshot holds** (`docs/NETCODE.md`): every player (vitals, position, weapon), puppets (alive or not, hidden,
animation), items (with who took them), props, the phase of breakable models, **doors and animated movers**, corpses,
projectiles, the chapter, the script counter and timer and the level exit. Scripts themselves are not replicated: a replica
runs none, so what a script did to the world is seen through the entities it changed.

**A joiner that drops** while its snapshot is still going out costs the host nothing more than the rest of that one
snapshot; its seat is held 60 s like any other. **A joiner on a slow link** gets its whole snapshot at the host's pace and
nobody else notices.

## Not covered

- The chunk machinery above is not on the wire: the snapshot's own fragments carry the join. `JoinManager`'s phases are not
  driven by the app (the host's `loading` flag is the app's version of its `LoadingLevel` phase).
- **Secrets and music (T08-076)** now reach a joiner: the secrets found are one number in every snapshot (VERSION 8), and the
  host's music state is a key event sent on every change and with every roster (about every 2 s), so a joiner hears the track
  the host's scripts started within seconds of its first snapshot. **Scripted lighting** is still not replicated.
- **Audit (T08-076):** the level timer (play time) and kills are in the snapshot already; the kill and secret totals come
  from the joiner's own copy of the level (the same data). Not replicated: the pending message queue (not needed); the
  objectives and beacons of a joiner were not audited; the statistics screen has no treasure total.
- The joiner's body stands at the chapter's start shifted by the original's table of 17 offsets (`docs/re/door-mover-rules.md`
  section 10), slot by slot; the host (slot 0) stands on the start itself. A spot inside a wall falls back to half the way.
- Not tried in a game (the owner plays): only fake games over real UDP sockets and the real replication on synthetic worlds.

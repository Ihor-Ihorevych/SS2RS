# AI performance: thinking less often, and a budget

`ss2_game::ai_budget` (T09-017) is what keeps a horde of hundreds cheap to simulate **without any enemy knowing about it**. It is pure logic (time is the tick number, no randomness, no `HashMap`), written before there is any AI to use it, so it has only been tried against toy agents (see the end). Three pieces:

## How often an agent thinks: `RatePolicy`

`RatePolicy::interval(distance, visible)` is the number of ticks between thoughts for an agent that far from the nearest player. The default has **bands**: every tick within 15 units, every 2nd within 40, every 4th within 80, every 8th within 150, every 16th beyond. An agent **nobody can see** thinks half as often (`hidden_factor` 2), and nothing waits longer than `max_interval` (30) ticks. A NaN distance counts as far, a negative one as at the player; the result is always at least 1, even for a policy with zeros in it (`validate()` refuses those). `validate()` also refuses bands that do not go outward (distances increasing, intervals not decreasing) and a far interval shorter than the last band's.

## Who thinks this tick: `AiScheduler`

`plan(tick, &[(key, wanted_interval)])` returns the agents that think on this tick, as `Think { key, dt_ticks }`:

- **Staggered.** A new agent's first thought falls within its interval, at a phase taken from a hash of its key (`mix`, which is splitmix64: tested against that function's published first output, and for an even spread of keys that step by 1, 2, 8, 64 or 2^20, because entity ids often carry stride or generation bits). 800 agents wanting every 8th tick therefore think about 100 a tick, not 800 every eighth tick.
- **Capped.** At most `max_per_tick` think. When the cap bites the **most overdue go first** (then the lowest key), and whoever was cut is first in line next tick. A test with 1,000 agents wanting every tick and a cap of 100 shows every agent thinking every 10 ticks: the longest wait is 10 (+ 1), nobody is neglected. A new agent that was cut keeps its place (it is not given a fresh phase, which would let a busy tick starve it).
- **`dt_ticks` is the real time since the last thought**, so an agent advances its timers by what actually passed, not by what it wanted (a first thought reports its interval). It is exactly right when the cap or a changed rate shifted the schedule.
- **A changed rate** takes effect from the last thought (an agent that comes close thinks again as soon as the new, shorter interval has passed), and agents no longer listed are forgotten.

## Path requests: `PathBudget`

A queue of `PathRequest { key, priority, cost }` with `max_per_tick` (8) and `max_cost_per_tick` (4,000), both applying to each `take(tick)`:

- **Ageing.** Every 15 ticks of waiting count as one more level of priority, so a patient low-priority request overtakes a fresh urgent one (tested at 30 ticks: not yet; at 40: tie, and the older wins; at 95: well ahead).
- **One request per agent.** Asking again **replaces** the request (new destination, priority and cost) but **keeps its place in line**, so an agent that asks every tick cannot keep itself at the back.
- **Cost.** A request that does not fit in what is left of the tick's cost is **skipped** and a cheaper one behind it may still be taken, but **the first request of a tick is always answered, whatever it costs**, so an expensive one cannot block the queue forever.
- Bounded (1,024 waiting), `cancel(key)` for an agent that died.

## The horde test

One test runs **800 toy agents** for 600 ticks: distances from 5 to 400 units that change every 50 ticks as the "player" moves, a third of them hidden, a cap of 150 thoughts per tick, and a path request from a quarter of the thoughts, against the default path budget. It checks that the cap holds, that the mean is far below 800 and above 40, that **every agent thought**, that no agent waited much longer than the slowest rate allows, and that no path request waited unreasonably long.

## How it was tested

Twenty-one unit tests and two doctests. **Twenty-four deliberate breakages**: eighteen failed a test at once; **six survived my first tests**. Four were real and are now covered: two weakened versions of the hash (one without its first mixing step, one without its last fold), which my even-spread test on sequential keys could not tell from splitmix64 (it needed keys that step by a power of two, and the published reference value), a `clamp` replaced by a `min` (visible only for a policy with zeros in it), and `dt` always being the wanted interval (which only differs when the cap or a rate change delays a thought). Two were equivalent and I **removed the code**: the explicit NaN branch (NaN fails every comparison, so no band matches) and the key tie-break in the path queue (it iterates in key order and the sort is stable). The first run of the tests also found a real bug in my first scheduler: a `saturating_sub` that put a new agent's first thought one interval late near tick 0, which I replaced with signed arithmetic.

## In the game (T09-017b): `think_rate`

`ss2_game::think_rate` calls the scheduler from `GameplayWorld::think_ai`. A puppet is **quiet** when nothing of it needs stepping every tick (on the ground, no foe, sound, damage, action, animation, patrol, tactic or path, not knocked out, riding or driven by a script, settled on its floor). Quiet puppets are listed with their distance to the nearest player and whether a player had a clear line to them at their last step (a stand-in for "visible": it ignores which way the player faces; a puppet not stepped yet counts as seen); `RatePolicy::interval` gives each its wanted interval and `AiScheduler::plan` (cap 150 a tick) says who is stepped. Those that are not coast: they stay settled on the floor and keep their idle animation moving, as a passive puppet does. Whatever makes a puppet busy makes it step every tick again at once, and a puppet inside the first band (15 units) is never held back, so near enemies behave as before. This is on top of the foe manager's own sleep between looks (`foe::sleep_time`, T09-047), which is the original's only pacing by distance.

## Not covered (follow-up T09-327)

- **No measurement.** A stress test of the gate alone (800 puppets, no AI) runs as a unit test; a horde of real enemies on the scenario harness, the cost of one think step and the choice of the cap and the bands on PC and a phone are not done.
- **Visibility is a clear line from the nearest player's eye**, not the view cone.
- **Perception and animation also need rates**: a far puppet that still has to *hear* a shot is woken by the sound (it is no longer quiet), but animation of a coasting puppet is not thinned.
- **The numbers are mine**: the bands, the factors, the caps and the path budget are placeholders.

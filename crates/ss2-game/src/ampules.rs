//! T09-803: the plasma rifle's ampules, a display of its ammunition (`docs/re/weapon-classes.md`
//! section 10). The model has eight, each an animation of its own whose position is how full it
//! is; this is the state that says how full. It knows nothing of models.

/// How many ampules the weapon has.
pub const AMPULES: usize = 8;

/// The model's animation of each ampule, in the order the ammunition fills them.
pub const AMPULE_CLIPS: [&str; AMPULES] = [
    "L_Ampule04",
    "R_Ampule04",
    "L_Ampule03",
    "R_Ampule03",
    "L_Ampule02",
    "R_Ampule02",
    "L_Ampule01",
    "R_Ampule01",
];

/// Steps of one ampule (`prwp_iAmpuleSegments`).
const STEPS: u32 = 3;
/// Seconds an emptied ampule takes to fill again (`prwp_fRefillLength`).
const REFILL: f32 = 0.5;
/// Seconds the ampules take to come back once the trigger is let go (`prwp_fReleaseLength`).
const RELEASE: f32 = 0.8;
/// Seconds of the jump when the weapon comes up or is put away.
const SNAP: f32 = 0.01;
/// A fill at or below this counts as empty.
const EMPTY: f32 = 0.01;

/// How full ampule `i` is with `rounds` rounds, 0 to 1: they share the rounds in turn, the last
/// ones taking the remainder first.
fn full(i: usize, rounds: u32) -> f32 {
    let count = AMPULES as u32;
    let extra = u32::from(i as u32 >= count - rounds % count);
    ((rounds / count).saturating_add(extra) as f32 / STEPS as f32).min(1.0)
}

#[derive(Clone, Copy, Debug, Default)]
struct Ampule {
    /// The fill drawn.
    shown: f32,
    /// Where the change under way started.
    from: f32,
    /// The most it may show: a shot takes a step off it.
    cap: f32,
    /// When the change under way started, seconds.
    since: f32,
    /// How long it lasts, seconds.
    length: f32,
}

impl Ampule {
    fn change(&mut self, cap: f32, length: f32, now: f32) {
        self.cap = cap;
        self.from = self.shown;
        self.since = now;
        self.length = length;
    }
}

/// The eight ampules of one rifle.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ampules {
    list: [Ampule; AMPULES],
    /// The ampule whose turn it is while there are rounds enough to fill them all.
    next: usize,
    firing: bool,
}

impl Ampules {
    /// The weapon starts to come up: the ampules fill from empty.
    pub fn bring_up(&mut self, now: f32) {
        for ampule in &mut self.list {
            ampule.shown = 0.0;
            ampule.change(1.0, SNAP, now);
        }
    }

    /// The weapon starts to be put away: they empty.
    pub fn put_down(&mut self, now: f32) {
        for ampule in &mut self.list {
            ampule.change(0.0, SNAP, now);
        }
    }

    /// The trigger is pulled with `rounds` rounds: from a full first ampule the turns start over.
    pub fn pull(&mut self, rounds: u32) {
        if !self.firing {
            if full(0, rounds) <= self.list[0].shown {
                self.next = 0;
            }
            self.firing = true;
        }
    }

    /// A shot left `rounds` rounds: one ampule goes down a step.
    pub fn shot(&mut self, rounds: u32) {
        let count = AMPULES as u32;
        let i = if rounds < count * STEPS {
            AMPULES - 1 - (rounds % count) as usize
        } else {
            self.next % AMPULES
        };
        let step = 1.0 / STEPS as f32;
        let ampule = &mut self.list[i];
        ampule.shown = (ampule.shown - step).max(0.0);
        ampule.cap = (ampule.cap - step).max(0.0);
        self.next = i + 1;
    }

    /// The trigger is let go: the ampules come back to what the `rounds` say.
    pub fn release(&mut self, rounds: u32, now: f32) {
        for (i, ampule) in self.list.iter_mut().enumerate() {
            if ampule.cap != full(i, rounds) {
                ampule.change(1.0, RELEASE, now);
            }
        }
        self.firing = false;
    }

    /// Move to `now` with `rounds` rounds: how full each ampule is, 0 to 1, in the order of
    /// [`AMPULE_CLIPS`]. One that ran empty while there are rounds for it starts to refill.
    pub fn step(&mut self, rounds: u32, now: f32) -> [f32; AMPULES] {
        std::array::from_fn(|i| {
            let want = full(i, rounds);
            let ampule = &mut self.list[i];
            let goal = ampule.cap.min(want);
            if ampule.shown != goal {
                let t = (now - ampule.since).max(0.0);
                ampule.shown = if t < ampule.length {
                    ampule.from + (goal - ampule.from) / ampule.length * t
                } else {
                    goal
                };
            }
            if want > EMPTY && ampule.shown == goal && ampule.shown <= EMPTY {
                ampule.change(1.0, REFILL, now);
            }
            ampule.shown
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; AMPULES], b: [f32; AMPULES]) {
        for (x, y) in a.iter().zip(b) {
            assert!((x - y).abs() < 1e-5, "{a:?} {b:?}");
        }
    }

    fn up(rounds: u32) -> Ampules {
        let mut ampules = Ampules::default();
        ampules.bring_up(0.0);
        ampules.step(rounds, 0.0);
        ampules.step(rounds, 0.1);
        ampules
    }

    #[test]
    fn the_rounds_are_shared_among_the_ampules() {
        const T: f32 = 1.0 / 3.0;
        close(up(0).step(0, 1.0), [0.0; 8]);
        close(up(10).step(10, 1.0), [T, T, T, T, T, T, 2.0 * T, 2.0 * T]);
        close(up(24).step(24, 1.0), [1.0; 8]);
        close(up(500).step(500, 1.0), [1.0; 8]);
    }

    #[test]
    fn a_shot_takes_a_step_and_letting_go_gives_it_back() {
        const T: f32 = 1.0 / 3.0;
        let mut ampules = up(100);
        ampules.pull(100);
        ampules.shot(99);
        ampules.shot(98);
        let low = [2.0 * T, 2.0 * T, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0];
        close(ampules.step(98, 1.0), low);
        // While the trigger is held they stay down.
        close(ampules.step(98, 3.0), low);
        ampules.release(98, 3.0);
        let half = ampules.step(98, 3.4)[0];
        assert!(half > 2.0 * T + 0.05 && half < 0.95, "{half}");
        close(ampules.step(98, 4.0), [1.0; 8]);
        // With few rounds the count says whose turn it is.
        let mut few = up(10);
        few.pull(10);
        few.shot(9);
        close(few.step(9, 1.0), [T, T, T, T, T, T, T, 2.0 * T]);
    }

    #[test]
    fn an_emptied_ampule_refills_while_the_trigger_is_held() {
        let mut ampules = up(100);
        ampules.pull(100);
        for rounds in [99, 98, 97] {
            ampules.next = 0;
            ampules.shot(rounds);
        }
        assert_eq!(ampules.step(97, 1.0)[0], 0.0);
        let half = ampules.step(97, 1.25)[0];
        assert!((half - 0.5).abs() < 1e-4, "{half}");
        assert_eq!(ampules.step(97, 1.6)[0], 1.0);
    }

    #[test]
    fn putting_the_weapon_away_empties_them() {
        let mut ampules = up(100);
        ampules.put_down(2.0);
        assert_eq!(ampules.list[3].cap, 0.0);
        assert_eq!(ampules.step(100, 2.02)[3], 0.0);
    }
}

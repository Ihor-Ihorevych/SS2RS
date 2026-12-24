//! The plasma rifle's eight ampules (T09-803, `docs/re/weapon-classes.md` section 10): parts of its view
//! model that stand out of the gun as far as they are full. They show the ammunition; the weapon does
//! not fire from them.
//!
//! Each ampule has a clip of its own, held at the share of its length the ampule is full to. With `a`
//! rounds every ampule holds `a / 8` steps of three and the last `a % 8` one more, full from 24 rounds
//! on. A shot takes a step out of one ampule, in turn; one that is empty fills up again by itself, and
//! all of them do when the trigger is let go.
//!
//! **Stand-ins:** the trigger counts as let go once the weapon has been at rest for [`RELEASED`]; the
//! three times are the retail file's and are not read from it.

use ss2_render_api::skinning::{BoneTransform, SkeletonData};
use ss2_world::scene::SkeletalAnimation;

/// The clips, in the order the ampules are counted (`docs/re/weapon-classes.md` section 10).
const CLIPS: [&str; COUNT] = [
    "L_Ampule04",
    "R_Ampule04",
    "L_Ampule03",
    "R_Ampule03",
    "L_Ampule02",
    "R_Ampule02",
    "L_Ampule01",
    "R_Ampule01",
];
const COUNT: usize = 8;
/// `prwp_iAmpuleSegments`: the shots an ampule holds.
const STEPS: u32 = 3;
/// `prwp_fRefillLength`: how long an empty ampule takes to fill, seconds.
const REFILL: f32 = 0.5;
/// `prwp_fReleaseLength`: how long they take after the trigger is let go.
const RELEASE: f32 = 0.8;
/// How long they take as the rifle comes up or goes down.
const SWITCH: f32 = 0.01;
/// How long the weapon rests before the trigger counts as let go.
const RELEASED: f32 = 0.05;

/// One ampule on its way from what it showed to what it should.
#[derive(Clone, Copy)]
struct Ampule {
    /// How full it is shown, 0 to 1.
    shown: f32,
    /// The most it may show before it is filled again.
    most: f32,
    from: f32,
    since: f32,
    length: f32,
}

impl Ampule {
    fn fill(&mut self, time: f32, length: f32) {
        self.most = 1.0;
        self.from = self.shown;
        self.since = time;
        self.length = length;
    }
}

/// The ampules of one plasma rifle in view.
#[derive(Clone)]
pub(crate) struct Ampules {
    /// Each ampule's clip among the model's.
    clips: [usize; COUNT],
    ampules: [Ampule; COUNT],
    /// The ampule the next shot empties.
    turn: usize,
    /// Shots not taken out yet.
    shots: u32,
    /// Since when the weapon rests; `None` while it fires.
    rests: Option<f32>,
    /// The rifle is going down.
    down: bool,
}

/// How full ampule `index` is with `rounds` of ammunition.
fn full(index: usize, rounds: u32) -> f32 {
    let count = COUNT as u32;
    let extra = index as u32 >= count - rounds % count;
    ((rounds / count + u32::from(extra)) as f32 / STEPS as f32).min(1.0)
}

impl Ampules {
    /// The ampules of a model with `animations`; `None` for one that lacks a clip of theirs.
    pub(crate) fn of(animations: &[SkeletalAnimation]) -> Option<Self> {
        let mut clips = [0; COUNT];
        for (clip, name) in clips.iter_mut().zip(CLIPS) {
            *clip = animations
                .iter()
                .position(|a| a.name.eq_ignore_ascii_case(name))?;
        }
        let ampule = Ampule {
            shown: 1.0,
            most: 1.0,
            from: 1.0,
            since: 0.0,
            length: SWITCH,
        };
        Some(Self {
            clips,
            ampules: [ampule; COUNT],
            turn: 0,
            shots: 0,
            rests: Some(0.0),
            down: false,
        })
    }

    /// The rifle comes up: they fill from empty.
    pub(crate) fn bring_up(&mut self, time: f32) {
        self.down = false;
        for a in &mut self.ampules {
            a.shown = 0.0;
            a.fill(time, SWITCH);
        }
    }

    /// The rifle goes down: they draw back.
    pub(crate) fn put_down(&mut self, time: f32) {
        self.down = true;
        for a in &mut self.ampules {
            a.fill(time, SWITCH);
            a.most = 0.0;
        }
    }

    /// A shot was fired ([`Ampules::update`] takes it out, once it knows what is left).
    pub(crate) fn fired(&mut self) {
        self.shots += 1;
    }

    /// Move them on to `time`, with `rounds` left and the weapon at rest or not (every frame).
    pub(crate) fn update(&mut self, rounds: u32, rest: bool, time: f32) {
        let step = 1.0 / STEPS as f32;
        for _ in 0..std::mem::take(&mut self.shots) {
            if self.rests.take().is_some() && full(0, rounds) <= self.ampules[0].shown {
                self.turn = 0;
            }
            let index = if rounds < COUNT as u32 * STEPS {
                COUNT - 1 - rounds as usize % COUNT
            } else {
                self.turn % COUNT
            };
            let a = &mut self.ampules[index];
            a.shown = (a.shown - step).max(0.0);
            a.most = (a.most - step).max(0.0);
            self.turn = index + 1;
        }
        if rest && !self.down {
            let since = *self.rests.get_or_insert(time);
            if time - since >= RELEASED {
                for (i, a) in self.ampules.iter_mut().enumerate() {
                    if a.most < full(i, rounds) {
                        a.fill(time, RELEASE);
                    }
                }
            }
        }
        for (i, a) in self.ampules.iter_mut().enumerate() {
            let target = full(i, rounds);
            let goal = target.min(a.most);
            if a.shown != goal {
                let t = (time - a.since) / a.length;
                a.shown = if (0.0..1.0).contains(&t) {
                    a.from + (goal - a.from) * t
                } else {
                    goal
                };
            }
            // An empty one fills up again by itself while there is something to fill it with.
            if !self.down && target > 0.0 && a.shown == goal && a.shown <= 0.0 {
                a.fill(time, REFILL);
            }
        }
    }

    /// Put the ampules where they stand into `pose`, over whatever clip plays.
    pub(crate) fn pose(
        &self,
        skeleton: &SkeletonData,
        animations: &[SkeletalAnimation],
        pose: &mut [BoneTransform],
    ) {
        for (clip, a) in self.clips.iter().zip(&self.ampules) {
            let Some(clip) = animations.get(*clip) else {
                continue;
            };
            let own = clip.local_pose_once(skeleton, clip.duration * a.shown);
            for bone in clip.tracks.iter().map(|t| t.bone as usize) {
                if let (Some(to), Some(from)) = (pose.get_mut(bone), own.get(bone)) {
                    *to = *from;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ampules() -> Ampules {
        let clips: Vec<SkeletalAnimation> = CLIPS
            .iter()
            .map(|name| SkeletalAnimation {
                name: (*name).to_owned(),
                duration: 0.1,
                tracks: Vec::new(),
            })
            .collect();
        assert!(Ampules::of(&clips[1..]).is_none(), "one clip is missing");
        Ampules::of(&clips).unwrap()
    }

    fn shown(a: &Ampules) -> Vec<u32> {
        a.ampules
            .iter()
            .map(|a| (a.shown * 3.0).round() as u32)
            .collect()
    }

    #[test]
    fn they_share_the_rounds_and_are_full_from_24_on() {
        let steps = |rounds| -> Vec<u32> {
            (0..COUNT)
                .map(|i| (full(i, rounds) * 3.0).round() as u32)
                .collect()
        };
        assert_eq!(steps(0), [0; 8]);
        assert_eq!(steps(3), [0, 0, 0, 0, 0, 1, 1, 1]);
        assert_eq!(steps(10), [1, 1, 1, 1, 1, 1, 2, 2]);
        assert_eq!(steps(24), [3; 8]);
        assert_eq!(steps(500), [3; 8]);
    }

    #[test]
    fn shots_empty_them_in_turn_and_letting_go_fills_them() {
        let mut a = ampules();
        let mut time = 1.0;
        for shot in 0..3 {
            a.fired();
            a.update(99 - shot, false, time);
            time += 0.1;
        }
        assert_eq!(shown(&a), [2, 2, 2, 3, 3, 3, 3, 3]);
        a.update(97, false, time + 5.0);
        assert_eq!(shown(&a), [2, 2, 2, 3, 3, 3, 3, 3], "the trigger is held");
        time = 10.0;
        a.update(97, true, time);
        a.update(97, true, time + RELEASED);
        a.update(97, true, time + RELEASED + RELEASE * 0.5);
        assert!(a.ampules[0].shown > 0.7 && a.ampules[0].shown < 0.95);
        a.update(97, true, time + RELEASED + RELEASE);
        assert_eq!(shown(&a), [3; 8]);
    }

    #[test]
    fn an_empty_one_fills_up_again_while_firing() {
        let mut a = ampules();
        for shot in 0..17 {
            a.fired();
            a.update(400 - shot, false, 1.0 + shot as f32 * 0.01);
        }
        assert_eq!(shown(&a)[0], 0);
        a.update(383, false, 1.17 + REFILL);
        assert_eq!(shown(&a)[0], 3);
        assert_eq!(shown(&a)[1], 1);
    }

    #[test]
    fn the_last_rounds_leave_the_ampule_the_count_says() {
        let mut a = ampules();
        a.update(9, true, 1.0);
        a.update(9, true, 1.1);
        a.update(9, true, 2.0);
        assert_eq!(shown(&a), [1, 1, 1, 1, 1, 1, 1, 2]);
        a.fired();
        a.update(8, false, 2.1);
        assert_eq!(shown(&a), [1; 8]);
        a.fired();
        a.update(7, false, 2.2);
        assert_eq!(shown(&a), [0, 1, 1, 1, 1, 1, 1, 1]);
    }

    #[test]
    fn they_draw_back_as_the_rifle_goes_down_and_come_out_as_it_comes_up() {
        let mut a = ampules();
        a.put_down(1.0);
        a.update(100, false, 1.1);
        assert_eq!(shown(&a), [0; 8]);
        a.update(100, false, 3.0);
        assert_eq!(shown(&a), [0; 8]);
        a.bring_up(4.0);
        a.update(100, false, 4.1);
        assert_eq!(shown(&a), [3; 8]);
    }
}

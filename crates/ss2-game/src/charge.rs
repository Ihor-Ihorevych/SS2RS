//! The two attacks that carry a puppet into its foe: the leap (`SBALeapOntoFoe`, roadmap
//! T09-089) and the run-over (`SBARunOverFoe`, T09-057). Without them an enemy whose behaviour
//! asks for one in its middle distance only walks on, into the backs of the ones already there.
//!
//! **The leap** (`docs/re/behavior-generic-puppet.md` 2.2, `puppet-legged-sequences.md` 2): turn
//! until it can thrust towards the foe, then jump with the desired tempo
//! `(d.x m, d.y m + u, d.z m)` times the nominal speed (`d` the unit way to the foe, `m` and `u`
//! the record's two numbers); one hit per leap, on the first character it touches from the jump to its
//! end, whoever that is: the foe, another player or another puppet (T09-884); on landing (not before
//! 0.5 s) it runs on forward for the record's time if it did not touch its foe, then waits; a record that
//! turns to the foe (the two kung-fu zombie leaps) turns between its two waits and may then play
//! its own animation (T09-849).
//!
//! **The run-over** (`behavior-generic-puppet.md` 5): turn, approach at the record's speed
//! multiplier (the charging emotion) until closer than the run-through distance, run straight on
//! for the drawn run time, kicking once when the foe is within the kick distance and ahead, then
//! wait and turn to the foe again. Its distances are 3-D ones, and so is a flier's way (T09-868): it comes down at
//! its foe from the height it flies at, and goes on the way it looks, down or up too.
//!
//! **Stand-ins, labelled:** "can thrust towards the foe" is [`THRUST_ANGLE`], given up on after
//! [`TURN_LIMIT`]; the jump's flight is a plain ballistic arc (the movement step that performs it
//! was not read); who is touched is [`touched`]'s rule (the original: the physics' contact), the foe
//! before the others when it touches several at once; the leap's rotate animations are not played; the leap's distances to the foe are the horizontal ones.
//!
//! Sim-safe: no clock, no hash maps.

use ss2_core::math::Vec3;

use crate::action_run::Movement;
use crate::action_select::UnitRng;
use crate::attack_run::{Fire, MeleeRun};
use crate::brain::ExecContext;
use crate::enemy_attacks::{Blow, MeleeAttack, MeleeSwing, is_unset_id};
use crate::foe::Foe;
use crate::model_clips::SharedClips;
use crate::projectile::DamageType;

/// The heading error under which a puppet can thrust towards its foe, degrees (**stand-in**).
pub const THRUST_ANGLE: f32 = 45.0;
/// How long it turns for before it goes anyway, seconds (**stand-in**: the original has no limit).
pub const TURN_LIMIT: f32 = 2.0;
/// A landing counts from this long after the jump (`OnGenGroundTouched`).
pub const LANDING_AFTER: f32 = 0.5;
/// A turning leap has faced its foe under this heading error, degrees (`GenLeapRotating`).
pub const FACED_ANGLE: f32 = 20.0;
/// And gives up turning after this long, seconds.
pub const ROTATE_LIMIT: f32 = 3.0;
/// A leap that never lands ends after this, seconds (**stand-in**).
const AIR_LIMIT: f32 = 5.0;

/// `CLeapAttack`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LeapRecord {
    /// `la_idAnimation`, a term of the model's animation scheme.
    pub animation: String,
    /// `la_fForwardVelocityMultiplier`.
    pub forward: f32,
    /// `la_fUpVelocityImpulse`.
    pub up: f32,
    /// `la_slInflictedDamage`.
    pub damage: f32,
    /// `la_dtDamageType`.
    pub damage_type: DamageType,
    /// `la_fFoeKickImpulse`.
    pub kick_impulse: f32,
    /// `la_fLaunchHeading`, degrees.
    pub launch_heading: f32,
    /// `la_fLaunchPitch`, degrees.
    pub launch_pitch: f32,
    /// `la_fRunAwayTime`, seconds.
    pub run_away: f32,
    /// `la_fWaitAfterAttackTime`, seconds.
    pub wait_after: f32,
    /// `la_bRotateTowardsFoeDuringWait`: turn to the foe before the second wait.
    #[serde(default)]
    pub rotate: bool,
    /// `la_idAfterRotateAnimation`, a term of the animation scheme (empty: none).
    #[serde(default)]
    pub after_animation: String,
    /// `la_fAfterAnimationProbability`.
    #[serde(default)]
    pub after_probability: f32,
}

/// `CRunOverFoeAttack`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RunOverRecord {
    /// `rof_fSpeedMultiplier`.
    pub speed: f32,
    /// `rof_fRunOverFoeTimeMin`, seconds.
    pub time_min: f32,
    /// `rof_fRunOverFoeTimeMax`, seconds.
    pub time_max: f32,
    /// `rof_fRunTroughDistance`, metres (`-1`: run at the foe from the start).
    pub run_through: f32,
    /// `rof_fKickAnimDistance`, metres.
    pub kick_distance: f32,
    /// `rof_fPostAttackWait`, seconds.
    pub post_wait: f32,
    /// `rof_idKickAnim` and `rof_cmbMeleeBlasts`.
    pub kick: MeleeSwing,
}

/// What a charge did this tick.
#[derive(Clone, Debug, PartialEq)]
pub struct ChargeStep {
    /// What it does to the movement.
    pub movement: Movement,
    /// The blows that landed.
    pub fires: Vec<Fire>,
    /// The behaviour ended.
    pub done: bool,
}

impl ChargeStep {
    fn of(movement: Movement) -> Self {
        Self {
            movement,
            fires: Vec::new(),
            done: false,
        }
    }

    fn over() -> Self {
        Self {
            done: true,
            ..Self::of(Movement::Halt)
        }
    }
}

/// How near two bodies come to count as touching, metres (**stand-in** for the hulls' contact).
pub const TOUCH_SLACK: f32 = 0.1;

/// Whom a leaping puppet touches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    /// Him.
    pub by: Foe,
    /// It is the one it leapt at.
    pub is_foe: bool,
}

/// An upright body a leaping puppet may touch.
#[derive(Clone, Copy, Debug)]
pub struct Near {
    /// Whose it is.
    pub who: Foe,
    /// Its lowest point.
    pub feet: Vec3,
    /// From there to its top, metres.
    pub height: f32,
    /// How near to the leaper's axis its own comes before the two bodies meet, metres.
    pub reach: f32,
}

/// Whom the leaper with its lowest point at `feet`, `height` tall, touches among `near` as it is carried along
/// `way` ([`LeapRun::way`]): its `foe` when it is one of them, else the one it is deepest in. A puppet
/// other than the foe must stand in its way, so that the ones a pack presses against its sides are
/// not hit; a player may also walk into it as it stands.
#[must_use]
pub fn touched(
    feet: Vec3,
    height: f32,
    way: Vec3,
    foe: Option<Foe>,
    near: impl IntoIterator<Item = Near>,
) -> Option<Touch> {
    let mut best: Option<(f32, Foe)> = None;
    for body in near {
        let to = Vec3::new(body.feet.x - feet.x, 0.0, body.feet.z - feet.z);
        let gap = to.length() - body.reach;
        let level = body.feet.y < feet.y + height && feet.y < body.feet.y + body.height;
        if gap > TOUCH_SLACK || !level {
            continue;
        }
        if foe == Some(body.who) {
            return Some(Touch {
                by: body.who,
                is_foe: true,
            });
        }
        let ahead = way.dot(to);
        let met = ahead > 0.0 || (body.who.is_player() && ahead == 0.0);
        if met && best.is_none_or(|(least, _)| gap < least) {
            best = Some((gap, body.who));
        }
    }
    best.map(|(_, by)| Touch { by, is_foe: false })
}

fn can_thrust(ctx: &ExecContext) -> bool {
    ctx.foe_angle_deg.is_none_or(|a| a.abs() <= THRUST_ANGLE)
}

/// A step of `speed` metres per second along `way`, facing it.
fn run(way: Vec3, speed: f32, dt: f32) -> Movement {
    Movement::Step {
        by: way * (speed * dt),
        look_ahead: true,
    }
}

/// The same at the foe, who is that way: a flier flies at him, whatever the height between them.
fn run_at_foe(ctx: &ExecContext, way: Vec3, speed: f32, dt: f32) -> Movement {
    match ctx.foe_point {
        Some(to) if ctx.flies => Movement::Fly {
            to,
            speed: Some(speed),
        },
        _ => run(way, speed, dt),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
enum LeapStage {
    Turn {
        left: f32,
    },
    Air {
        tempo: Vec3,
        elapsed: f32,
    },
    RunAway {
        way: Vec3,
        left: f32,
    },
    Wait {
        left: f32,
    },
    /// The wait before the turn to the foe (turning leaps only).
    BeforeRotate {
        left: f32,
    },
    Rotate {
        elapsed: f32,
    },
}

/// A leap in progress.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LeapRun {
    record: LeapRecord,
    clip: Option<String>,
    hit: bool,
    stage: LeapStage,
}

impl LeapRun {
    /// A leap by `record`; `None` without a foe to leap at, or one it cannot see (`OnCreate`).
    #[must_use]
    pub fn start(record: &LeapRecord, ctx: &ExecContext) -> Option<Self> {
        ctx.foe_point?;
        if !ctx.foe_visible {
            return None;
        }
        Some(Self {
            record: record.clone(),
            clip: None,
            hit: false,
            stage: LeapStage::Turn { left: TURN_LIMIT },
        })
    }

    /// The clip it plays now, if one.
    #[must_use]
    pub fn clip(&self) -> Option<&str> {
        match self.stage {
            // The turn is over before the wait that plays its animation.
            LeapStage::Air { .. } | LeapStage::Wait { .. } => self.clip.as_deref(),
            _ => None,
        }
    }

    /// The level way it is carried once it has jumped, zero when it stands after its landing; `None` while it
    /// still turns to its foe (it hurts nobody yet).
    #[must_use]
    pub fn way(&self) -> Option<Vec3> {
        match self.stage {
            LeapStage::Turn { .. } => None,
            LeapStage::Air { tempo, .. } => Some(Vec3::new(tempo.x, 0.0, tempo.z)),
            LeapStage::RunAway { way, .. } => Some(way),
            _ => Some(Vec3::ZERO),
        }
    }

    /// Its one hit, when it touches somebody ([`ExecContext::touching`]).
    fn touch(&mut self, ctx: &ExecContext) -> Option<Fire> {
        self.way()?;
        let touch = ctx.touching?;
        if touch.is_foe {
            // It runs on only when it did not touch its foe.
            self.record.run_away = 0.0;
        }
        if std::mem::replace(&mut self.hit, true) {
            return None;
        }
        Some(Fire::Touch {
            damage: self.record.damage,
            by: touch.by,
            blow: Blow {
                damage_type: self.record.damage_type,
                kick_impulse: self.record.kick_impulse,
                launch_heading: self.record.launch_heading,
                launch_pitch: self.record.launch_pitch,
                ..Blow::STAND_IN
            },
        })
    }

    /// Advance by `dt`.
    pub fn advance(
        &mut self,
        dt: f32,
        ctx: &ExecContext,
        clips: Option<&SharedClips>,
        rng: &mut dyn UnitRng,
    ) -> ChargeStep {
        let hit = self.touch(ctx);
        let mut step = self.go_on(dt, ctx, clips, rng);
        step.fires.extend(hit);
        step
    }

    fn go_on(
        &mut self,
        dt: f32,
        ctx: &ExecContext,
        clips: Option<&SharedClips>,
        rng: &mut dyn UnitRng,
    ) -> ChargeStep {
        match self.stage {
            LeapStage::Turn { left } => {
                let Some(foe) = ctx.foe_point else {
                    return ChargeStep::over();
                };
                if left > 0.0 && !can_thrust(ctx) {
                    self.stage = LeapStage::Turn { left: left - dt };
                    let way = ctx.foe_direction.unwrap_or(ctx.forward);
                    return ChargeStep::of(run(way, ctx.nominal_speed, dt));
                }
                let d = (foe - ctx.position).try_normalize().unwrap_or(ctx.forward);
                let m = self.record.forward;
                let tempo =
                    Vec3::new(d.x * m, d.y * m + self.record.up, d.z * m) * ctx.nominal_speed;
                self.clip = clips
                    .filter(|_| !is_unset_id(&self.record.animation))
                    .and_then(|t| t.pick(&self.record.animation, || rng.next_unit()))
                    .map(|p| p.clip);
                self.stage = LeapStage::Air {
                    tempo,
                    elapsed: 0.0,
                };
                ChargeStep::of(Movement::Leap {
                    by: Vec3::new(tempo.x, 0.0, tempo.z) * dt,
                    up: Some(tempo.y),
                })
            }
            LeapStage::Air { tempo, elapsed } => {
                let elapsed = elapsed + dt;
                let flat = Vec3::new(tempo.x, 0.0, tempo.z);
                self.stage = if (elapsed >= LANDING_AFTER && !ctx.airborne) || elapsed >= AIR_LIMIT
                {
                    let way = flat.try_normalize().unwrap_or(ctx.forward);
                    let left = self.record.run_away;
                    LeapStage::RunAway { way, left }
                } else {
                    LeapStage::Air { tempo, elapsed }
                };
                ChargeStep::of(Movement::Leap {
                    by: flat * dt,
                    up: None,
                })
            }
            LeapStage::RunAway { way, left } => {
                if left > 0.0 {
                    self.stage = LeapStage::RunAway {
                        way,
                        left: left - dt,
                    };
                    ChargeStep::of(run(way, ctx.nominal_speed, dt))
                } else {
                    // The record's wait is waited twice, before the turn to the foe and after it
                    // (`puppet-legged-sequences.md` section 2, T09-822).
                    self.clip = None;
                    self.stage = if self.record.rotate {
                        LeapStage::BeforeRotate {
                            left: self.record.wait_after,
                        }
                    } else {
                        LeapStage::Wait {
                            left: 2.0 * self.record.wait_after,
                        }
                    };
                    ChargeStep::of(Movement::Halt)
                }
            }
            LeapStage::Wait { left } => {
                if left > 0.0 {
                    self.stage = LeapStage::Wait { left: left - dt };
                    ChargeStep::of(Movement::Halt)
                } else {
                    ChargeStep::over()
                }
            }
            LeapStage::BeforeRotate { left } => {
                self.stage = if left > 0.0 {
                    LeapStage::BeforeRotate { left: left - dt }
                } else {
                    // The turn's time runs from the start of the wait before it.
                    LeapStage::Rotate {
                        elapsed: self.record.wait_after,
                    }
                };
                // It may turn from the start of this wait (`GenLeapStartRotate`).
                ChargeStep::of(Movement::FaceFoe)
            }
            LeapStage::Rotate { elapsed } => {
                if ctx.foe_point.is_none() || elapsed > ROTATE_LIMIT {
                    return ChargeStep::over();
                }
                if ctx.foe_angle_deg.is_some_and(|a| a.abs() >= FACED_ANGLE) {
                    self.stage = LeapStage::Rotate {
                        elapsed: elapsed + dt,
                    };
                } else {
                    let after = clips
                        .filter(|_| !is_unset_id(&self.record.after_animation))
                        .filter(|_| rng.next_unit() < self.record.after_probability)
                        .and_then(|t| t.pick(&self.record.after_animation, || rng.next_unit()));
                    let left = after.as_ref().map_or(self.record.wait_after, |p| {
                        p.seconds.max(self.record.wait_after)
                    });
                    self.clip = after.map(|p| p.clip);
                    self.stage = LeapStage::Wait { left };
                }
                ChargeStep::of(Movement::FaceFoe)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
enum OverStage {
    Turn {
        left: f32,
    },
    Approach,
    Over {
        /// `None` only in an older save: after the foe.
        way: Option<Vec3>,
        elapsed: f32,
    },
    Wait {
        left: f32,
    },
    /// Turning to the foe again before the behaviour ends.
    TurnAfter {
        left: f32,
    },
}

/// A run-over in progress.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RunOverRun {
    record: RunOverRecord,
    time: f32,
    kicked: bool,
    kick: Option<MeleeRun>,
    stage: OverStage,
    /// The charging emotion is still on (it goes when the foe is behind).
    charging: bool,
    /// The emotion to go back to.
    pub saved_emotion: u32,
}

impl RunOverRun {
    /// A run-over by `record`; `None` without a foe.
    pub fn start(
        record: &RunOverRecord,
        emotion: u32,
        ctx: &ExecContext,
        rng: &mut dyn UnitRng,
    ) -> Option<Self> {
        ctx.foe_direction?;
        let span = record.time_max - record.time_min;
        Some(Self {
            time: record.time_min + rng.next_unit() * span,
            record: record.clone(),
            kicked: false,
            kick: None,
            stage: OverStage::Turn { left: TURN_LIMIT },
            charging: true,
            saved_emotion: emotion,
        })
    }

    /// Whether the puppet shows the charging emotion now.
    #[must_use]
    pub fn charging(&self) -> bool {
        self.charging
            && !matches!(
                self.stage,
                OverStage::Turn { .. } | OverStage::TurnAfter { .. }
            )
    }

    /// The clip it plays now, if one (the kick).
    #[must_use]
    pub fn clip(&self) -> Option<&str> {
        self.kick.as_ref().and_then(MeleeRun::clip)
    }

    /// Advance by `dt`.
    pub fn advance(
        &mut self,
        dt: f32,
        ctx: &ExecContext,
        clips: Option<&SharedClips>,
        rng: &mut dyn UnitRng,
    ) -> ChargeStep {
        let speed = ctx.nominal_speed * self.record.speed;
        let behind = ctx.foe_angle_deg.is_some_and(|a| a.abs() > 90.0);
        // The run-over measures to its foe in 3-D, so one far above or below is not near.
        let away = ctx.foe_distance.or(ctx.horizontal_distance);
        match self.stage {
            OverStage::Turn { left } => {
                let Some(way) = ctx.foe_direction else {
                    return ChargeStep::over();
                };
                self.stage = if left > 0.0 && !can_thrust(ctx) {
                    OverStage::Turn { left: left - dt }
                } else {
                    OverStage::Approach
                };
                ChargeStep::of(run_at_foe(ctx, way, ctx.nominal_speed, dt))
            }
            OverStage::Approach => {
                let (Some(way), Some(distance)) = (ctx.foe_direction, away) else {
                    return ChargeStep::over();
                };
                let through = self.record.run_through;
                let step = ChargeStep::of(run_at_foe(ctx, way, speed, dt));
                if !behind && through >= 0.0 && distance >= through {
                    return step;
                }
                // `look_pitch` is 0 for one that walks.
                let ahead = ctx.forward * ctx.look_pitch.cos() + Vec3::Y * ctx.look_pitch.sin();
                self.stage = OverStage::Over {
                    // Without a distance of its own, at where its foe is now and not after him.
                    way: Some(if through >= 0.0 { ahead } else { way }),
                    elapsed: 0.0,
                };
                step
            }
            OverStage::Over { way, elapsed } => {
                let elapsed = elapsed + dt;
                self.stage = OverStage::Over { way, elapsed };
                self.charging &= !behind;
                let mut step = ChargeStep::of(match way {
                    Some(ahead) if ctx.flies => Movement::Fly {
                        to: ctx.position + ahead * (speed * self.time),
                        speed: Some(speed),
                    },
                    Some(ahead) => run(ahead, speed, dt),
                    None => {
                        let ahead = ctx.foe_direction.unwrap_or(ctx.forward);
                        run_at_foe(ctx, ahead, speed, dt)
                    }
                });
                let close = away.is_some_and(|d| d < self.record.kick_distance);
                if !self.kicked
                    && !is_unset_id(&self.record.kick.animation)
                    && close
                    && can_thrust(ctx)
                {
                    let first = self.record.kick.blasts.first();
                    let attack = MeleeAttack {
                        range: first.map_or(0.0, |b| b.radius),
                        damage: first.map_or(0.0, |b| b.damage),
                    };
                    self.kick = MeleeRun::start(&attack, Some(&self.record.kick), clips, rng, ctx);
                    self.kicked = self.kick.is_some();
                }
                if let Some(kick) = &mut self.kick {
                    let swung = kick.advance(dt, ctx);
                    step.fires = swung.fires;
                    if swung.done {
                        self.kick = None;
                    }
                }
                if elapsed >= self.time && self.kick.is_none() {
                    // Only a run that came to no kick stops and waits (T09-947).
                    self.stage = if self.kicked {
                        OverStage::TurnAfter { left: TURN_LIMIT }
                    } else {
                        OverStage::Wait {
                            left: self.record.post_wait,
                        }
                    };
                    self.charging = false;
                }
                step
            }
            OverStage::Wait { left } => {
                self.stage = if left > 0.0 {
                    OverStage::Wait { left: left - dt }
                } else {
                    OverStage::TurnAfter { left: TURN_LIMIT }
                };
                ChargeStep::of(Movement::Halt)
            }
            OverStage::TurnAfter { left } => {
                let Some(way) = ctx.foe_direction else {
                    return ChargeStep::over();
                };
                if left <= 0.0 || can_thrust(ctx) {
                    return ChargeStep::over();
                }
                self.stage = OverStage::TurnAfter { left: left - dt };
                ChargeStep::of(run_at_foe(ctx, way, speed, dt))
            }
        }
    }
}

#[cfg(test)]
#[path = "charge_tests.rs"]
mod tests;

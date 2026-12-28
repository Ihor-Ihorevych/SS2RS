//! A puppet's real `.cb` behaviour, compiled for the brain (roadmap T09-063): the typed file of
//! `ss2-format-cb` turned into the shapes the AI core already runs, [`crate::ai::Band`] lists for
//! [`crate::ai::band_lookup`] and [`crate::action_select`] handlers with the real weights, validity
//! terms and graphs.
//!
//! Specs: `docs/re/ai.md`, `brain-movement.md` section 2 (the band lookup), `behavior-action-choice.md`
//! (handlers and period), `behavior-action-classes.md`, `behavior-validity-terms.md`.
//!
//! ## What a compiled behaviour holds
//!
//! * The **behaviour-wide** handler, and per state its own handler plus the band lists of the
//!   three media. A band keeps its identifier (interned: [`crate::ai::BandId::Area`] is the index
//!   of its name in [`CompiledBehavior::area_name`], so equal names are one area as in
//!   `brain-movement.md` section 2.5), outer distance, mover, velocity multipliers, think-period
//!   timing and handler.
//! * An **action table**: every action of every handler gets an index
//!   ([`crate::enemy_attacks::AttackAction::Behavior`]) into [`CompiledBehavior::action`], which
//!   keeps the parsed class and members. Handlers hold only the weights, terms and graphs the
//!   selection needs.
//! * An `SBAList` action keeps its members as table entries of their own (so a member runs through
//!   the same path as a top-level action) and a [`ListEntry`] list with each member's validity
//!   term (T09-086); [`CompiledBehavior::list`] answers it.
//! * What the brain *does* with a chosen action is [`crate::brain::resolve_action`]'s business;
//!   this module is data only.
//!
//! ## The medium
//!
//! The band lists of a state are three, one per medium. Which one applies is the **puppet's**
//! answer (`brain-movement.md` section 2.1; [`crate::motion::Motion::medium`]), so the caller
//! passes it to [`crate::brain::plan`]; this module only holds the three lists.

use std::collections::BTreeMap;

use ss2_format_cb::{
    Action, ActionKind, CharacterBehavior, Graph, Medium, Moment as CbMoment,
    MomentHandler as CbHandler, Mover, MoverKind as CbMover, Term, TermKind as CbTerm,
    VelocityAdjuster,
};

use crate::action_select::{
    ActionEntry, ActionKind as SelectKind, ActionList, BandTiming, CombineOp, HealthMode, Moment,
    MomentHandler, TermKind, ValidityTerm, ValueGraph,
};
use crate::ai::{Band, BandId};
use crate::enemy_attacks::AttackAction;
use crate::movers::{MoverKind, WeaveGraph};

/// A band of a compiled state.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CompiledBand {
    /// The identifier (module docs).
    pub id: BandId,
    /// `cba_idArea`.
    pub name: String,
    /// `cba_fDistance`: the outer edge.
    pub distance: f32,
    /// The band's own mover; `None` for the bands without one (`TowardsFoe` then,
    /// `brain-movement.md` section 3.2).
    pub mover: Option<Mover>,
    /// `cba_avaVelocityAdjuster`: copied into the puppet's `en_ava` while the band applies.
    pub velocity: VelocityAdjuster,
    /// The think period graph and randomiser.
    pub timing: BandTiming,
    /// The band's handler.
    pub handler: MomentHandler<AttackAction>,
}

impl CompiledBand {
    /// The mover this band selects, as the movement catalogue's kind (`brain-movement.md` section
    /// 3.2). `puppet_rnd` is the puppet's fixed random number in `[0, 1)` (the circling
    /// direction draw, `behavior-mover-steering.md` section 3).
    #[must_use]
    pub fn mover_kind(&self, puppet_rnd: f32) -> MoverKind {
        self.mover
            .as_ref()
            .map_or(MoverKind::TowardsFoe, |m| mover_kind_of(m, puppet_rnd))
    }

    /// The direction-change times of a circling mover (`en_fChangeDirectionTimeMin` and `Max`,
    /// seconds), `None` for any other mover and for a circling one whose times are not both
    /// above zero (a time of 0 means it never turns round, `behavior-mover-steering.md` section 3).
    #[must_use]
    pub fn circle_flip(&self) -> Option<(f32, f32)> {
        match self.mover.as_ref().map(|m| &m.kind) {
            Some(CbMover::CircleAroundFoe {
                change_direction_time_min: min,
                change_direction_time_max: max,
                ..
            }) if *min > 0.0 && *max > 0.0 => Some((*min, *max)),
            _ => None,
        }
    }

    /// The mover's `mc_fSpeedMultiplier` (`en_fMoverMultiplier` while the mover runs): 1 for a
    /// band without a mover (the default `CMCTowardsFoe` has none to apply).
    #[must_use]
    pub fn mover_speed(&self) -> f32 {
        self.mover.as_ref().map_or(1.0, |m| m.speed_multiplier)
    }

    /// `mc_bLookAtFoe` of the band's mover: whether the puppet faces the foe while this band
    /// applies (else it faces where it walks). A band without a mover gets a default
    /// `CMCTowardsFoe`, whose flag is set.
    #[must_use]
    pub fn look_at_foe(&self) -> bool {
        self.mover.as_ref().is_none_or(|m| m.look_at_foe)
    }

    /// The band's share of `GetCurrentVelocityMultiplier`: its velocity adjuster's speed times
    /// the mover's ([`crate::motion::band_speed_multiplier`]; the puppet's own factors are the
    /// caller's).
    #[must_use]
    pub fn speed_factor(&self) -> f32 {
        crate::motion::band_speed_multiplier(&self.velocity, self.mover_speed())
    }
}

/// One member of an `SBAList` action: its action-table index and its validity term, evaluated by
/// the list itself (`behavior-generic-puppet.md` section 3: the member weights are not used).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ListEntry {
    /// The member's index in [`CompiledBehavior::action`].
    pub action: u32,
    /// `ba_pcValidityTerm`; a member whose term fails is skipped.
    pub term: Option<ValidityTerm>,
}

/// A compiled `.cb` state.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CompiledState {
    /// `cs_idState`.
    pub name: String,
    /// The state's handler.
    pub handler: MomentHandler<AttackAction>,
    bands: [Vec<CompiledBand>; 3],
    lookup: [Vec<Band<BandId>>; 3],
}

fn medium_slot(m: Medium) -> usize {
    match m {
        Medium::Land => 0,
        Medium::Air => 1,
        Medium::Water => 2,
    }
}

impl CompiledState {
    /// The bands of `medium`, ascending by distance.
    #[must_use]
    pub fn bands(&self, medium: Medium) -> &[CompiledBand] {
        &self.bands[medium_slot(medium)]
    }

    /// The same list in the shape [`crate::ai::band_lookup`] takes.
    #[must_use]
    pub fn lookup(&self, medium: Medium) -> &[Band<BandId>] {
        &self.lookup[medium_slot(medium)]
    }

    /// The band of `medium` with identifier `id`.
    #[must_use]
    pub fn band(&self, medium: Medium, id: BandId) -> Option<&CompiledBand> {
        self.bands(medium).iter().find(|b| b.id == id)
    }

    /// Whether a mover that runs at the foe in `medium` has a move period of its own: its goals are
    /// held for that long ([`crate::goal_point::HeldGoal`], T09-877).
    #[must_use]
    pub fn holds_goals(&self, medium: Medium) -> bool {
        self.bands(medium).iter().any(|b| {
            b.mover.as_ref().is_some_and(|m| {
                m.kind == CbMover::TowardsFoe && m.moving_period_override.is_some()
            })
        })
    }

    /// The seconds the mover of the band `id` holds a goal at `distance` metres from the foe: its own
    /// `mc_pgrMovingPeriodOverride`, else `period`.
    #[must_use]
    pub fn goal_period(
        &self,
        medium: Medium,
        id: Option<BandId>,
        distance: f32,
        period: f32,
    ) -> f32 {
        id.and_then(|id| self.band(medium, id))
            .and_then(|b| b.mover.as_ref()?.moving_period_override.as_ref())
            .and_then(|g| g.value(distance))
            .unwrap_or(period)
    }
}

/// A compiled behaviour (module docs).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CompiledBehavior {
    /// `cb_idName`.
    pub name: String,
    /// `cb_baAligment` (`BA_EVIL` is 1: the alignment the difficulty's enemy speed applies to).
    pub alignment: u32,
    /// `cb_fActiveRange`.
    pub active_range: f32,
    /// `cb_fSenseRange`: a foe nearer than this is sensed through walls (T09-109,
    /// [`crate::senses`]).
    pub sense_range: f32,
    /// `cb_fThreatRange`: a possible foe nearer than this takes over ([`crate::foe`]).
    pub threat_range: f32,
    /// `cb_pgrThinkPeriodOveride`: the brain's move period by the distance to the foe, instead of
    /// the global one ([`crate::navigation::move_period`]).
    pub think_period: Option<ss2_format_cb::Graph>,
    /// `cb_pgrAltitudeMin`: how high over its foe a flier or swimmer wants to be, by the
    /// distance to it.
    pub altitude_min: Option<ss2_format_cb::Graph>,
    /// `cb_pgrAltitudeMax`.
    pub altitude_max: Option<ss2_format_cb::Graph>,
    /// `fad_fAutoChangeFoeChance`: the chance of changing foes after an attack.
    pub auto_change_foe_chance: f32,
    /// `cb_fInitialReactionPeriod`: seconds before a first sighting makes a foe (negative: the
    /// default, [`crate::foe::DEFAULT_REACTION_PERIOD`]).
    pub initial_reaction_period: f32,
    /// The behaviour-wide handler.
    pub handler: MomentHandler<AttackAction>,
    /// The states in file order.
    pub states: Vec<CompiledState>,
    area_names: Vec<String>,
    actions: Vec<ActionKind>,
    lists: BTreeMap<u32, Vec<ListEntry>>,
    /// The named moments of a placed puppet's own handler ([`Self::with_instance`]), each as a
    /// handler of one `Action` list.
    named: BTreeMap<String, MomentHandler<AttackAction>>,
    /// The other lists of that handler, for the moments the engine raises: they come before the
    /// behaviour's own (T09-095).
    #[serde(default)]
    instance: Option<MomentHandler<AttackAction>>,
}

impl CompiledBehavior {
    /// Compile `cb`.
    ///
    /// # Errors
    /// A validity term, weight graph or enumeration the AI core cannot run (a graph class that is
    /// not a constant or linear graph, an unknown health mode or combiner operation): the
    /// caller keeps the stand-in for such a puppet. No shipped file has any.
    pub fn compile(cb: &CharacterBehavior) -> Result<Self, String> {
        let mut c = Compiler {
            area_names: Vec::new(),
            actions: Vec::new(),
            lists: BTreeMap::new(),
        };
        // Every band name first, so a `CBAVTCurrentArea` term can name any of them.
        for state in &cb.states {
            for medium in Medium::ALL {
                for band in state.bands(medium) {
                    c.intern(&band.name);
                }
            }
        }
        let handler = c.handler(&cb.handler)?;
        let mut states = Vec::with_capacity(cb.states.len());
        for state in &cb.states {
            let mut bands: [Vec<CompiledBand>; 3] = Default::default();
            let mut lookup: [Vec<Band<BandId>>; 3] = Default::default();
            for medium in Medium::ALL {
                let slot = medium_slot(medium);
                for band in state.bands(medium) {
                    let id = BandId::Area(c.intern(&band.name));
                    let timing = BandTiming {
                        period: band.period.as_ref().and_then(|g| graph(g).ok()),
                        randomize: band.period_randomize,
                    };
                    lookup[slot].push(Band {
                        id,
                        distance: band.distance,
                    });
                    bands[slot].push(CompiledBand {
                        id,
                        name: band.name.clone(),
                        distance: band.distance,
                        mover: band.mover.clone(),
                        velocity: band.velocity,
                        timing,
                        handler: c.handler(&band.handler)?,
                    });
                }
            }
            states.push(CompiledState {
                name: state.name.clone(),
                handler: c.handler(&state.handler)?,
                bands,
                lookup,
            });
        }
        Ok(Self {
            name: cb.name.clone(),
            alignment: cb.alignment,
            active_range: cb.active_range,
            sense_range: cb.sense_range,
            threat_range: cb.threat_range,
            think_period: cb.think_period_override.clone(),
            altitude_min: cb.altitude_min.clone(),
            altitude_max: cb.altitude_max.clone(),
            auto_change_foe_chance: cb.auto_change_foe_chance,
            initial_reaction_period: cb.initial_reaction_period,
            handler,
            states,
            area_names: c.area_names,
            actions: c.actions,
            lists: c.lists,
            named: BTreeMap::new(),
            instance: None,
        })
    }

    /// This behaviour with a puppet's own handler beside it: its lists for the moments the engine
    /// raises ([`Self::instance`]), and those whose moment no engine code raises (`LeftHand`,
    /// `Threat01` ...), which a script raises by name (`ExecuteAIMoment`).
    ///
    /// # Errors
    /// As [`Self::compile`].
    pub fn with_instance(&self, instance: &CbHandler) -> Result<Self, String> {
        let mut c = Compiler {
            area_names: self.area_names.clone(),
            actions: self.actions.clone(),
            lists: self.lists.clone(),
        };
        let mut named = BTreeMap::new();
        for list in &instance.lists {
            let CbMoment::Other(name) = &list.moment else {
                continue;
            };
            let mut one = list.clone();
            one.moment = CbMoment::Action;
            let handler = c.handler(&CbHandler { lists: vec![one] })?;
            named.insert(name.clone(), handler);
        }
        let own = c.handler(instance)?;
        Ok(Self {
            area_names: c.area_names,
            actions: c.actions,
            lists: c.lists,
            named,
            instance: (!own.lists.is_empty()).then_some(own),
            ..self.clone()
        })
    }

    /// The puppet's own handler, tried before the band's, the state's and the behaviour's
    /// ([`Self::with_instance`], T09-095).
    #[must_use]
    pub fn instance(&self) -> Option<&MomentHandler<AttackAction>> {
        self.instance.as_ref()
    }

    /// The handler of the named moment `name` ([`Self::with_instance`]).
    #[must_use]
    pub fn named_moment(&self, name: &str) -> Option<&MomentHandler<AttackAction>> {
        self.named.get(name)
    }

    /// The index of the state called `name` (first match, `brain-movement.md` section 2.2 step 1).
    #[must_use]
    pub fn state_index(&self, name: &str) -> Option<usize> {
        self.states.iter().position(|s| s.name == name)
    }

    /// The state a puppet starts in: the state the placed puppet names (`en_idDefaultState`) when
    /// the behaviour has it, else `Default`, else the first state (`brain-assignment.md` section
    /// 6: in 101 of 2,276 placed puppets the stored state is not one of the behaviour's own, and
    /// the original then has no current state; this crate keeps the puppet in a sensible one).
    #[must_use]
    pub fn initial_state(&self, wanted: Option<&str>) -> usize {
        wanted
            .and_then(|n| self.state_index(n))
            .or_else(|| self.state_index("Default"))
            .unwrap_or(0)
    }

    /// The name of an interned band identifier.
    #[must_use]
    pub fn area_name(&self, id: BandId) -> Option<&str> {
        match id {
            BandId::Area(i) => self.area_names.get(usize::from(i)).map(String::as_str),
            _ => None,
        }
    }

    /// The parsed action behind an [`AttackAction::Behavior`] index.
    #[must_use]
    pub fn action(&self, index: u32) -> Option<&ActionKind> {
        self.actions.get(index as usize)
    }

    /// The members of the `SBAList` action at `index`, in stored order (`None` for any other
    /// action).
    #[must_use]
    pub fn list(&self, index: u32) -> Option<&[ListEntry]> {
        self.lists.get(&index).map(Vec::as_slice)
    }

    /// How many actions the table holds.
    #[must_use]
    pub fn action_count(&self) -> usize {
        self.actions.len()
    }
}

struct Compiler {
    area_names: Vec<String>,
    actions: Vec<ActionKind>,
    lists: BTreeMap<u32, Vec<ListEntry>>,
}

impl Compiler {
    fn intern(&mut self, name: &str) -> u16 {
        let i = self
            .area_names
            .iter()
            .position(|n| n == name)
            .unwrap_or_else(|| {
                self.area_names.push(name.to_string());
                self.area_names.len() - 1
            });
        u16::try_from(i).unwrap_or(u16::MAX)
    }

    fn handler(&mut self, h: &CbHandler) -> Result<MomentHandler<AttackAction>, String> {
        let mut lists = Vec::new();
        for list in &h.lists {
            let Some(moment) = moment(&list.moment) else {
                // A moment name no code raises (none in the shipped files): nothing can ask for it.
                continue;
            };
            let mut actions = Vec::with_capacity(list.actions.len());
            for a in &list.actions {
                let kind = match &a.kind {
                    ActionKind::NoAction => SelectKind::NoAction,
                    ActionKind::PassOn => SelectKind::PassOn,
                    _ => SelectKind::Act(AttackAction::Behavior(self.add_action(a)?)),
                };
                actions.push(ActionEntry {
                    kind,
                    weight: a.weight,
                    term: a.term.as_ref().map(|t| self.term(t)).transpose()?,
                    over_distance: a.weight_over_distance.as_ref().map(graph).transpose()?,
                    over_health: a.weight_over_health.as_ref().map(graph).transpose()?,
                    over_area: a.weight_over_area.as_ref().map(graph).transpose()?,
                });
            }
            lists.push(ActionList { moment, actions });
        }
        Ok(MomentHandler { lists })
    }

    /// Put `a` in the action table, then (for an `SBAList`) its members after it, recursively.
    fn add_action(&mut self, a: &Action) -> Result<u32, String> {
        let index = u32::try_from(self.actions.len()).map_err(|e| e.to_string())?;
        self.actions.push(a.kind.clone());
        if let ActionKind::List { actions, .. } = &a.kind {
            let mut entries = Vec::with_capacity(actions.len());
            for member in actions {
                let term = member.term.as_ref().map(|t| self.term(t)).transpose()?;
                entries.push(ListEntry {
                    action: self.add_action(member)?,
                    term,
                });
            }
            self.lists.insert(index, entries);
        }
        Ok(index)
    }

    fn term(&mut self, t: &Term) -> Result<ValidityTerm, String> {
        let kind = match &t.kind {
            CbTerm::Health {
                observation,
                value,
                accumulative,
            } => TermKind::Health {
                mode: match observation {
                    0 => HealthMode::Below,
                    1 => HealthMode::Above,
                    2 => HealthMode::DroppedBelow,
                    3 => HealthMode::HealedAbove,
                    4 => HealthMode::DroppedEvery,
                    5 => HealthMode::HealedEvery,
                    n => return Err(format!("health observation {n}")),
                },
                value: *value,
                accumulative: *accumulative,
            },
            CbTerm::CurrentStateDuration(d) => TermKind::CurrentStateDuration(*d),
            CbTerm::FoeAngle {
                heading_min,
                heading_max,
                pitch_min,
                pitch_max,
            } => TermKind::FoeAngle {
                heading_min: *heading_min,
                heading_max: *heading_max,
                pitch_min: *pitch_min,
                pitch_max: *pitch_max,
            },
            CbTerm::FoeIsPlayer => TermKind::FoeIsPlayer,
            CbTerm::HasTool(id) => TermKind::HasTool(id.clone()),
            CbTerm::PlayerDistance(d) => TermKind::PlayerDistance(*d),
            CbTerm::CurrentArea(name) => TermKind::CurrentArea(
                self.area_names
                    .iter()
                    .position(|n| n == name)
                    .map_or(u32::MAX, |i| BandId::Area(i as u16).raw()),
            ),
            CbTerm::HasFoe => TermKind::HasFoe,
            CbTerm::HasFoeCandidate => TermKind::HasFoeCandidate,
            CbTerm::KnockOut => TermKind::KnockOut,
            CbTerm::MeleeSuccess => TermKind::MeleeSuccess,
            CbTerm::Combiner { a, b, operation } => TermKind::Combiner {
                a: a.as_ref().map(|t| self.term(t)).transpose()?.map(Box::new),
                b: b.as_ref().map(|t| self.term(t)).transpose()?.map(Box::new),
                op: match operation {
                    0 => CombineOp::And,
                    1 => CombineOp::Or,
                    n => return Err(format!("term combiner operation {n}")),
                },
            },
            CbTerm::WarMeasure {
                measure,
                past_period,
            } => TermKind::WarMeasure {
                measure: *measure,
                past_period: *past_period,
            },
            CbTerm::Unknown { class } => return Err(format!("unknown term class {class}")),
        };
        Ok(ValidityTerm {
            not_true: t.not_true,
            kind,
        })
    }
}

fn moment(m: &CbMoment) -> Option<Moment> {
    Some(match m {
        CbMoment::Action => Moment::Action,
        CbMoment::Idle => Moment::Idle,
        CbMoment::Damage => Moment::Damage,
        CbMoment::FoeAssigned => Moment::FoeAssigned,
        CbMoment::BeginState => Moment::BeginState,
        CbMoment::EndState => Moment::EndState,
        CbMoment::Born => Moment::Born,
        CbMoment::AllFoesDied => Moment::AllFoesDied,
        CbMoment::ToolPicked => Moment::ToolPicked,
        CbMoment::StartRiding => Moment::StartRiding,
        CbMoment::StopRiding => Moment::StopRiding,
        CbMoment::Empty => Moment::Empty,
        CbMoment::Other(_) => return None,
    })
}

/// Read and compile the `.cb` file at `path` of `vfs`.
///
/// # Errors
/// The path or file is bad, the file does not decode, or it cannot be compiled
/// ([`CompiledBehavior::compile`]).
pub fn load(vfs: &dyn ss2_vfs::Vfs, path: &str) -> Result<CompiledBehavior, String> {
    let vpath = ss2_vfs::VfsPath::new(path).map_err(|e| format!("{path}: {e}"))?;
    let bytes = vfs.read(&vpath).map_err(|e| format!("{path}: {e}"))?;
    let cb = CharacterBehavior::from_bytes(&bytes).map_err(|e| format!("{path}: {e}"))?;
    CompiledBehavior::compile(&cb).map_err(|e| format!("{path}: {e}"))
}

/// A graph as the evaluator's [`ValueGraph`]: a constant stays one, a linear graph becomes its
/// control points with both scales folded in.
fn graph(g: &Graph) -> Result<ValueGraph, String> {
    match g {
        Graph::Constant(c) => Ok(ValueGraph::Constant(*c)),
        Graph::Linear {
            x_scale,
            y_scale,
            points,
        } => {
            if *x_scale == 0.0 || !x_scale.is_finite() {
                return Err("a linear graph with a zero x scale".to_string());
            }
            Ok(ValueGraph::Points(
                points
                    .iter()
                    .map(|(x, y)| (x / x_scale, y * y_scale))
                    .collect(),
            ))
        }
        Graph::Other { class, .. } => Err(format!("graph class {class}")),
    }
}

/// The mover a `.cb` or `.ep` mover record stands for as the movement catalogue's kind
/// (`puppet_rnd` draws the circling direction); the classes this crate has no steering for
/// (the marker movers) walk straight at the foe.
#[must_use]
pub fn mover_kind_of(mover: &Mover, puppet_rnd: f32) -> MoverKind {
    match &mover.kind {
        // An air attack is flown by `crate::air_pass`; this is its kind for everything else.
        CbMover::TowardsFoe | CbMover::AirAttack { .. } | CbMover::Other => MoverKind::TowardsFoe,
        CbMover::DontMove | CbMover::Dummy => MoverKind::DontMove,
        CbMover::AwayFromFoe => MoverKind::AwayFromFoe,
        CbMover::CircleAroundFoe {
            initial_direction, ..
        } => MoverKind::CircleAroundFoe {
            // `ICD_RANDOM` 0 and the unaltered 3 draw (module docs of `crate::movers`),
            // `ICD_LEFT` 1 and `ICD_RIGHT` 2 are fixed.
            circle_right: match initial_direction {
                1 => false,
                2 => true,
                _ => puppet_rnd > 0.5,
            },
        },
        CbMover::PatternMoving {
            period,
            period_max,
            h_angle_min,
            h_angle_max,
            multiplier,
        } => MoverKind::PatternMoving {
            period_min: *period,
            period_max: *period_max,
            angle_min: h_angle_min.as_ref().and_then(WeaveGraph::from_cb),
            angle_max: h_angle_max.as_ref().and_then(WeaveGraph::from_cb),
            multiplier: multiplier.as_ref().and_then(WeaveGraph::from_cb),
            from: None,
        },
        CbMover::StayInArea { .. } => MoverKind::StayInArea,
    }
}

#[cfg(test)]
#[path = "behavior_tests.rs"]
pub(crate) mod tests;

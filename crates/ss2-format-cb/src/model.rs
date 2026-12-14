//! The typed model of a `.cb` file (`docs/re/ai.md`, `behavior-action-choice.md`,
//! `behavior-action-classes.md`, `brain-movement.md`).

/// The medium a band list belongs to (`brain-movement.md` section 2.2 step 3: the puppet's
/// "dip content").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Medium {
    /// `DC_LAND` (0): `cs_dcLand`.
    Land,
    /// `DC_AIR` (1): `cs_dcAir`.
    Air,
    /// `DC_WATER` (2): `cs_dcWater`.
    Water,
}

impl Medium {
    /// The three media in file order.
    pub const ALL: [Self; 3] = [Self::Land, Self::Air, Self::Water];
}

/// A decoded `.cb` file: one character's behaviour.
#[derive(Clone, Debug, PartialEq)]
pub struct CharacterBehavior {
    /// `cb_idName`.
    pub name: String,
    /// `cb_baAligment` (`EBrainAligment`: 0 good, 1 evil, 2 neutral, 3 semi-neutral).
    pub alignment: u32,
    /// `cb_fActiveRange`: the first of the three range members, which the distance ratio of the
    /// action-selection record is divided by (`brain-movement.md` section 2.2 step 5).
    pub active_range: f32,
    /// `cb_fSenseRange`.
    pub sense_range: f32,
    /// `cb_fThreatRange`.
    pub threat_range: f32,
    /// `cb_fInitialReactionPeriod` (`-1` in every shipped file: disabled).
    pub initial_reaction_period: f32,
    /// `fad_fAutoChangeFoeChance`.
    pub auto_change_foe_chance: f32,
    /// `cb_pgrThinkPeriodOveride`: read by the mover period, not by the think oscillator.
    pub think_period_override: Option<Graph>,
    /// `cb_pgrAltitudeMin` (flyers).
    pub altitude_min: Option<Graph>,
    /// `cb_pgrAltitudeMax` (flyers).
    pub altitude_max: Option<Graph>,
    /// `gdc_ahActionHandler`: the behaviour-wide handler.
    pub handler: MomentHandler,
    /// `cb_acsCharacterStates`, in file order.
    pub states: Vec<State>,
}

impl CharacterBehavior {
    /// The first state called `name` (`brain-movement.md` section 2.2 step 1: "first match") and
    /// its index.
    #[must_use]
    pub fn state_named(&self, name: &str) -> Option<(usize, &State)> {
        self.states.iter().enumerate().find(|(_, s)| s.name == name)
    }
}

/// One `.cb` state (`CCharacterState`).
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    /// `cs_idState`.
    pub name: String,
    /// `cs_dcLand`: the land bands, ascending by distance.
    pub land: Vec<Band>,
    /// `cs_dcAir`.
    pub air: Vec<Band>,
    /// `cs_dcWater`.
    pub water: Vec<Band>,
    /// `cs_mhAIMomentHandler`: the state-level handler.
    pub handler: MomentHandler,
}

impl State {
    /// The band list of `medium`.
    #[must_use]
    pub fn bands(&self, medium: Medium) -> &[Band] {
        match medium {
            Medium::Land => &self.land,
            Medium::Air => &self.air,
            Medium::Water => &self.water,
        }
    }
}

/// One distance band (`CCustomBehaviorArea`).
#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    /// `cba_idArea`: the band's identifier (31 distinct in the data; compared by identity).
    pub name: String,
    /// `cba_fDistance`: the band's outer edge.
    pub distance: f32,
    /// `cba_pmcMoveCharacter`: `None` for the 57 bands without a mover.
    pub mover: Option<Mover>,
    /// `cba_pgrActionFrequencyOverAreaRatio`: the time between two think points (seconds) over
    /// the area ratio. Present in every shipped band, a constant in all of them.
    pub period: Option<Graph>,
    /// `cba_fActionPeriodRandomizeMultiplier`.
    pub period_randomize: f32,
    /// `cba_mhAIMomentHandler`: the band's handler.
    pub handler: MomentHandler,
    /// `cba_avaVelocityAdjuster`: the five `en_ava` multipliers.
    pub velocity: VelocityAdjuster,
}

/// `SAreaVelocityAdjuster`: copied into the puppet's `en_ava` while the band applies.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VelocityAdjuster {
    /// `ava_fAccelerationMultiplier`.
    pub acceleration: f32,
    /// `ava_fDeccelerationMultiplier`.
    pub deceleration: f32,
    /// `ava_fSpeedMultiplier`.
    pub speed: f32,
    /// `ava_fMovingRotationMultiplier`.
    pub moving_rotation: f32,
    /// `ava_fStandingRotationMultiplier`.
    pub standing_rotation: f32,
}

impl Default for VelocityAdjuster {
    /// No band: `1, 1, 1, 1, 1` (`brain-movement.md` section 2.3).
    fn default() -> Self {
        Self {
            acceleration: 1.0,
            deceleration: 1.0,
            speed: 1.0,
            moving_rotation: 1.0,
            standing_rotation: 1.0,
        }
    }
}

// ---- graphs ---------------------------------------------------------------------------------

/// A value graph (`CGraph` and its subclasses, `Engine.dll`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Graph {
    /// `CValueGraph`: a constant (the y of its one control point times the graph's scale).
    Constant(f32),
    /// `CLinearGraph`: piecewise linear control points `(x, y)`, flat before the first and after
    /// the last. `x_scale` multiplies the argument first, `y_scale` the result.
    Linear {
        /// `CLinearGraph.1`.
        x_scale: f32,
        /// `CGraph.7`.
        y_scale: f32,
        /// The control points in stored order.
        points: Vec<(f32, f32)>,
    },
    /// A graph class this reader does not evaluate (`CSineGraph`, `CStepUpGraph`,
    /// `CStepDownGraph`, `CCombineGraph`, ...): only its class and control points are kept.
    Other {
        /// The saved class name.
        class: String,
        /// `CGraph.7`: the graph's own scale (the amplitude of the sine graphs of
        /// `CMCPatternMoving`).
        scale: f32,
        /// The control points of the first point list the object has, if any.
        points: Vec<(f32, f32)>,
    },
}

impl Graph {
    /// The value at `x`; `None` for a class this reader does not evaluate.
    #[must_use]
    pub fn value(&self, x: f32) -> Option<f32> {
        match self {
            Self::Constant(c) => Some(*c),
            Self::Linear {
                x_scale,
                y_scale,
                points,
            } => {
                let x = x * x_scale;
                let (first, last) = (points.first()?, points.last()?);
                if points.len() == 1 || x <= first.0 {
                    return Some(first.1 * y_scale);
                }
                if x >= last.0 {
                    return Some(last.1 * y_scale);
                }
                for pair in points.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    if x <= b.0 {
                        let span = b.0 - a.0;
                        let y = if span <= 0.0 {
                            b.1
                        } else {
                            a.1 + (b.1 - a.1) * ((x - a.0) / span)
                        };
                        return Some(y * y_scale);
                    }
                }
                Some(last.1 * y_scale)
            }
            Self::Other { .. } => None,
        }
    }

    /// The saved class name.
    #[must_use]
    pub fn class_name(&self) -> &str {
        match self {
            Self::Constant(_) => "CValueGraph",
            Self::Linear { .. } => "CLinearGraph",
            Self::Other { class, .. } => class,
        }
    }
}

// ---- movers ---------------------------------------------------------------------------------

/// A band's mover (`CMoveCharacter` subclass): the class and its members.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Mover {
    /// The saved class name (`CMCTowardsFoe`, ...).
    pub class: String,
    /// What the class is and its own members.
    pub kind: MoverKind,
    /// `mc_fSpeedMultiplier` (the puppet's `en_fMoverMultiplier` while the mover runs).
    pub speed_multiplier: f32,
    /// `mc_bLookAtFoe`.
    pub look_at_foe: bool,
    /// `mc_pgrMovingPeriodOverride`.
    pub moving_period_override: Option<Graph>,
    /// `mc_fAutoOffTime` (`-1` in every shipped band mover).
    pub auto_off_time: f32,
    /// `mc_fAutoOffDistance`.
    pub auto_off_distance: f32,
}

/// The mover classes the bands of the shipped files use, with their own members.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum MoverKind {
    /// `CMCTowardsFoe`.
    TowardsFoe,
    /// `CMCDontMove`.
    DontMove,
    /// `CMCAwayFromFoe`.
    AwayFromFoe,
    /// `CMCDummy`.
    Dummy,
    /// `CMCCircleAroundFoe`.
    CircleAroundFoe {
        /// `mc_fInnerRange`.
        inner_range: f32,
        /// `mc_fOuterRange`.
        outer_range: f32,
        /// `en_fChangeDirectionTimeMin`.
        change_direction_time_min: f32,
        /// `en_fChangeDirectionTimeMax`.
        change_direction_time_max: f32,
        /// `en_icdInitialDirection` (`InitialCirclingDirection`: 0 random per the movers spec,
        /// 1 and 2 the two fixed ways).
        initial_direction: u32,
    },
    /// `CMCPatternMoving`.
    PatternMoving {
        /// `pm_fPatternPeriod`.
        period: f32,
        /// `pm_fPatternPeriodMax`.
        period_max: f32,
        /// `pm_pgrHAngleMin`.
        h_angle_min: Option<Graph>,
        /// `pm_pgrHAngleMax`.
        h_angle_max: Option<Graph>,
        /// `pm_pgrPatternMultiplier`.
        multiplier: Option<Graph>,
    },
    /// `CMCStayInArea`.
    StayInArea {
        /// `mc_fInnerRange`.
        inner_range: f32,
        /// `mc_fOuterRange`.
        outer_range: f32,
    },
    /// `CMCAirAttack`: a flier's straight passes over its foe.
    AirAttack {
        /// `mc_pgrAltitude`: the height over the foe, over the signed horizontal distance.
        altitude: Option<Graph>,
        /// `mc_pgrMaxAltitude`.
        max_altitude: Option<Graph>,
        /// `mc_fAltitudeCorrectingFactor`.
        altitude_factor: f32,
        /// `mc_fFreezeDirectionDistance`.
        freeze_distance: f32,
        /// `mc_fMaxFlyAwayDistanceDistance` (`-1`: no limit).
        max_fly_away: f32,
    },
    /// Any other saved mover class (only the common members are kept).
    Other,
}

// ---- moments, handlers, actions ---------------------------------------------------------------

/// The key of an action list (`bal_idMoment`): the AI moments of `behavior-action-choice.md`
/// section 3.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Moment {
    /// `Action`.
    Action,
    /// `Idle`.
    Idle,
    /// `Damage`.
    Damage,
    /// `FoeAssigned`.
    FoeAssigned,
    /// `BeginState`.
    BeginState,
    /// `EndState`.
    EndState,
    /// `Born`.
    Born,
    /// `AllFoesDied`.
    AllFoesDied,
    /// `ToolPicked`.
    ToolPicked,
    /// `StartRiding`.
    StartRiding,
    /// `StopRiding`.
    StopRiding,
    /// The empty identifier.
    Empty,
    /// Any other name.
    Other(String),
}

impl Moment {
    /// The moment named `name`.
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name {
            "Action" => Self::Action,
            "Idle" => Self::Idle,
            "Damage" => Self::Damage,
            "FoeAssigned" => Self::FoeAssigned,
            "BeginState" => Self::BeginState,
            "EndState" => Self::EndState,
            "Born" => Self::Born,
            "AllFoesDied" => Self::AllFoesDied,
            "ToolPicked" => Self::ToolPicked,
            "StartRiding" => Self::StartRiding,
            "StopRiding" => Self::StopRiding,
            "" => Self::Empty,
            other => Self::Other(other.to_string()),
        }
    }
}

/// `CAIMomentHandler`: action lists per moment, in stored order.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MomentHandler {
    /// The lists (`caimh_amhMomentHandlers`).
    pub lists: Vec<ActionList>,
}

impl MomentHandler {
    /// The first list for `moment`.
    #[must_use]
    pub fn list(&self, moment: &Moment) -> Option<&ActionList> {
        self.lists.iter().find(|l| &l.moment == moment)
    }
}

/// `CBehaviorActionList`: the actions one moment can choose among.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ActionList {
    /// `bal_idMoment`.
    pub moment: Moment,
    /// `bal_abaActions`, in stored order.
    pub actions: Vec<Action>,
}

/// One entry of an action list (`CBehaviorAction` plus its subclass).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Action {
    /// `ba_fWeight`.
    pub weight: f32,
    /// `ba_pcValidityTerm`.
    pub term: Option<Term>,
    /// `ba_pgrWeightOverHealthMultiplier` (null in every shipped action).
    pub weight_over_health: Option<Graph>,
    /// `ba_pgrWeightOverDistanceMultiplier`.
    pub weight_over_distance: Option<Graph>,
    /// `ba_pgrWeightOverAreaRatioMultiplier`.
    pub weight_over_area: Option<Graph>,
    /// The class and its own members.
    pub kind: ActionKind,
}

impl Action {
    /// This action and every action nested inside it (`SBAList` groups), depth first.
    pub fn visit(&self, f: &mut dyn FnMut(&Action)) {
        f(self);
        if let ActionKind::List { actions, .. } = &self.kind {
            for a in actions {
                a.visit(f);
            }
        }
    }
}

/// `SBAShoot`'s own members.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ShootAction {
    /// `as_idShoot`: the id of a shooting process of the puppet's `.ep`.
    pub id: String,
    /// `sp_ctMinShoots`.
    pub min_shoots: i32,
    /// `sp_ctMaxShoots`.
    pub max_shoots: i32,
    /// `sp_pgrShootWhileMovingOverDistanceRatio`.
    pub while_moving_over_distance: Option<Graph>,
    /// `sp_pgrShootWhileMovingOverAreaRatio`.
    pub while_moving_over_area: Option<Graph>,
    /// `sp_pgrShootCountMultiplierOverDistanceRatio`.
    pub count_over_distance: Option<Graph>,
    /// `sp_pgrShootCountMultiplierOverAreaRatio`.
    pub count_over_area: Option<Graph>,
}

/// `SBALocalMove`'s own members (a short scripted step).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LocalMoveAction {
    /// `balm_fHeading`.
    pub heading: f32,
    /// `balm_fFwdVelocityRatio`.
    pub forward_velocity_ratio: f32,
    /// `balm_fUpVelocityRatio`.
    pub up_velocity_ratio: f32,
    /// `balm_fVelocityRatioClamp`.
    pub velocity_ratio_clamp: f32,
    /// `balm_bForcePose`.
    pub force_pose: bool,
    /// `balm_mapPose`.
    pub pose: u32,
    /// `balm_bDisableStrafing`.
    pub disable_strafing: bool,
    /// `balm_bLookAhead`.
    pub look_ahead: bool,
    /// `balm_fWaitBeforeMove`.
    pub wait_before_move: f32,
    /// `balm_fAutoOffTime`.
    pub auto_off_time: f32,
    /// `balm_fWaitAfterMove`.
    pub wait_after_move: f32,
}

/// The action classes. Names are the saved ones; the `S`-twin and `C` spellings of a class are
/// one variant.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ActionKind {
    /// `CBANoAction` ("Do nothing"): succeeds, does nothing.
    NoAction,
    /// `CBADefaultAction` ("Pass on handling"): always fails, so the next level is tried.
    PassOn,
    /// `SBAShoot`.
    Shoot(Box<ShootAction>),
    /// `SBAMelee`: `mel_idMeleeAttack`.
    Melee {
        /// The id of a melee attack of the puppet's `.ep`.
        id: String,
    },
    /// `SBAAnimation`.
    Animation {
        /// `baa_idAnimation`.
        id: String,
        /// `baa_bMoveDuringAnimation`.
        move_during: bool,
    },
    /// `CBAPlaySound`.
    PlaySound {
        /// `bacs_idSoundInScheme`.
        id: String,
        /// `bacs_fVolume`.
        volume: f32,
        /// `bacs_fPitch`.
        pitch: f32,
        /// `bacs_fPitchRnd`.
        pitch_random: f32,
    },
    /// `SBAList`: a named group run in order.
    List {
        /// `bal_strName`.
        name: String,
        /// `bal_abaActions`.
        actions: Vec<Action>,
    },
    /// `SBAChangeState`: `bacs_idNewState`.
    ChangeState {
        /// The state to switch to.
        state: String,
    },
    /// `SBARunOverFoe`.
    RunOverFoe {
        /// `rof_idRunOverFoe`.
        id: String,
        /// `rof_fRunOverFoeTimeMin`.
        time_min: f32,
        /// `rof_fRunOverFoeTimeMax`.
        time_max: f32,
        /// `rof_fRunTroughDistance`.
        run_through_distance: f32,
    },
    /// `SBALeapOntoFoe`: `lof_idLeapAttack`.
    LeapOntoFoe {
        /// The id of a leap attack of the puppet's `.ep`.
        id: String,
    },
    /// `SBALocalMove`.
    LocalMove(Box<LocalMoveAction>),
    /// `CBAForcePlayerFoe`.
    ForcePlayerFoe {
        /// `bafpf_fhFoeHostility`.
        hostility: u32,
        /// `bafpf_fAutoOffTime`.
        auto_off_time: f32,
    },
    /// `SBADie`.
    Die,
    /// `CBACrouch`.
    Crouch,
    /// `CBAWait`.
    Wait {
        /// `baw_bMoveDuringWait`.
        move_during: bool,
        /// `baw_fMinPeriod`.
        min_period: f32,
        /// `baw_fMaxPeriod`.
        max_period: f32,
    },
    /// `CBAChangeMovingAbilities`.
    ChangeMovingAbilities {
        /// `bacma_maToAdd`.
        to_add: u32,
        /// `bacma_maToRemove`.
        to_remove: u32,
    },
    /// `SBAEmotion`.
    Emotion {
        /// `bae_ceEmotion`.
        emotion: u32,
        /// `bae_fAutoOffTime`.
        auto_off_time: f32,
    },
    /// `SBAShieldStatus`.
    ShieldStatus {
        /// `bass_cssChieldStatus`.
        status: u32,
        /// `bass_fAutoOffTime`.
        auto_off_time: f32,
    },
    /// `SBAThrowMacroEvent`: `tme_idMAcroEvent`.
    ThrowMacroEvent {
        /// The macro event name.
        event: String,
    },
    /// `CBAThrowPickedTool`: `batt_idThrowDescription`.
    ThrowPickedTool {
        /// The throw description id (may be empty).
        id: String,
    },
    /// `CBAPlayerAssigning` (the saved name of `CBAFoeAssigning`).
    PlayerAssigning {
        /// `pa_bAllowPlayerToBeFoe`.
        allow_player: bool,
        /// `pa_bAllowNonPlayerToBeFoe`.
        allow_non_player: bool,
    },
    /// `CBALoseFoe`.
    LoseFoe,
    /// `CBAStopMoving`.
    StopMoving,
    /// `CBAStopUsingTactic`.
    StopUsingTactic,
    /// `CBAReuseTactic`.
    ReuseTactic,
    /// A class this reader does not know: kept so it can be counted and listed.
    Unknown {
        /// The saved class name.
        class: String,
    },
}

impl ActionKind {
    /// The saved class name (for the classes with an `S` twin, the `S` spelling the data uses).
    #[must_use]
    pub fn class_name(&self) -> &str {
        match self {
            Self::NoAction => "CBANoAction",
            Self::PassOn => "CBADefaultAction",
            Self::Shoot(_) => "SBAShoot",
            Self::Melee { .. } => "SBAMelee",
            Self::Animation { .. } => "SBAAnimation",
            Self::PlaySound { .. } => "CBAPlaySound",
            Self::List { .. } => "SBAList",
            Self::ChangeState { .. } => "SBAChangeState",
            Self::RunOverFoe { .. } => "SBARunOverFoe",
            Self::LeapOntoFoe { .. } => "SBALeapOntoFoe",
            Self::LocalMove(_) => "SBALocalMove",
            Self::ForcePlayerFoe { .. } => "CBAForcePlayerFoe",
            Self::Die => "SBADie",
            Self::Crouch => "CBACrouch",
            Self::Wait { .. } => "CBAWait",
            Self::ChangeMovingAbilities { .. } => "CBAChangeMovingAbilities",
            Self::Emotion { .. } => "SBAEmotion",
            Self::ShieldStatus { .. } => "SBAShieldStatus",
            Self::ThrowMacroEvent { .. } => "SBAThrowMacroEvent",
            Self::ThrowPickedTool { .. } => "CBAThrowPickedTool",
            Self::PlayerAssigning { .. } => "CBAPlayerAssigning",
            Self::LoseFoe => "CBALoseFoe",
            Self::StopMoving => "CBAStopMoving",
            Self::StopUsingTactic => "CBAStopUsingTactic",
            Self::ReuseTactic => "CBAReuseTactic",
            Self::Unknown { class } => class,
        }
    }
}

// ---- validity terms ----------------------------------------------------------------------------

/// A validity term: the negation flag every term carries and its class.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Term {
    /// `vt_bNotTrue`.
    pub not_true: bool,
    /// The class and its own members.
    pub kind: TermKind,
}

/// The term classes (`behavior-action-classes.md` section 3). Classes the shipped files never
/// use are read too, from the member names of the spec.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum TermKind {
    /// `SBAVTHealth`.
    Health {
        /// `vth_hoObservation` (`HealthObservation`, 0 to 5).
        observation: u32,
        /// `vth_slValue`.
        value: i32,
        /// `vth_bAccumulative`.
        accumulative: bool,
    },
    /// `CBAVTCurrentStateDuration`: `csd_fCurrentStateDuration`.
    CurrentStateDuration(f32),
    /// `CBAVTFoeAngle`.
    FoeAngle {
        /// `fa_fHeadingMin`.
        heading_min: f32,
        /// `fa_fHeadingMax`.
        heading_max: f32,
        /// `fa_fPitchMin`.
        pitch_min: f32,
        /// `fa_fPitchMax`.
        pitch_max: f32,
    },
    /// `CBAVTFoeIsPlayer`.
    FoeIsPlayer,
    /// `CBAVTHasTool`: `csd_idTool`.
    HasTool(String),
    /// `CBAVTPlayerDistance`: `pd_fPlayerDistance`.
    PlayerDistance(f32),
    /// `CBAVTTermCombiner`.
    Combiner {
        /// `tc_pTermA`.
        a: Option<Box<Term>>,
        /// `tc_pTermB`.
        b: Option<Box<Term>>,
        /// `vtr_tcTermCombineOperation` (`TermCombiner`: 0 and, 1 or).
        operation: u32,
    },
    /// `CBAVTCurrentArea`: `vtr_idCurrentArea`.
    CurrentArea(String),
    /// `CBAVTHasFoe`.
    HasFoe,
    /// `CBAVTHasFoeCandidate`.
    HasFoeCandidate,
    /// `CBAVTKnockOut`.
    KnockOut,
    /// `CBAVTMeleeSuccess`.
    MeleeSuccess,
    /// `CBAVTWarMeasure`.
    WarMeasure {
        /// `wm_iWarMeasure`.
        measure: i32,
        /// `wm_fPastPeriod`.
        past_period: f32,
    },
    /// A class this reader does not know.
    Unknown {
        /// The saved class name.
        class: String,
    },
}

impl TermKind {
    /// The saved class name.
    #[must_use]
    pub fn class_name(&self) -> &str {
        match self {
            Self::Health { .. } => "SBAVTHealth",
            Self::CurrentStateDuration(_) => "CBAVTCurrentStateDuration",
            Self::FoeAngle { .. } => "CBAVTFoeAngle",
            Self::FoeIsPlayer => "CBAVTFoeIsPlayer",
            Self::HasTool(_) => "CBAVTHasTool",
            Self::PlayerDistance(_) => "CBAVTPlayerDistance",
            Self::Combiner { .. } => "CBAVTTermCombiner",
            Self::CurrentArea(_) => "CBAVTCurrentArea",
            Self::HasFoe => "CBAVTHasFoe",
            Self::HasFoeCandidate => "CBAVTHasFoeCandidate",
            Self::KnockOut => "CBAVTKnockOut",
            Self::MeleeSuccess => "CBAVTMeleeSuccess",
            Self::WarMeasure { .. } => "CBAVTWarMeasure",
            Self::Unknown { class } => class,
        }
    }
}

impl Term {
    /// This term and its sub-terms, depth first.
    pub fn visit(&self, f: &mut dyn FnMut(&Term)) {
        f(self);
        if let TermKind::Combiner { a, b, .. } = &self.kind {
            for t in [a, b].into_iter().flatten() {
                t.visit(f);
            }
        }
    }
}

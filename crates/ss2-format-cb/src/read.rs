//! `ParamObject` tree to the typed model.

use ss2_core::{Error, Result};
use ss2_format_ep::{ParamObject, ParamValue};

use crate::model::{
    Action, ActionKind, ActionList, Band, CharacterBehavior, Graph, LocalMoveAction, Moment,
    MomentHandler, Mover, MoverKind, ShootAction, State, Term, TermKind, VelocityAdjuster,
};

const WHAT: &str = ".cb character behavior";

fn bad(detail: impl Into<String>) -> Error {
    Error::invalid(WHAT, detail)
}

// ---- member access -------------------------------------------------------------------------------

fn member<'a>(o: &'a ParamObject, name: &str) -> Result<&'a ParamValue> {
    o.find(name)
        .ok_or_else(|| bad(format!("`{}` has no member `{name}`", o.class)))
}

fn f32_of(o: &ParamObject, name: &str) -> Result<f32> {
    let v = member(o, name)?
        .as_f64()
        .ok_or_else(|| bad(format!("`{}.{name}` is not a number", o.class)))?;
    Ok(v as f32)
}

fn i64_of(o: &ParamObject, name: &str) -> Result<i64> {
    member(o, name)?
        .as_i64()
        .ok_or_else(|| bad(format!("`{}.{name}` is not an integer", o.class)))
}

fn u32_of(o: &ParamObject, name: &str) -> Result<u32> {
    u32::try_from(i64_of(o, name)?)
        .map_err(|_| bad(format!("`{}.{name}` is out of range", o.class)))
}

fn i32_of(o: &ParamObject, name: &str) -> Result<i32> {
    i32::try_from(i64_of(o, name)?)
        .map_err(|_| bad(format!("`{}.{name}` is out of range", o.class)))
}

fn bool_of(o: &ParamObject, name: &str) -> Result<bool> {
    Ok(i64_of(o, name)? != 0)
}

fn ident_of(o: &ParamObject, name: &str) -> Result<String> {
    match member(o, name)? {
        ParamValue::Ident(s) | ParamValue::Text(s) => Ok(s.clone()),
        _ => Err(bad(format!("`{}.{name}` is not an identifier", o.class))),
    }
}

fn text_of(o: &ParamObject, name: &str) -> Result<String> {
    ident_of(o, name)
}

fn object_of<'a>(o: &'a ParamObject, name: &str) -> Result<&'a ParamObject> {
    member(o, name)?
        .as_object()
        .ok_or_else(|| bad(format!("`{}.{name}` is not an object", o.class)))
}

fn list_of<'a>(o: &'a ParamObject, name: &str) -> Result<&'a [ParamValue]> {
    member(o, name)?
        .as_list()
        .ok_or_else(|| bad(format!("`{}.{name}` is not a list", o.class)))
}

/// An optional owned object: `None` for a null pointer, an error for anything but an object.
fn optional_object<'a>(o: &'a ParamObject, name: &str) -> Result<Option<&'a ParamObject>> {
    match member(o, name)? {
        ParamValue::Null => Ok(None),
        ParamValue::Object(x) => Ok(Some(x)),
        _ => Err(bad(format!(
            "`{}.{name}` is neither null nor an object of this file",
            o.class
        ))),
    }
}

fn objects_of<'a>(o: &'a ParamObject, name: &str) -> Result<Vec<&'a ParamObject>> {
    list_of(o, name)?
        .iter()
        .map(|v| {
            v.as_object().ok_or_else(|| {
                bad(format!(
                    "an element of `{}.{name}` is not an object",
                    o.class
                ))
            })
        })
        .collect()
}

// ---- graphs ------------------------------------------------------------------------------------

fn control_point(p: &ParamObject) -> Result<(f32, f32)> {
    let v = object_of(p, "3")?;
    Ok((f32_of(v, "1")?, f32_of(v, "2")?))
}

fn read_graph(g: &ParamObject) -> Result<Graph> {
    let y_scale = f32_of(g, "7")?;
    match g.class.as_str() {
        "CValueGraph" => {
            let point = g
                .get("CValueGraph", "1")
                .and_then(ParamValue::as_object)
                .ok_or_else(|| bad("a CValueGraph has no control point"))?;
            let (_, y) = control_point(point)?;
            Ok(Graph::Constant(y * y_scale))
        }
        "CLinearGraph" => {
            let x_scale =
                g.get("CLinearGraph", "1")
                    .and_then(ParamValue::as_f64)
                    .ok_or_else(|| bad("a CLinearGraph has no x scale"))? as f32;
            let points = g
                .get("CLinearGraph", "2")
                .and_then(ParamValue::as_list)
                .ok_or_else(|| bad("a CLinearGraph has no control points"))?
                .iter()
                .map(|v| {
                    v.as_object()
                        .ok_or_else(|| bad("a control point is not an object"))
                        .and_then(control_point)
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(Graph::Linear {
                x_scale,
                y_scale,
                points,
            })
        }
        other => {
            // The first member list of control points the subclass owns, if it has one.
            let mut points = Vec::new();
            if let Some(list) = g
                .members
                .iter()
                .find(|m| m.owner == other)
                .and_then(|m| m.value.as_list())
            {
                for v in list {
                    if let Some(Ok(p)) = v.as_object().map(control_point) {
                        points.push(p);
                    }
                }
            }
            Ok(Graph::Other {
                class: other.to_string(),
                scale: y_scale,
                points,
            })
        }
    }
}

fn graph_of(o: &ParamObject, name: &str) -> Result<Option<Graph>> {
    optional_object(o, name)?.map(read_graph).transpose()
}

// ---- movers -------------------------------------------------------------------------------------

pub(crate) fn read_mover(m: &ParamObject) -> Result<Mover> {
    let kind = match m.class.as_str() {
        "CMCTowardsFoe" => MoverKind::TowardsFoe,
        "CMCDontMove" => MoverKind::DontMove,
        "CMCAwayFromFoe" => MoverKind::AwayFromFoe,
        "CMCDummy" => MoverKind::Dummy,
        "CMCCircleAroundFoe" => MoverKind::CircleAroundFoe {
            inner_range: f32_of(m, "mc_fInnerRange")?,
            outer_range: f32_of(m, "mc_fOuterRange")?,
            change_direction_time_min: f32_of(m, "en_fChangeDirectionTimeMin")?,
            change_direction_time_max: f32_of(m, "en_fChangeDirectionTimeMax")?,
            initial_direction: u32_of(m, "en_icdInitialDirection")?,
        },
        "CMCPatternMoving" => MoverKind::PatternMoving {
            period: f32_of(m, "pm_fPatternPeriod")?,
            period_max: f32_of(m, "pm_fPatternPeriodMax")?,
            h_angle_min: graph_of(m, "pm_pgrHAngleMin")?,
            h_angle_max: graph_of(m, "pm_pgrHAngleMax")?,
            multiplier: graph_of(m, "pm_pgrPatternMultiplier")?,
        },
        "CMCStayInArea" => MoverKind::StayInArea {
            inner_range: f32_of(m, "mc_fInnerRange")?,
            outer_range: f32_of(m, "mc_fOuterRange")?,
        },
        "CMCAirAttack" => MoverKind::AirAttack {
            altitude: graph_of(m, "mc_pgrAltitude")?,
            max_altitude: graph_of(m, "mc_pgrMaxAltitude")?,
            altitude_factor: f32_of(m, "mc_fAltitudeCorrectingFactor")?,
            freeze_distance: f32_of(m, "mc_fFreezeDirectionDistance")?,
            max_fly_away: f32_of(m, "mc_fMaxFlyAwayDistanceDistance")?,
        },
        _ => MoverKind::Other,
    };
    Ok(Mover {
        class: m.class.clone(),
        kind,
        speed_multiplier: f32_of(m, "mc_fSpeedMultiplier")?,
        look_at_foe: bool_of(m, "mc_bLookAtFoe")?,
        moving_period_override: graph_of(m, "mc_pgrMovingPeriodOverride")?,
        auto_off_time: f32_of(m, "mc_fAutoOffTime")?,
        auto_off_distance: f32_of(m, "mc_fAutoOffDistance")?,
    })
}

// ---- terms ----------------------------------------------------------------------------------------

/// The class name without the `C`/`S` prefix of the data's two spellings (`SBAVTHealth` is the
/// `S` twin of `CBAVTHealth`).
fn stem(class: &str) -> &str {
    class
        .strip_prefix("SBA")
        .or_else(|| class.strip_prefix("CBA"))
        .unwrap_or(class)
}

fn read_term(t: &ParamObject) -> Result<Term> {
    let kind = match stem(&t.class) {
        "VTHealth" => TermKind::Health {
            observation: u32_of(t, "vth_hoObservation")?,
            value: i32_of(t, "vth_slValue")?,
            accumulative: bool_of(t, "vth_bAccumulative")?,
        },
        "VTCurrentStateDuration" => {
            TermKind::CurrentStateDuration(f32_of(t, "csd_fCurrentStateDuration")?)
        }
        "VTFoeAngle" => TermKind::FoeAngle {
            heading_min: f32_of(t, "fa_fHeadingMin")?,
            heading_max: f32_of(t, "fa_fHeadingMax")?,
            pitch_min: f32_of(t, "fa_fPitchMin")?,
            pitch_max: f32_of(t, "fa_fPitchMax")?,
        },
        "VTFoeIsPlayer" => TermKind::FoeIsPlayer,
        "VTHasTool" => TermKind::HasTool(ident_of(t, "csd_idTool")?),
        "VTPlayerDistance" => TermKind::PlayerDistance(f32_of(t, "pd_fPlayerDistance")?),
        "VTTermCombiner" => TermKind::Combiner {
            a: optional_object(t, "tc_pTermA")?
                .map(read_term)
                .transpose()?
                .map(Box::new),
            b: optional_object(t, "tc_pTermB")?
                .map(read_term)
                .transpose()?
                .map(Box::new),
            operation: u32_of(t, "vtr_tcTermCombineOperation")?,
        },
        "VTCurrentArea" => TermKind::CurrentArea(ident_of(t, "vtr_idCurrentArea")?),
        "VTHasFoe" => TermKind::HasFoe,
        "VTHasFoeCandidate" => TermKind::HasFoeCandidate,
        "VTKnockOut" => TermKind::KnockOut,
        "VTMeleeSuccess" => TermKind::MeleeSuccess,
        "VTWarMeasure" => TermKind::WarMeasure {
            measure: i32_of(t, "wm_iWarMeasure")?,
            past_period: f32_of(t, "wm_fPastPeriod")?,
        },
        _ => TermKind::Unknown {
            class: t.class.clone(),
        },
    };
    Ok(Term {
        not_true: bool_of(t, "vt_bNotTrue")?,
        kind,
    })
}

// ---- actions --------------------------------------------------------------------------------------

fn read_action_kind(a: &ParamObject) -> Result<ActionKind> {
    Ok(match stem(&a.class) {
        "NoAction" => ActionKind::NoAction,
        "DefaultAction" => ActionKind::PassOn,
        "Shoot" => ActionKind::Shoot(Box::new(ShootAction {
            id: ident_of(a, "as_idShoot")?,
            min_shoots: i32_of(a, "sp_ctMinShoots")?,
            max_shoots: i32_of(a, "sp_ctMaxShoots")?,
            while_moving_over_distance: graph_of(a, "sp_pgrShootWhileMovingOverDistanceRatio")?,
            while_moving_over_area: graph_of(a, "sp_pgrShootWhileMovingOverAreaRatio")?,
            count_over_distance: graph_of(a, "sp_pgrShootCountMultiplierOverDistanceRatio")?,
            count_over_area: graph_of(a, "sp_pgrShootCountMultiplierOverAreaRatio")?,
        })),
        "Melee" => ActionKind::Melee {
            id: ident_of(a, "mel_idMeleeAttack")?,
        },
        "Animation" => ActionKind::Animation {
            id: ident_of(a, "baa_idAnimation")?,
            move_during: bool_of(a, "baa_bMoveDuringAnimation")?,
        },
        "PlaySound" => ActionKind::PlaySound {
            id: ident_of(a, "bacs_idSoundInScheme")?,
            volume: f32_of(a, "bacs_fVolume")?,
            pitch: f32_of(a, "bacs_fPitch")?,
            pitch_random: f32_of(a, "bacs_fPitchRnd")?,
        },
        "List" => ActionKind::List {
            name: text_of(a, "bal_strName")?,
            actions: objects_of(a, "bal_abaActions")?
                .into_iter()
                .map(read_action)
                .collect::<Result<_>>()?,
        },
        "ChangeState" => ActionKind::ChangeState {
            state: ident_of(a, "bacs_idNewState")?,
        },
        "RunOverFoe" => ActionKind::RunOverFoe {
            id: ident_of(a, "rof_idRunOverFoe")?,
            time_min: f32_of(a, "rof_fRunOverFoeTimeMin")?,
            time_max: f32_of(a, "rof_fRunOverFoeTimeMax")?,
            run_through_distance: f32_of(a, "rof_fRunTroughDistance")?,
        },
        "LeapOntoFoe" => ActionKind::LeapOntoFoe {
            id: ident_of(a, "lof_idLeapAttack")?,
        },
        "LocalMove" => ActionKind::LocalMove(Box::new(LocalMoveAction {
            heading: f32_of(a, "balm_fHeading")?,
            forward_velocity_ratio: f32_of(a, "balm_fFwdVelocityRatio")?,
            up_velocity_ratio: f32_of(a, "balm_fUpVelocityRatio")?,
            velocity_ratio_clamp: f32_of(a, "balm_fVelocityRatioClamp")?,
            force_pose: bool_of(a, "balm_bForcePose")?,
            pose: u32_of(a, "balm_mapPose")?,
            disable_strafing: bool_of(a, "balm_bDisableStrafing")?,
            look_ahead: bool_of(a, "balm_bLookAhead")?,
            wait_before_move: f32_of(a, "balm_fWaitBeforeMove")?,
            auto_off_time: f32_of(a, "balm_fAutoOffTime")?,
            wait_after_move: f32_of(a, "balm_fWaitAfterMove")?,
        })),
        "ForcePlayerFoe" => ActionKind::ForcePlayerFoe {
            hostility: u32_of(a, "bafpf_fhFoeHostility")?,
            auto_off_time: f32_of(a, "bafpf_fAutoOffTime")?,
        },
        "Die" => ActionKind::Die,
        "Crouch" => ActionKind::Crouch,
        "Wait" => ActionKind::Wait {
            move_during: bool_of(a, "baw_bMoveDuringWait")?,
            min_period: f32_of(a, "baw_fMinPeriod")?,
            max_period: f32_of(a, "baw_fMaxPeriod")?,
        },
        "ChangeMovingAbilities" => ActionKind::ChangeMovingAbilities {
            to_add: u32_of(a, "bacma_maToAdd")?,
            to_remove: u32_of(a, "bacma_maToRemove")?,
        },
        "Emotion" => ActionKind::Emotion {
            emotion: u32_of(a, "bae_ceEmotion")?,
            auto_off_time: f32_of(a, "bae_fAutoOffTime")?,
        },
        "ShieldStatus" => ActionKind::ShieldStatus {
            status: u32_of(a, "bass_cssChieldStatus")?,
            auto_off_time: f32_of(a, "bass_fAutoOffTime")?,
        },
        "ThrowMacroEvent" => ActionKind::ThrowMacroEvent {
            event: ident_of(a, "tme_idMAcroEvent")?,
        },
        "ThrowPickedTool" => ActionKind::ThrowPickedTool {
            id: ident_of(a, "batt_idThrowDescription")?,
        },
        "PlayerAssigning" => ActionKind::PlayerAssigning {
            allow_player: bool_of(a, "pa_bAllowPlayerToBeFoe")?,
            allow_non_player: bool_of(a, "pa_bAllowNonPlayerToBeFoe")?,
        },
        "LoseFoe" => ActionKind::LoseFoe,
        "StopMoving" => ActionKind::StopMoving,
        "StopUsingTactic" => ActionKind::StopUsingTactic,
        "ReuseTactic" => ActionKind::ReuseTactic,
        _ => ActionKind::Unknown {
            class: a.class.clone(),
        },
    })
}

fn read_action(a: &ParamObject) -> Result<Action> {
    Ok(Action {
        weight: f32_of(a, "ba_fWeight")?,
        term: optional_object(a, "ba_pcValidityTerm")?
            .map(read_term)
            .transpose()?,
        weight_over_health: graph_of(a, "ba_pgrWeightOverHealthMultiplier")?,
        weight_over_distance: graph_of(a, "ba_pgrWeightOverDistanceMultiplier")?,
        weight_over_area: graph_of(a, "ba_pgrWeightOverAreaRatioMultiplier")?,
        kind: read_action_kind(a)?,
    })
}

// ---- handlers, bands, states, the file ----------------------------------------------------------

fn read_handler(o: &ParamObject, name: &str) -> Result<MomentHandler> {
    handler_object(object_of(o, name)?)
}

/// The lists of a `CAIMomentHandler` object.
pub(crate) fn handler_object(handler: &ParamObject) -> Result<MomentHandler> {
    let mut lists = Vec::new();
    for list in objects_of(handler, "caimh_amhMomentHandlers")? {
        lists.push(ActionList {
            moment: Moment::from_name(&ident_of(list, "bal_idMoment")?),
            actions: objects_of(list, "bal_abaActions")?
                .into_iter()
                .map(read_action)
                .collect::<Result<_>>()?,
        });
    }
    Ok(MomentHandler { lists })
}

fn read_velocity(o: &ParamObject) -> Result<VelocityAdjuster> {
    let v = object_of(o, "cba_avaVelocityAdjuster")?;
    Ok(VelocityAdjuster {
        acceleration: f32_of(v, "ava_fAccelerationMultiplier")?,
        deceleration: f32_of(v, "ava_fDeccelerationMultiplier")?,
        speed: f32_of(v, "ava_fSpeedMultiplier")?,
        moving_rotation: f32_of(v, "ava_fMovingRotationMultiplier")?,
        standing_rotation: f32_of(v, "ava_fStandingRotationMultiplier")?,
    })
}

fn read_band(b: &ParamObject) -> Result<Band> {
    Ok(Band {
        name: ident_of(b, "cba_idArea")?,
        distance: f32_of(b, "cba_fDistance")?,
        mover: optional_object(b, "cba_pmcMoveCharacter")?
            .map(read_mover)
            .transpose()?,
        period: graph_of(b, "cba_pgrActionFrequencyOverAreaRatio")?,
        period_randomize: f32_of(b, "cba_fActionPeriodRandomizeMultiplier")?,
        handler: read_handler(b, "cba_mhAIMomentHandler")?,
        velocity: read_velocity(b)?,
    })
}

fn read_bands(state: &ParamObject, name: &str) -> Result<Vec<Band>> {
    let areas = object_of(state, name)?;
    objects_of(areas, "dca_ccbaCustomBehaviorAreas")?
        .into_iter()
        .map(read_band)
        .collect()
}

fn read_state(s: &ParamObject) -> Result<State> {
    Ok(State {
        name: ident_of(s, "cs_idState")?,
        land: read_bands(s, "cs_dcLand")?,
        air: read_bands(s, "cs_dcAir")?,
        water: read_bands(s, "cs_dcWater")?,
        handler: read_handler(s, "cs_mhAIMomentHandler")?,
    })
}

/// Build the typed model from the root object of a `.cb` file.
pub(crate) fn read_behavior(root: &ParamObject) -> Result<CharacterBehavior> {
    if root.class != "CCharacterBehavior" {
        return Err(bad(format!(
            "the root class is `{}`, not CCharacterBehavior",
            root.class
        )));
    }
    // `cb_pcbBasedOnCharacter` is null in all 82 shipped files; inheritance is not specified.
    if !matches!(member(root, "cb_pcbBasedOnCharacter")?, ParamValue::Null) {
        return Err(bad(
            "behaviour inheritance (cb_pcbBasedOnCharacter) is not supported",
        ));
    }
    Ok(CharacterBehavior {
        name: ident_of(root, "cb_idName")?,
        alignment: u32_of(root, "cb_baAligment")?,
        active_range: f32_of(root, "cb_fActiveRange")?,
        sense_range: f32_of(root, "cb_fSenseRange")?,
        threat_range: f32_of(root, "cb_fThreatRange")?,
        initial_reaction_period: f32_of(root, "cb_fInitialReactionPeriod")?,
        auto_change_foe_chance: f32_of(
            object_of(root, "cb_fadFoeAsigningDescriptor")?,
            "fad_fAutoChangeFoeChance",
        )?,
        think_period_override: graph_of(root, "cb_pgrThinkPeriodOveride")?,
        altitude_min: graph_of(root, "cb_pgrAltitudeMin")?,
        altitude_max: graph_of(root, "cb_pgrAltitudeMax")?,
        handler: read_handler(root, "gdc_ahActionHandler")?,
        states: objects_of(root, "cb_acsCharacterStates")?
            .into_iter()
            .map(read_state)
            .collect::<Result<_>>()?,
    })
}

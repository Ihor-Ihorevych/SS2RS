//! A synthetic `.cb` file built with the testkit's `MetaBuilder` from the class tables of
//! `docs/re/misc-schema.md` (no game data): one state `Default` with one land band `Slash`
//! (distance 3, mover `CMCTowardsFoe`, constant period graph 3.0) whose `Action` list holds a
//! melee action with a negated health term and a "do nothing"; the behaviour-wide handler has one
//! "do nothing". Also copied to `ss2-fuzzkit`'s builders, where it seeds the `format_cb` target.

use ss2_testkit::fixtures::ctsemeta::{MetaBuilder, ObjectBytes, TypeBlock};

/// The bytes of the synthetic behaviour.
pub fn behavior_file() -> Vec<u8> {
    let mut b = MetaBuilder::new();
    let name = b.identifier("Synthetic");
    let action = b.identifier("Action");
    let default = b.identifier("Default");
    let slash = b.identifier("Slash");
    let empty = b.identifier("");
    b.type_block(TypeBlock::primitive(0, "SLONG", 4, 4));
    b.type_block(TypeBlock::primitive(1, "FLOAT", 4, 4));
    b.type_block(TypeBlock::primitive(2, "IDENT", 4, 4));
    b.type_block(TypeBlock::primitive(3, "BOOL", 4, 4));
    b.type_block(TypeBlock::class(4, "CResource", 4, 5, None, &[("1", 0)]));
    b.type_block(TypeBlock::short(5, "CDynamicContainer<CResource>", 0, 8, 4));
    b.type_block(TypeBlock::class(
        6,
        "CResourceFile",
        3,
        5,
        None,
        &[("rf_crsShared", 5)],
    ));
    b.type_block(TypeBlock::enumeration(7, "EBrainAligment", 4));
    b.type_block(TypeBlock::enumeration(8, "HealthObservation", 4));
    b.type_block(TypeBlock::class(
        9,
        "CFoeAsigingDescriptor",
        1,
        5,
        None,
        &[("fad_fAutoChangeFoeChance", 1)],
    ));
    b.type_block(TypeBlock::class(
        10,
        "CGraph",
        3,
        5,
        None,
        &[
            ("7", 1),
            ("8", 1),
            ("9", 0),
            ("10", 0),
            ("11", 0),
            ("12", 1),
        ],
    ));
    b.type_block(TypeBlock::pointer(11, "CGraph*", 10));
    b.type_block(TypeBlock::class(
        12,
        "Vector2f",
        1,
        5,
        None,
        &[("1", 1), ("2", 1)],
    ));
    b.type_block(TypeBlock::class(
        13,
        "CControlPoint",
        1,
        5,
        None,
        &[("3", 12), ("4", 0)],
    ));
    b.type_block(TypeBlock::class(
        14,
        "CValueGraph",
        3,
        5,
        Some(10),
        &[("1", 13)],
    ));
    b.type_block(TypeBlock::class(
        15,
        "CBAValidityTerm",
        3,
        5,
        None,
        &[("vt_bNotTrue", 3)],
    ));
    b.type_block(TypeBlock::pointer(16, "CBAValidityTerm*", 15));
    b.type_block(TypeBlock::class(
        17,
        "SBAVTHealth",
        3,
        5,
        Some(15),
        &[
            ("vth_hoObservation", 8),
            ("vth_slValue", 0),
            ("vth_bAccumulative", 3),
        ],
    ));
    b.type_block(TypeBlock::class(
        18,
        "CBehaviorAction",
        4,
        5,
        None,
        &[
            ("ba_pcValidityTerm", 16),
            ("ba_fWeight", 1),
            ("ba_pgrWeightOverHealthMultiplier", 11),
            ("ba_pgrWeightOverDistanceMultiplier", 11),
            ("ba_pgrWeightOverAreaRatioMultiplier", 11),
        ],
    ));
    b.type_block(TypeBlock::short(
        19,
        "CDynamicContainer<CBehaviorAction>",
        0,
        8,
        18,
    ));
    b.type_block(TypeBlock::class(
        20,
        "SBAMelee",
        4,
        5,
        Some(18),
        &[("mel_idMeleeAttack", 2)],
    ));
    b.type_block(TypeBlock::class(21, "CBANoAction", 4, 5, Some(18), &[]));
    b.type_block(TypeBlock::class(
        22,
        "CBehaviorActionList",
        1,
        5,
        None,
        &[("bal_idMoment", 2), ("bal_abaActions", 19)],
    ));
    b.type_block(TypeBlock::short(
        23,
        "CStaticStackArray<CBehaviorActionList>",
        0,
        7,
        22,
    ));
    b.type_block(TypeBlock::class(
        24,
        "CAIMomentHandler",
        3,
        5,
        None,
        &[("caimh_amhMomentHandlers", 23)],
    ));
    b.type_block(TypeBlock::class(
        25,
        "SMoveCharacter",
        3,
        5,
        None,
        &[
            ("mc_fSpeedMultiplier", 1),
            ("mc_bLookAtFoe", 3),
            ("mc_pgrMovingPeriodOverride", 11),
            ("mc_fAutoOffTime", 1),
            ("mc_fAutoOffDistance", 1),
        ],
    ));
    b.type_block(TypeBlock::pointer(26, "CMoveCharacter*", 25));
    b.type_block(TypeBlock::class(27, "CMCTowardsFoe", 3, 5, Some(25), &[]));
    b.type_block(TypeBlock::class(
        28,
        "SAreaVelocityAdjuster",
        1,
        5,
        None,
        &[
            ("ava_fAccelerationMultiplier", 1),
            ("ava_fDeccelerationMultiplier", 1),
            ("ava_fSpeedMultiplier", 1),
            ("ava_fMovingRotationMultiplier", 1),
            ("ava_fStandingRotationMultiplier", 1),
        ],
    ));
    b.type_block(TypeBlock::class(
        29,
        "CCustomBehaviorArea",
        2,
        5,
        None,
        &[
            ("cba_idArea", 2),
            ("cba_fDistance", 1),
            ("cba_pmcMoveCharacter", 26),
            ("cba_pgrActionFrequencyOverAreaRatio", 11),
            ("cba_fActionPeriodRandomizeMultiplier", 1),
            ("cba_mhAIMomentHandler", 24),
            ("cba_avaVelocityAdjuster", 28),
        ],
    ));
    b.type_block(TypeBlock::short(
        30,
        "CDynamicContainer<CCustomBehaviorArea>",
        0,
        8,
        29,
    ));
    b.type_block(TypeBlock::class(
        31,
        "CDipContentAreas",
        1,
        5,
        None,
        &[("dca_ccbaCustomBehaviorAreas", 30)],
    ));
    b.type_block(TypeBlock::class(
        32,
        "CCharacterState",
        2,
        5,
        None,
        &[
            ("cs_idState", 2),
            ("cs_dcLand", 31),
            ("cs_dcAir", 31),
            ("cs_dcWater", 31),
            ("cs_mhAIMomentHandler", 24),
        ],
    ));
    b.type_block(TypeBlock::short(
        33,
        "CDynamicContainer<CCharacterState>",
        0,
        8,
        32,
    ));
    b.type_block(TypeBlock::class(
        34,
        "CCharacterBehavior",
        16,
        5,
        Some(4),
        &[
            ("cb_idName", 2),
            ("cb_idBasedOnCharacter", 2),
            ("cb_pcbBasedOnCharacter", 35),
            ("cb_fadFoeAsigningDescriptor", 9),
            ("cb_baAligment", 7),
            ("cb_fActiveRange", 1),
            ("cb_fSenseRange", 1),
            ("cb_fThreatRange", 1),
            ("cb_acsCharacterStates", 33),
            ("cb_fInitialReactionPeriod", 1),
            ("cb_pgrThinkPeriodOveride", 11),
            ("cb_pgrAltitudeMin", 11),
            ("cb_pgrAltitudeMax", 11),
            ("gdc_ahActionHandler", 24),
        ],
    ));
    b.type_block(TypeBlock::pointer(35, "Ptr<CCharacterBehavior>", 34));

    // A handler with one `Action` list over the given action objects.
    let handler = |actions: &[u32]| {
        ObjectBytes::new()
            .array_header(b"SSAR", 1)
            .u32(action)
            .dynamic_container(actions)
    };
    let no_handler = || ObjectBytes::new().array_header(b"SSAR", 0);
    // The members every action starts with: a term, a weight, no graphs.
    let base = |term: Option<u32>, weight: f32| {
        ObjectBytes::new()
            .object_ref(term)
            .f32(weight)
            .object_ref(None)
            .object_ref(None)
            .object_ref(None)
    };

    b.object(0, 6, ObjectBytes::new().dynamic_container(&[1]).finish());
    b.object(
        1,
        34,
        ObjectBytes::new()
            .i32(1)
            .u32(name)
            .u32(empty)
            .object_ref(None)
            .f32(2.0)
            .u32(1)
            .f32(250.0)
            .f32(10.0)
            .f32(10.0)
            .dynamic_container(&[2])
            .f32(-1.0)
            .object_ref(None)
            .object_ref(None)
            .object_ref(None)
            .raw(&handler(&[3]).finish())
            .finish(),
    );
    b.object(
        2,
        32,
        ObjectBytes::new()
            .u32(default)
            .dynamic_container(&[4])
            .dynamic_container(&[])
            .dynamic_container(&[])
            .raw(&no_handler().finish())
            .finish(),
    );
    b.object(3, 21, base(None, 1.0).finish());
    b.object(
        4,
        29,
        ObjectBytes::new()
            .u32(slash)
            .f32(3.0)
            .object_ref(Some(5))
            .object_ref(Some(6))
            .f32(0.25)
            .raw(&handler(&[7, 8]).finish())
            .f32(1.0)
            .f32(1.0)
            .f32(1.5)
            .f32(1.0)
            .f32(1.0)
            .finish(),
    );
    b.object(
        5,
        27,
        ObjectBytes::new()
            .f32(1.0)
            .u32(1)
            .object_ref(None)
            .f32(-1.0)
            .f32(-1.0)
            .finish(),
    );
    b.object(
        6,
        14,
        ObjectBytes::new()
            .f32(1.0)
            .f32(1.0)
            .i32(0)
            .i32(0)
            .i32(0)
            .f32(0.0)
            .f32(0.0)
            .f32(3.0)
            .i32(0)
            .finish(),
    );
    b.object(
        7,
        20,
        ObjectBytes::new()
            .raw(&base(Some(9), 1.0).finish())
            .u32(slash)
            .finish(),
    );
    b.object(8, 21, base(None, 2.0).finish());
    b.object(
        9,
        17,
        ObjectBytes::new().u32(1).u32(4).i32(20).u32(0).finish(),
    );
    b.build().unwrap()
}

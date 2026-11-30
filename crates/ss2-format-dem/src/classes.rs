//! Entity class codes: the numbers a create message names its class with.
//!
//! They are the same codes the world files use for their entity classes (`docs/re/ctsemeta-entity-codes.md`,
//! read from the data, high confidence); the demos also use a few codes no world file contains, listed
//! in [`RUNTIME_CODES`] with the class each one is inferred to be (spec section 4, medium confidence).

/// Codes found in the world files and the entity class each names (data, high confidence).
pub const WORLD_CODES: &[(u32, &str)] = &[
    (2, "CWorldInfoEntity"),
    (10, "CStaticModelEntity"),
    (12, "CTestJointEntity"),
    (14, "CCubeBackgroundEntity"),
    (17, "CDirectionalLightEntity"),
    (18, "CPointLightEntity"),
    (19, "CHazeEntity"),
    (20, "CDetectorAreaEntity"),
    (21, "CBloomEntity"),
    (23, "SMissionObjectiveEntity"),
    (24, "SNavigationalBeaconEntity"),
    (25, "CChapterInfoEntity"),
    (26, "CSecretEntity"),
    (27, "CGenericItemEntity"),
    (30, "CEffectEntity"),
    (31, "CTextEffectEntity"),
    (32, "CSeriousJumpItemEntity"),
    (33, "CSeriousDamageItemEntity"),
    (34, "CSeriousScoreItemEntity"),
    (35, "CSpeedPowerUpItemEntity"),
    (36, "CInvulnerabilityPowerUpItemEntity"),
    (37, "CInvisibilityPowerUpItemEntity"),
    (40, "CMacroEntity"),
    (50, "CFluidEntity"),
    (70, "CForceFieldEntity"),
    (80, "CFormationMarkerEntity"),
    (77826, "SFlareEntity"),
    (77827, "SCrumbsEntity"),
    (77829, "SShakerEffectEntity"),
    (81924, "SAnimatedMoverEntity"),
    (86019, "SBulletsItemEntity"),
    (86020, "SCannonBallsItemEntity"),
    (86021, "SGrenadesItemEntity"),
    (86022, "SHandGrenadesItemEntity"),
    (86023, "SKlodovikItemEntity"),
    (86024, "SPlasmaItemEntity"),
    (86025, "SRocketsItemEntity"),
    (86033, "SShellsItemEntity"),
    (86035, "SSniperBulletsItemEntity"),
    (86036, "SAmmoPackItemEntity"),
    (86273, "SHealthItemXSEntity"),
    (86274, "SHealthItemMEntity"),
    (86275, "SHealthItemLEntity"),
    (86276, "SHealthItemXLEntity"),
    (86277, "SHealthItemSEntity"),
    (86278, "SLifeItemEntity"),
    (86528, "CRepairItemEntity"),
    (94213, "SRocketLauncherItemEntity"),
    (94215, "SMiniGunItemEntity"),
    (94217, "SUziItemEntity"),
    (94225, "SGrenadeLauncherItemEntity"),
    (94227, "SAutoShotgunItemEntity"),
    (94229, "SDoubleShotgunItemEntity"),
    (94233, "SCannonItemEntity"),
    (94241, "SBeamGunItemEntity"),
    (94245, "SPlasmaRifleItemEntity"),
    (94249, "SKlodovikGunItemEntity"),
    (94257, "SSeriousBombItemEntity"),
    (94261, "SSniperItemEntity"),
    (94720, "SBulletShooterEntity"),
    (98304, "SSpawnerEntity"),
    (98305, "SCameraEntity"),
    (98306, "SPathMarkerEntity"),
    (98307, "SMultiSpawnerEntity"),
    (98313, "SVisBoxEntity"),
    (98322, "SKillerEntity"),
    (98324, "SBarrierFieldEntity"),
    (98325, "STacticEntity"),
    (98327, "CBouncerEntity"),
    (98328, "CNavMeshMarkerEntity"),
    (98329, "CEnvironmentDamagerEntity"),
    (98330, "SLocatorEntity"),
    (98331, "CSpawnMarkerEntity"),
    (102400, "SDoorEntity"),
    (102401, "SPropEntity"),
    (102402, "SStaticSoundEntity"),
    (102404, "CGenericMotorEntity"),
    (102405, "CPortalEntity"),
    (102406, "CEnvSFXEntity"),
    (114691, "SLeggedCharacterEntity"),
    (114692, "SAircraftCharacterEntity"),
    (114694, "SHovercraftCharacterEntity"),
    (114695, "STurretCharacterEntity"),
    (114696, "SRollingBallCharacterEntity"),
    (118785, "CDiamondHandEntity"),
    (135170, "STreasureItemSEntity"),
    (135171, "STreasureItemMEntity"),
    (135172, "STreasureItemLEntity"),
    (139521, "SArmorItemXSEntity"),
    (139522, "SArmorItemMEntity"),
    (139523, "SArmorItemLEntity"),
    (139524, "SArmorItemXLEntity"),
    (139525, "SArmorItemSEntity"),
    (139526, "CArmorItemXXLEntity"),
];

/// Codes seen in the demos but in no world file, with the class each one is inferred to be from
/// what the stream says about it (the resources its creates load, its lifetime, its members;
/// spec section 4, medium confidence).
pub const RUNTIME_CODES: &[(u32, &str)] = &[
    (
        0x16,
        "game info entity (one per session, made at the snapshot)",
    ),
    (
        0x11000,
        "player brain (carries the player's name and input)",
    ),
    (
        0x11001,
        "player puppet (the player's body, its name string and weapon tools)",
    ),
    (0x13001, "simple effect (spawn effects and sounds)"),
    (
        0x16013,
        "debris (gibs and destruction pieces, deleted after about 0.6 s)",
    ),
    (0x16017, "generic projectile (rockets, plasma, grenades)"),
    (0x17006, "player weapon: rocket launcher"),
    (0x17008, "player weapon: minigun"),
    (0x17012, "player weapon: grenade launcher"),
    (0x17014, "player weapon: auto shotgun"),
    (0x17016, "player weapon: double shotgun"),
];

/// The class a code names: the world-file class name, or a description for a run-time code.
pub fn class_name(code: u32) -> Option<&'static str> {
    WORLD_CODES
        .iter()
        .chain(RUNTIME_CODES)
        .find(|(c, _)| *c == code)
        .map(|(_, n)| *n)
}

/// The player puppet's class code (inferred, see [`RUNTIME_CODES`]).
pub const PLAYER_PUPPET: u32 = 0x11001;

/// True for the character classes (legged, aircraft, hovercraft, turret, rolling ball) and the
/// player puppet: everything whose members start with the puppet prefix of [`crate::puppet`].
pub fn is_puppet(code: u32) -> bool {
    matches!(
        code,
        0x1c003 | 0x1c004 | 0x1c006 | 0x1c007 | 0x1c008 | PLAYER_PUPPET
    )
}

//! The remote calls of a demo, by name (spec section 8).
//!
//! A call message names its function by a number that only means something together with the class
//! of its target: the functions of the root class come first, then its child's, down to the target's own
//! class, each class's in the order of its own function list. The names and numbers below are the
//! installed build's (read from the classes' static tables; names and numbers only). The demos that ship
//! with the game were recorded by an older build that numbers some puppet calls differently; those
//! numbers are inferred from what the calls carry, and only for the calls seen there.

use crate::classes;

/// Every network function of the installed build: the declaring class (its name without the leading
/// `C` and the trailing `Entity`), the number on the wire, the function.
const INSTALLED: &[(&str, u32, &str)] = &[
    ("BaseItem", 93, "OnItemPicked"),
    ("Camera", 103, "UserBreak1"),
    ("Camera", 104, "UserBreak2"),
    ("Camera", 113, "PlayAnimWait_net"),
    ("Camera", 115, "SetCurrent_net"),
    ("Camera", 117, "Stop_net"),
    ("Camera", 119, "StartWait_net"),
    ("Camera", 121, "EnableUserBreak_net"),
    ("Camera", 123, "DisableUserBreak_net"),
    ("Camera", 124, "SetText_net"),
    ("Camera", 126, "SetTextFade_net"),
    ("Camera", 128, "ClearAllTexts"),
    ("Camera", 130, "ClearAllTextsFade_net"),
    ("Camera", 132, "ClearText_net"),
    ("Camera", 134, "ClearTextFade_net"),
    ("GameInfo", 92, "CreatePlayer"),
    ("GameInfo", 93, "AttachPlayer"),
    ("GameInfo", 94, "PlayerRemove"),
    ("GameInfo", 96, "SpreadPlayerDeathInfo"),
    ("GameInfo", 97, "SpreadCountOfLeftFragsChanged"),
    ("GameInfo", 98, "SpreadChapterFinishedEvent"),
    ("GameInfo", 99, "SpreadLevelFinishedEvent"),
    ("GameInfo", 101, "OnSpawnEntityCheat"),
    ("GameInfo", 102, "OnKillAllCheat"),
    ("GameInfo", 103, "DeclareWinner"),
    ("GenericProjectile", 97, "OnProjectileKilled"),
    ("LeggedPuppet", 245, "PlayEnteringIntoRideSequence"),
    ("LeggedPuppet", 246, "PlayExitingFromRideSequence"),
    ("LeggedPuppet", 248, "DoGenericLeapOntoFoe"),
    ("LeggedPuppet", 261, "DoKnockOut"),
    ("PlayerBrain", 102, "ForceReload"),
    ("PlayerBrain", 103, "OnPrevWeapon"),
    ("PlayerBrain", 104, "OnNextWeapon"),
    ("PlayerBrain", 105, "OnUse"),
    ("PlayerBrain", 106, "OnGiveAllCheat"),
    ("PlayerBrain", 107, "OnGodCheat"),
    ("PlayerBrain", 108, "OnInvisibleCheat"),
    ("PlayerBrain", 109, "OnGhostCheat"),
    ("PlayerBrain", 110, "OnAddLifeCheat"),
    ("PlayerBrain", 111, "OnAddLivesCheat"),
    ("PlayerBrain", 112, "OnSetLivesCheat"),
    ("PlayerBrain", 113, "OnFlyCheat"),
    ("PlayerBrain", 114, "OnAutoAimingCheat"),
    ("PlayerBrain", 115, "OnHealthCheat"),
    ("PlayerBrain", 116, "OnArmorCheat"),
    ("PlayerBrain", 117, "OnTurboCheat"),
    ("PlayerBrain", 118, "OnToggle3rdPersonViewCheat"),
    ("PlayerBrain", 120, "DoRespawn"),
    ("PlayerBrain", 121, "ExecuteRespawn"),
    ("PlayerBrain", 123, "ClientAction"),
    ("PlayerBrain", 124, "ProcessChatMessage"),
    ("PlayerBrain", 125, "DisplayChatMessage"),
    ("PlayerPuppet", 269, "SetProfileData"),
    ("PlayerPuppet", 272, "ReceivePowerUp"),
    ("PlayerPuppet", 273, "ResetPowerUps"),
    ("PlayerPuppet", 274, "ToggleLeftWeaponChoosing"),
    ("PlayerPuppet", 275, "ToggleDualWielding_WeaponsList"),
    ("PlayerPuppet", 276, "ToggleDualWielding_NoWeaponsList"),
    ("PlayerPuppet", 278, "ToggleToWeapon"),
    ("PlayerPuppet", 279, "OnGiveAll"),
    ("PlayerPuppet", 280, "OnGod"),
    ("PlayerPuppet", 281, "OnHealth"),
    ("PlayerPuppet", 282, "OnArmor"),
    ("PlayerPuppet", 283, "OnInvisible"),
    ("PlayerPuppet", 284, "OnFly"),
    ("PlayerPuppet", 285, "OnAutoAiming"),
    ("PlayerPuppet", 286, "OnGhost"),
    ("PlayerPuppet", 287, "OnAddLife"),
    ("PlayerPuppet", 288, "OnAddLives"),
    ("PlayerPuppet", 289, "OnSetLives"),
    ("PlayerPuppet", 290, "OnHudCommand"),
    ("PlayerPuppet", 291, "SayNetricsaNet"),
    ("PlayerPuppet", 292, "SayPlayerNet"),
    ("PlayerPuppet", 293, "SayPuppetNet"),
    ("PlayerPuppet", 294, "ClearConversationNet"),
    ("PlayerPuppet", 295, "ShowNetricsaIconNet"),
    ("PlayerPuppet", 296, "HideNetricsaIconNet"),
    ("PlayerPuppet", 297, "ToggleSprint"),
    ("Prop", 93, "Destroy"),
    ("Puppet", 93, "PlayEnteringIntoRideSequence"),
    ("Puppet", 94, "PlayExitingFromRideSequence"),
    ("Puppet", 97, "StoreTool"),
    ("Puppet", 98, "ThrowTool"),
    ("Puppet", 99, "DoGenericAnimation"),
    ("Puppet", 112, "DoGenericShooting"),
    ("Puppet", 127, "DoGenericLeapOntoFoe"),
    ("Puppet", 129, "DoGenericMeleeAttack"),
    ("Puppet", 137, "DoExplode"),
    ("Puppet", 148, "DoStartPatroling"),
    ("Puppet", 149, "DoStopPatroling"),
    ("Puppet", 150, "SetPlacementEntityRemote"),
    ("Puppet", 151, "OnToggle3rdPersonView"),
    ("Puppet", 152, "SetDriveSteerRatioAndLookDir"),
    ("Puppet", 158, "PlayAnimNetRemote"),
    ("Puppet", 163, "StopAnimNetRemote"),
    ("StaticModel", 94, "Destroy"),
    ("VotingInfo", 92, "StartVote"),
    ("VotingInfo", 93, "VoteYes"),
    ("VotingInfo", 94, "VoteNo"),
    ("VotingInfo", 95, "VotePass"),
    ("VotingInfo", 96, "VoteFail"),
    ("WorldInfo", 94, "ResetWorldToChapter"),
    ("WorldInfo", 114, "OnSeriousBombExploded"),
    ("WorldInfo", 140, "TheEndSequence"),
];

/// The numbers of the shipped demos' build (inferred, medium): a number is listed only where the
/// arguments of the calls seen (animation, tool file and shooting names) or their targets say which
/// function it is.
const SHIPPED: &[(&str, u32, &str)] = &[
    ("BaseItem", 93, "OnItemPicked"),
    ("GenericProjectile", 97, "OnProjectileKilled"),
    ("LeggedPuppet", 244, "DoKnockOut"),
    ("LeggedPuppet", 250, "PlayEnteringIntoRideSequence"),
    ("LeggedPuppet", 251, "PlayExitingFromRideSequence"),
    ("LeggedPuppet", 261, "DoGenericLeapOntoFoe"),
    ("Prop", 93, "Destroy"),
    ("Puppet", 98, "StoreTool"),
    ("Puppet", 110, "DoGenericAnimation"),
    ("Puppet", 113, "DoGenericShooting"),
    ("Puppet", 132, "DoExplode"),
    ("Puppet", 148, "DoStartPatroling"),
    ("Puppet", 149, "DoStopPatroling"),
];

/// The classes that declare the calls of a target of class `class` (a world file's class name such
/// as `SDoorEntity`, or the name of a run-time code), the most derived first.
fn declaring(class: &str) -> [&str; 3] {
    let stem = class.get(1..).unwrap_or("").trim_end_matches("Entity");
    match stem {
        "PlayerPuppet" => [stem, "LeggedPuppet", "Puppet"],
        "LeggedCharacter" => ["LeggedPuppet", "Puppet", ""],
        "AircraftCharacter"
        | "HovercraftCharacter"
        | "TurretCharacter"
        | "RollingBallCharacter" => ["Puppet", "", ""],
        _ if stem.contains("Item") => ["BaseItem", "", ""],
        _ => [stem, "", ""],
    }
}

/// The class name of a run-time class code, in the form [`name_of`] takes (`None` for a code this
/// crate does not know).
pub fn class_of_code(code: u32) -> Option<&'static str> {
    match code {
        0x16 => Some("CGameInfoEntity"),
        0x11000 => Some("CPlayerBrainEntity"),
        classes::PLAYER_PUPPET => Some("CPlayerPuppetEntity"),
        0x16017 => Some("CGenericProjectileEntity"),
        _ => classes::WORLD_CODES
            .iter()
            .find(|(c, _)| *c == code)
            .map(|(_, n)| *n),
    }
}

/// The function that number `id` names on a target of class `class`, in the installed build's demos
/// or (`shipped`) in those that ship with the game. `None` when it is not known.
pub fn name_of(class: &str, id: u32, shipped: bool) -> Option<&'static str> {
    let table = if shipped { SHIPPED } else { INSTALLED };
    declaring(class).iter().find_map(|owner| {
        table
            .iter()
            .find(|(c, i, _)| c == owner && *i == id)
            .map(|(_, _, name)| *name)
    })
}

/// One remote call of a demo.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteCall {
    /// When the server made it.
    pub time: i64,
    /// The target's server handle.
    pub handle: u32,
    /// The target's id in the level file, for a level entity.
    pub level_id: Option<u32>,
    /// Sent reliably.
    pub reliable: bool,
    /// The number on the wire.
    pub id: u32,
    /// The function, where known ([`name_of`]).
    pub name: Option<&'static str>,
    /// The packed arguments, in the order the function declares them.
    pub args: Vec<u8>,
}

impl RemoteCall {
    /// The `i`-th four bytes of the arguments as an integer: a number, a flag, an entity handle or
    /// a string table index.
    pub fn word(&self, i: usize) -> Option<u32> {
        let bytes = self.args.get(i * 4..i * 4 + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    }
}

//! A save leaves out what it names (roadmap T09-875). A member of the session is either saved or listed with the reason in
//! `play_save.rs` (a new one does not compile otherwise); a member of anything inside the state that is marked `skip` for
//! the encoder is listed here with the reason. A new one that is neither saved nor listed fails this test, so the next
//! thing a game keeps is not forgotten by the save without somebody having said so.

use std::path::{Path, PathBuf};

/// `(file, member, why a save does not hold it)`; the file is under `crates/`.
const LEFT_OUT: &[(&str, &str, &str)] = &[
    (
        "ss2-game/src/entities.rs",
        "enemies_just_died",
        "how many enemies the last burial took: added to the kills in the same call",
    ),
    (
        "ss2-game/src/play_rides.rs",
        "placed",
        "where a guest's own ride was put by its last step: made at every step, and a guest saves nothing",
    ),
    (
        "ss2-game/src/debris_box.rs",
        "middle",
        "a tumbling body's middle: put again from the model's placement at every step",
    ),
    (
        "ss2-game/src/debris_box.rs",
        "rotation",
        "a tumbling body's turn: put again from the model's placement at every step",
    ),
    (
        "ss2-game/src/entities.rs",
        "classes",
        "the ids of the level's classes, taken again from the fresh level (`adopt_level_data`)",
    ),
    (
        "ss2-game/src/entities.rs",
        "ai_clock",
        "what `ai_time` is rounded from; it goes on from the saved `ai_time` (`advance_ai_clock`)",
    ),
    (
        "ss2-game/src/entities.rs",
        "damaged_by_seat",
        "the seat of the turn a damage was taken in; set with every damage",
    ),
    (
        "ss2-game/src/entities.rs",
        "level_mark",
        "what the level's file holds, taken again from the fresh level (`adopt_level_data`)",
    ),
    (
        "ss2-game/src/entities.rs",
        "hung_still",
        "set before every update from the seats that are connected (a team's session keeps what hangs from a hinge still)",
    ),
    (
        "ss2-game/src/entities.rs",
        "coop_strength",
        "set before every update from the seats that are connected",
    ),
    (
        "ss2-game/src/entities.rs",
        "shown",
        "co-op replica only: where a body is drawn between two snapshots",
    ),
    (
        "ss2-game/src/entities.rs",
        "told_deed",
        "co-op replica only: what the host says a character does, and a guest saves nothing",
    ),
    (
        "ss2-game/src/entities.rs",
        "threat_sounds",
        "the shots of this tick that the puppets listen to, taken within the tick",
    ),
    (
        "ss2-game/src/entities.rs",
        "patrol_commands",
        "a diagnostic count of script commands",
    ),
    (
        "ss2-game/src/entities.rs",
        "prop_landings",
        "the dust of a hard touch, shown within the frame",
    ),
    (
        "ss2-game/src/entities.rs",
        "water_fx",
        "bubbles not yet taken by the presentation, taken within the frame",
    ),
    (
        "ss2-game/src/entities.rs",
        "material_slow",
        "noted again at each step from the floor under the puppets",
    ),
    (
        "ss2-game/src/entities.rs",
        "pickup_rules",
        "set by the session with the seats, in a game of one seat there are none",
    ),
    (
        "ss2-game/src/entities.rs",
        "air_wishes",
        "what the legs of a puppet in flight asked for this tick",
    ),
    (
        "ss2-game/src/entities.rs",
        "enemy_heights",
        "level data, taken again from the fresh level (`adopt_level_data`)",
    ),
    (
        "ss2-game/src/entities.rs",
        "carrier_proteins",
        "the session says it at every step",
    ),
    (
        "ss2-game/src/entities.rs",
        "replica_ids",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities.rs",
        "replica_made",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities.rs",
        "replica_unmade",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities.rs",
        "trodden",
        "where the players were a tick ago: a loaded game starts without a way behind it",
    ),
    (
        "ss2-game/src/entities.rs",
        "replica_burning",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities.rs",
        "replica_looks",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities.rs",
        "replica_told",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities.rs",
        "replica_said_missed",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities.rs",
        "replica_own_models",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities.rs",
        "replica_mode",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities.rs",
        "replica_shovable",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities.rs",
        "replica_mechanisms",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities.rs",
        "tap_messages",
        "a copy for the co-op clients, made again by `net_tap`",
    ),
    (
        "ss2-game/src/entities.rs",
        "tap_statics",
        "a copy for the co-op clients, made again by `net_tap`",
    ),
    (
        "ss2-game/src/entities.rs",
        "tap_effects",
        "a copy for the co-op clients, made again by `net_tap`",
    ),
    (
        "ss2-game/src/entities.rs",
        "replica_shakes",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities_air.rs",
        "heard",
        "how loud a puppet moves for its rider or a co-op guest: said again at every step",
    ),
    (
        "ss2-game/src/entities_air.rs",
        "shown",
        "co-op replica only: how far it was seen to go in the last 0.2 s",
    ),
    (
        "ss2-game/src/entities_anim.rs",
        "puppet_spines",
        "read from the characters' files, taken again from the fresh level (`adopt_level_data`)",
    ),
    (
        "ss2-game/src/entities_anim.rs",
        "replica_told",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities_anim.rs",
        "replica_part",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities_anim.rs",
        "replica_waiting",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities_level_flow.rs",
        "effects_before",
        "co-op replica only: the effects its host had started before it came",
    ),
    (
        "ss2-game/src/entities_level_flow.rs",
        "effects_told",
        "co-op replica only: whether its host has told of the effects",
    ),
    (
        "ss2-game/src/entities_level_flow.rs",
        "superseded",
        "the slots of a latent action that the runtime takes within the tick",
    ),
    (
        "ss2-game/src/entities_music.rs",
        "air_control",
        "level data, taken again from the fresh level (`adopt_level_data`)",
    ),
    (
        "ss2-game/src/entities_mover_parts.rs",
        "roster",
        "what the collision world of this run knows the parts by; a loaded world gets one of its own",
    ),
    (
        "ss2-game/src/entities_props.rs",
        "held_elsewhere",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities_props.rs",
        "shown",
        "co-op replica only",
    ),
    (
        "ss2-game/src/entities_props.rs",
        "touch_wait",
        "the half second before a hard touch raises dust again",
    ),
    (
        "ss2-game/src/free_body.rs",
        "colliders",
        "the surfaces by collider, made from the level's models as it runs",
    ),
    (
        "ss2-game/src/macros.rs",
        "send_depth",
        "how deep `Send` statements are inside each other: no thread runs while a game is saved",
    ),
    (
        "ss2-game/src/model_clips.rs",
        "rig",
        "read again with the model; a load takes the fresh level's clips (`adopt_clips`)",
    ),
    (
        "ss2-game/src/model_clips.rs",
        "limp",
        "read again with the model; a load takes the fresh level's clips (`adopt_clips`)",
    ),
    (
        "ss2-game/src/model_clips.rs",
        "attachments",
        "read again with the model; a load takes the fresh level's clips (`adopt_clips`)",
    ),
    (
        "ss2-game/src/projectile.rs",
        "lag_ticks",
        "co-op host only: the lag of a remote seat's shot",
    ),
    (
        "ss2-game/src/projectile.rs",
        "predicted",
        "co-op client only",
    ),
    ("ss2-game/src/projectile.rs", "blend", "co-op client only"),
    ("ss2-game/src/projectile.rs", "coasted", "co-op client only"),
    (
        "ss2-game/src/projectile.rs",
        "player_down",
        "whether the player is dead, set by the session at every step",
    ),
    (
        "ss2-game/src/projectile.rs",
        "others",
        "the other players of a team, set by the session at every step",
    ),
    (
        "ss2-game/src/projectile.rs",
        "bodies",
        "the players' bodies a shot can meet, set by the session at every step",
    ),
    (
        "ss2-game/src/projectile.rs",
        "burst_velocities",
        "how fast the last bursts flew, for the sounds of the frame",
    ),
    (
        "ss2-game/src/projectile.rs",
        "touches",
        "what flames flew through a puppet this step, taken within the tick",
    ),
    (
        "ss2-game/src/projectile.rs",
        "launch_lag",
        "co-op: set before each launch",
    ),
    (
        "ss2-game/src/projectile.rs",
        "launch_shot",
        "co-op: set before each launch",
    ),
    (
        "ss2-game/src/projectile.rs",
        "launch_predicted",
        "co-op client only",
    ),
    (
        "ss2-game/src/rules.rs",
        "lives_added",
        "for the HUD's message of the frame",
    ),
    (
        "ss2-game/src/rules.rs",
        "last_life_by_score",
        "for the HUD's message of the frame",
    ),
    (
        "ss2-game/src/rules.rs",
        "shared_lives",
        "handed on to the seats within the frame",
    ),
    (
        "ss2-game/src/think_rate.rs",
        "policy",
        "the build's own rates",
    ),
    (
        "ss2-game/src/weapon_data.rs",
        "scale",
        "the enemy multiplier, given again by `sync_weapon_rules` at every frame",
    ),
    (
        "ss2-game/src/weapon_data.rs",
        "infinite",
        "the rule of infinite ammunition, given again by `sync_weapon_rules` at every frame",
    ),
    (
        "ss2-game/src/weapon_state.rs",
        "reload_began",
        "when the last reload began: after a load the reload key does not wait out its three seconds",
    ),
    (
        "ss2-game/src/weapon_switch.rs",
        "reload_asked",
        "the reload key as it was pressed; the next step of the weapons takes it",
    ),
    (
        "ss2-game/src/weapon_switch.rs",
        "host_ammo",
        "co-op client only",
    ),
    (
        "ss2-game/src/world_sounds.rs",
        "events",
        "what is waiting to be heard: said again by `replay_sounds` for the loops, the rest is over",
    ),
    (
        "ss2-game/src/world_sounds.rs",
        "deaths",
        "the death cries of puppets gone from the roster, heard within the frame",
    ),
    (
        "ss2-game/src/world_sounds.rs",
        "tap",
        "a copy for the co-op clients",
    ),
    (
        "ss2-physics/src/controller.rs",
        "jump_pending",
        "a jump wish of a frame that ran no substep, spent by the next frame's (T03-107)",
    ),
    (
        "ss2-physics/src/controller.rs",
        "lying",
        "set and cleared inside one step",
    ),
    (
        "ss2-physics/src/controller.rs",
        "moved",
        "how far the last substep moved the feet, for drawing only (T03-107)",
    ),
    ("ss2-sim/src/bus.rs", "subscribers", "code, not state"),
    ("ss2-sim/src/model.rs", "behavior", "code, not state"),
    (
        "ss2-sim/src/model.rs",
        "classes",
        "code, not state: the class table is made by the build",
    ),
];

pub(super) fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir)
        .expect("a folder of sources")
        .flatten()
    {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n != "tests") {
                sources(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !name.ends_with("tests.rs") {
                out.push(path);
            }
        }
    }
}

/// `(file, member)` of everything the encoder is told to skip.
fn skipped() -> Vec<(String, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for krate in ["ss2-game", "ss2-sim", "ss2-physics"] {
        sources(&crates.join(krate).join("src"), &mut files);
    }
    let mut found = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("a source");
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let line = line.trim();
            // `skip_serializing_if` leaves a member out only while it is its default: it is saved when it is not.
            let marked = line.starts_with("#[serde(")
                && line.replace("skip_serializing_if", "").contains("skip");
            if !marked {
                continue;
            }
            let member = lines[i + 1..]
                .iter()
                .map(|l| l.trim())
                .find(|l| !l.starts_with("#[") && !l.starts_with("//") && !l.is_empty())
                .and_then(|l| {
                    let l = l
                        .strip_prefix("pub(crate) ")
                        .or_else(|| l.strip_prefix("pub(super) "))
                        .or_else(|| l.strip_prefix("pub "))
                        .unwrap_or(l);
                    l.split(':').next().map(str::to_owned)
                })
                .expect("a member under the attribute");
            let relative = file
                .strip_prefix(&crates)
                .expect("under crates")
                .to_string_lossy()
                .replace('\\', "/");
            found.push((relative.trim_start_matches("./").to_owned(), member));
        }
    }
    found.sort();
    found.dedup();
    found
}

#[test]
fn every_member_a_save_skips_is_named_with_its_reason() {
    let found = skipped();
    let listed: Vec<(String, String)> = LEFT_OUT
        .iter()
        .map(|(file, member, _)| ((*file).to_owned(), (*member).to_owned()))
        .collect();
    let new: Vec<_> = found.iter().filter(|f| !listed.contains(f)).collect();
    let gone: Vec<_> = listed.iter().filter(|l| !found.contains(l)).collect();
    assert!(
        new.is_empty(),
        "these members are skipped by the encoder and not in LEFT_OUT: save them, or list them with the reason a save does not need them: {new:#?}"
    );
    assert!(
        gone.is_empty(),
        "these are listed in LEFT_OUT and not skipped any more: {gone:#?}"
    );
    assert!(
        LEFT_OUT.iter().all(|(_, _, why)| why.len() > 8),
        "every one says why"
    );
}

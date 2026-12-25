//! What the player's weapons do to the characters of the campaign (roadmap T09-874): a character is made on
//! a flat, open floor in front of a player who holds one weapon, aims at its body and keeps the trigger down
//! as the game's own weapon machine allows, until it is dead. What happened is told beside what its files
//! say a shot does. It judges little: somebody reads it. How to start it: `docs/SCENARIOS.md`. Needs the game
//! data and does nothing unless asked; what it prints is game content and stays out of the repository.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use ss2_core::math::{Quat, Vec3};
use ss2_sim::EntityId;
use ss2_vfs::Vfs;

use crate::combat_fx::CombatFx;
use crate::difficulty::Difficulty;
use crate::entities::{GameplayWorld, KnockOutState, PuppetRuntime};
use crate::every_enemy_tests::{Ground, campaign_kinds, env, floor, number, session, stage};
use crate::play::{PlayInput, PlaySession};
use crate::weapon_data::{WEAPON_STEMS, WeaponDataCache};
use crate::weapon_state::WeaponEvent;
use crate::weapon_switch::{AutoChangeWeapon, InventoryEvent, PlayerWeapons, starting_weapons};

const DT: f32 = 1.0 / 60.0;

/// How a weapon is used.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Use {
    /// The trigger is held down.
    Held,
    /// A charging weapon is let go at once (not charged).
    Tap,
    /// A charging weapon is held to its full charge.
    Charged,
    /// The sniper rifle zoomed in (its zoomed damage).
    Zoomed,
    /// The hand grenade (the button beside the weapon).
    HandGrenade,
}

/// What one weapon in one use is called, and its index.
fn weapons_named(asked: &str) -> Vec<(String, u16, Use)> {
    let mut out = Vec::new();
    for &(index, stem) in WEAPON_STEMS {
        if asked != "all"
            && !asked
                .split(',')
                .any(|a| stem.to_ascii_lowercase().contains(&a.to_ascii_lowercase()))
        {
            continue;
        }
        if matches!(index, 1 | 7 | 10) {
            out.push((format!("{stem}/tap"), index, Use::Tap));
            out.push((format!("{stem}/charged"), index, Use::Charged));
        } else if index == 13 {
            out.push((stem.to_owned(), index, Use::Held));
            out.push((format!("{stem}/zoomed"), index, Use::Zoomed));
        } else {
            out.push((stem.to_owned(), index, Use::Held));
        }
    }
    if asked == "all" || asked.split(',').any(|a| a == "grenade") {
        out.push(("HandGrenade".to_owned(), u16::MAX, Use::HandGrenade));
    }
    out
}

/// What the files say one shot (one trigger pull) of `weapon` does to a character: pellets, damage each, kind.
fn nominal(vfs: &dyn Vfs, weapon: u16) -> (String, f32) {
    use crate::hitscan_data::load_hitscan_for_weapon;
    if let Ok(h) = load_hitscan_for_weapon(vfs, weapon, false) {
        return (
            format!(
                "{} x {} {:?}, spread {}..{} at {} m, range {}",
                h.pellets,
                h.damage,
                h.damage_type,
                h.radius_min,
                h.radius_max,
                h.scatter_distance,
                h.range
            ),
            h.pellets as f32 * h.damage,
        );
    }
    match crate::projectile_data::load_projectile_for_weapon(vfs, weapon, false) {
        Ok(c) => (
            format!(
                "direct {:?} area {:?} hotspot {:?} falloff {:?} speed {} life {}",
                c.direct_damage,
                c.area_damage,
                c.damage_hotspot,
                c.damage_falloff,
                c.flying_speed,
                c.life_time
            ),
            c.direct_damage.at_zero + c.area_damage.at_zero,
        ),
        Err(e) => (format!("({e})"), 0.0),
    }
}

/// What came of one weapon against one character from one distance.
#[derive(Default)]
struct Report {
    volleys: usize,
    pellets: usize,
    hit_pellets: usize,
    first_shot: Option<f32>,
    first_hurt: Option<f32>,
    died: Option<f32>,
    dealt: f32,
    hurts: usize,
    knock_outs: usize,
    shove: f32,
    /// The most it moved in one tick of a hit beyond what it moved the tick before.
    jump: f32,
    cut_attacks: usize,
    corpse: String,
    lay: f32,
    gone: Option<f32>,
    burst: usize,
    effects: BTreeMap<String, usize>,
    score: i64,
    spawned: usize,
    health: f32,
    armour: f32,
    explode_at: Option<i32>,
    /// The clips it played in the 0.3 s after a hit while it lived, in ticks.
    reacts: BTreeMap<String, usize>,
    /// Where the pieces of a burst body came to lie.
    pieces: String,
    /// What the second character lost, and whether it died.
    other_dealt: f32,
    other_died: bool,
    /// The height of the body above the floor 1 s after it fell, and the lowest and highest it was then.
    rest_y: Option<f32>,
    y_range: (f32, f32),
    accumulated: i32,
}

/// Put the player on a weapon with ammunition for ever.
fn arm(weapon: u16, vfs: &dyn Vfs, cache: &mut WeaponDataCache) -> PlayerWeapons {
    let mut owned = starting_weapons(false);
    for (i, _) in WEAPON_STEMS {
        owned.insert(*i);
    }
    let mut weapons = PlayerWeapons::new(owned, AutoChangeWeapon::Off, weapon, cache, vfs);
    weapons.ammo_mut().set_session_rules(1, true);
    weapons
        .ammo_mut()
        .set_count(crate::weapon_data::AmmoKind::HandGrenades, 99);
    weapons
}

/// Where the pieces of a body that burst lie: thrown as the app throws them (`debris_view`), on the floor of `s`.
fn pieces_of(vfs: &dyn Vfs, s: &PlaySession, death: &crate::combat_fx::DeathBurst) -> String {
    use crate::debris::{BlastPush, Debris, ModelBreak, destruction_of, piece_body};
    let Some(model) = crate::model_clips::puppet_model_path(vfs, &death.params_path) else {
        return "no model".to_owned();
    };
    let Some(config) = destruction_of(vfs, &model).filter(|c| c.is_for_pc()) else {
        return "its model has no pieces".to_owned();
    };
    let (_, rotation, position) = death.transform.to_scale_rotation_translation();
    let at = ModelBreak::new(model, position, rotation, death.stretch);
    let mut debris = Debris::default();
    let bodies: BTreeMap<String, crate::debris::PieceBody> = config
        .debris
        .iter()
        .flat_map(|e| e.alternatives.iter().map(|a| a.model.clone()))
        .map(|m| {
            (
                m.to_ascii_lowercase(),
                piece_body(vfs, &m).unwrap_or_default(),
            )
        })
        .collect();
    let body = |m: &str| {
        bodies
            .get(&m.to_ascii_lowercase())
            .copied()
            .unwrap_or_default()
    };
    for effect in &config.debris {
        debris.spawn_weighing(effect, &at, &body);
    }
    let thrown = debris.pieces().len();
    debris.blast(
        0,
        position + Vec3::Y * 0.2,
        BlastPush {
            impulse: death.impulse,
            up_ratio: death.up_ratio,
            hotspot: death.hotspot,
            falloff: death.falloff,
        },
    );
    let mut out = format!("{thrown} pieces");
    let world = s.collision_world();
    let gravity = Vec3::new(0.0, -9.81, 0.0);
    let mut gone = None;
    for tick in 0..(40.0 / DT) as usize {
        debris.step(world, gravity, DT);
        let t = (tick + 1) as f32 * DT;
        for mark in [1.0f32, 4.0, 12.0] {
            if (t - mark).abs() < DT * 0.5 {
                let list = debris.pieces();
                let air = list
                    .iter()
                    .filter(|p| p.position.y > position.y + 0.6)
                    .count();
                let under = list
                    .iter()
                    .filter(|p| p.position.y < position.y - 0.6)
                    .count();
                let far = list
                    .iter()
                    .map(|p| ((p.position - position) * Vec3::new(1.0, 0.0, 1.0)).length())
                    .fold(0.0f32, f32::max);
                let _ = write!(
                    out,
                    "; at {mark:.0}s {} left, {air} above, {under} below the floor, furthest {far:.1} m",
                    list.len()
                );
            }
        }
        if gone.is_none() && debris.pieces().is_empty() {
            gone = Some(t);
        }
    }
    let _ = write!(
        out,
        "; all gone {}",
        gone.map_or("NOT within 40 s".to_owned(), |t| format!("at {t:.1}s"))
    );
    out
}

/// Where the player points the crosshair: the point the files give for a shot to steer at
/// ([`PuppetRuntime::shoot_target`]) when it lies on the body, else the middle of the hull nearest
/// to it (the Worm's lies 1.6 m beside its body; a player aims at what he sees).
fn aim_point(p: &PuppetRuntime) -> Vec3 {
    let target = p.shoot_target();
    if p.nearest_part(target).is_none_or(|(d, _)| d <= 0.05) {
        return target;
    }
    p.hit_volumes()
        .into_iter()
        .map(|(centre, _)| centre)
        .min_by(|a, b| a.distance(target).total_cmp(&b.distance(target)))
        .unwrap_or(target)
}

/// One fight: `weapon` in `how` against `kind`'s record from `far` metres.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn shoot(
    vfs: &dyn Vfs,
    ground: &std::sync::Arc<ss2_world::scene::LevelScene>,
    world: &GameplayWorld,
    record: &ss2_sim::Record,
    flies: bool,
    weapon: u16,
    how: Use,
    far: f32,
    difficulty: Difficulty,
    seconds: f32,
    trace: bool,
    still: bool,
    second: Option<Vec3>,
) -> Option<Report> {
    let mut s: PlaySession = session(ground, world, difficulty, far);
    // "Still": nobody sees the player, so the character stands where it was made until it is hurt.
    s.set_cheats(false, still);
    if how == Use::Zoomed {
        s.set_sniper_zoom(0.25, 4.0);
    }
    let turned = Quat::from_rotation_y(std::f32::consts::PI);
    let mut start = Vec3::new(0.0, 0.05, 0.0);
    if flies {
        start.y = 10.0;
    }
    let main: EntityId = s.gameplay_mut().stage_one(record, start, turned)?;
    s.set_respawn_on_fire(true);
    // A second one of the same kind, beside or behind the first, to see what one shot does to both.
    let other: Option<EntityId> =
        second.and_then(|by| s.gameplay_mut().stage_one(record, start + by, turned));
    let mut other_health = other.and_then(|o| s.gameplay().puppet(o).map(|p| p.health));
    let mut cache = WeaponDataCache::new(false);
    let mut weapons = arm(
        if how == Use::HandGrenade { 12 } else { weapon },
        vfs,
        &mut cache,
    );
    let mut r = Report::default();
    let mut burst_of: Option<crate::combat_fx::DeathBurst> = None;
    let score = s.game_mode().score();
    {
        let p = s.gameplay().puppet(main)?;
        r.health = p.health;
        r.armour = p.armor;
        r.explode_at = p.death.map(|d| d.threshold);
    }
    let before = s.gameplay().puppet(main)?.position;
    let (mut last_health, mut pos_at_hit, mut was_attacking) = (r.health, None::<Vec3>, false);
    let mut dead_at: Option<Vec3> = None;
    let (mut last_pos, mut last_step) = (before, 0.0f32);
    let mut since_hurt = 9.0f32;
    let mut held_for = 0.0f32;
    let mut grenade_wait = 0.0f32;
    let mut sink_seen = false;
    let ticks = (seconds / DT) as usize;
    for tick in 0..ticks {
        let t = tick as f32 * DT;
        s.set_vitals(100.0, 0.0);
        let aim = s.gameplay().puppet(main).map(aim_point);
        let alive = aim.is_some();
        if let Some(at) = aim {
            s.look_at(at);
        }
        // Where the trigger is.
        let fire = alive
            && t >= 0.5
            && match how {
                Use::Held | Use::Zoomed => true,
                Use::Tap => {
                    held_for += DT;
                    let cycle = held_for % 0.9;
                    cycle < 0.05
                }
                Use::Charged => {
                    held_for += DT;
                    let cycle = held_for % 2.6;
                    cycle < 2.0
                }
                Use::HandGrenade => false,
            };
        if how == Use::HandGrenade && alive && t >= 0.5 {
            grenade_wait -= DT;
            if grenade_wait <= 0.0 {
                match s.throw_hand_grenade(weapons.ammo_mut(), vfs) {
                    Ok(Some(_)) => {
                        grenade_wait = 0.1;
                        r.volleys += 1;
                        r.spawned += 1;
                        r.first_shot.get_or_insert(t);
                    }
                    Ok(None) => {}
                    Err(e) => eprintln!("    no grenade: {e}"),
                }
            }
        }
        let events = if how == Use::HandGrenade {
            Vec::new()
        } else {
            weapons.step(DT, fire, &mut cache, vfs)
        };
        for event in events {
            let InventoryEvent::Weapon { weapon, event } = event else {
                continue;
            };
            match event {
                WeaponEvent::FuseBurned => {
                    let n = s.explode_serious_bomb();
                    r.volleys += 1;
                    r.first_shot.get_or_insert(t);
                    r.pellets += n;
                }
                WeaponEvent::Fired { count, fire_power } => {
                    if weapon != crate::weapon_fire::SERIOUS_BOMB {
                        r.volleys += 1;
                    }
                    r.first_shot.get_or_insert(t);
                    match s.fire_weapon_shot_from(
                        weapon,
                        fire_power,
                        count,
                        None,
                        false,
                        vfs,
                        &mut [],
                    ) {
                        Ok(out) => {
                            r.pellets += out.hitscan.len();
                            r.hit_pellets +=
                                out.hitscan.iter().filter(|h| h.target.is_some()).count();
                            r.spawned += out.spawned.len();
                            r.pellets += out.cuts.len() + out.beams.len();
                            r.hit_pellets += out.cuts.iter().filter(|c| !c.hits.is_empty()).count();
                            r.hit_pellets +=
                                out.beams.iter().filter(|b| !b.hits.is_empty()).count();
                        }
                        Err(e) => eprintln!("    could not fire: {e}"),
                    }
                }
                _ => {}
            }
        }
        s.update(&PlayInput::default(), DT);
        for fx in s.take_combat_fx() {
            let all = format!("{fx:?}");
            let end = all.find([' ', '(', '{']).unwrap_or(all.len());
            *r.effects.entry(all[..end].to_owned()).or_default() += 1;
            match fx {
                CombatFx::Death(d) => {
                    r.burst += 1;
                    burst_of.get_or_insert(d);
                }
                CombatFx::CorpseSink(_) => sink_seen = true,
                _ => {}
            }
        }
        let _ = s.gameplay_mut().take_world_sounds();
        let _ = s.gameplay_mut().drain_sound_requests();
        if let (Some(o), Some(before)) = (other, other_health) {
            match s.gameplay().puppet(o) {
                Some(p) => {
                    r.other_dealt += (before - p.health).max(0.0);
                    other_health = Some(p.health);
                }
                None => {
                    r.other_dealt += before.max(0.0);
                    r.other_died = true;
                    other_health = None;
                }
            }
        }
        if let Some(p) = s.gameplay().puppet(main) {
            let change = p.health - last_health;
            if change < 0.0 {
                r.hurts += 1;
                r.dealt -= change;
                r.first_hurt.get_or_insert(t);
                pos_at_hit.get_or_insert(p.position);
                if trace {
                    eprintln!(
                        "    {t:.2} hurt {:.1} -> {:.1}, armour {:.1}",
                        last_health, p.health, p.armor
                    );
                }
            }
            let step = ((p.position - last_pos) * Vec3::new(1.0, 0.0, 1.0)).length();
            if change < 0.0 {
                r.jump = r.jump.max(step - last_step);
            }
            (last_pos, last_step) = (p.position, step);
            since_hurt = if change < 0.0 { 0.0 } else { since_hurt + DT };
            if since_hurt < 0.3
                && let Some(clip) = p.actions.animation()
            {
                *r.reacts.entry(clip.to_owned()).or_default() += 1;
            }
            if matches!(p.ko, KnockOutState::Down { .. }) && r.knock_outs == 0 {
                r.knock_outs = 1;
            }
            if was_attacking && !p.actions.is_attacking() && change < 0.0 {
                r.cut_attacks += 1;
            }
            was_attacking = p.actions.is_attacking();
            last_health = p.health;
            r.accumulated = p.accumulated_damage.max(r.accumulated);
            if let Some(at) = pos_at_hit {
                r.shove = r
                    .shove
                    .max(((p.position - at) * Vec3::new(1.0, 0.0, 1.0)).length());
            }
            dead_at = Some(p.position);
        } else if r.died.is_none() {
            r.died = Some(t);
            r.score = s.game_mode().score() - score;
            r.dealt += last_health.max(0.0);
        }
        if r.died.is_some() {
            if let Some(c) = s.gameplay().corpses().find(|c| c.entity == main) {
                if r.corpse.is_empty() {
                    r.corpse = format!("{:?} {:.0}s", c.clip, c.remaining());
                }
                let from = dead_at.unwrap_or(before);
                r.lay = r
                    .lay
                    .max(((c.position - from) * Vec3::new(1.0, 0.0, 1.0)).length());
                let since = t - r.died.unwrap_or(t);
                if since >= 1.0 && r.rest_y.is_none() {
                    r.rest_y = Some(c.position.y);
                }
                if since >= 0.5 {
                    let (lo, hi) = r.y_range;
                    r.y_range = if r.y_range == (0.0, 0.0) {
                        (c.position.y, c.position.y)
                    } else {
                        (lo.min(c.position.y), hi.max(c.position.y))
                    };
                }
            } else if r.gone.is_none() && r.died.is_some_and(|d| t > d + 0.1) {
                r.gone = Some(t);
            }
            // Followed a few seconds after the death: how far the body goes.
            if t > r.died.unwrap_or(0.0) + if other.is_some() { 3.0 } else { 6.0 } {
                break;
            }
        }
        if r.died.is_none() && how == Use::HandGrenade && r.volleys >= 12 {
            // Twelve grenades is enough to say.
            if t > 10.0 {
                break;
            }
        }
    }
    let _ = sink_seen;
    if let Some(d) = burst_of
        .as_ref()
        .filter(|_| env("SS2_KILL_PIECES").is_some())
    {
        r.pieces = pieces_of(vfs, &s, d);
    }
    Some(r)
}

fn tell(r: &Report, file_volley: f32) -> String {
    let mut out = String::new();
    let expect = if file_volley > 0.0 {
        format!("{:.0}", ((r.health + r.armour) / file_volley).ceil())
    } else {
        "?".to_owned()
    };
    let died = r
        .died
        .map_or("NOT DEAD".to_owned(), |t| format!("dead {t:.1}"));
    let _ = write!(
        out,
        "volleys {} pellets {}/{} shots {} first {} hurt {} {died} dealt {:.0} of {:.0}+{:.0} (files: {file_volley:.0} a volley, so {expect}) hurts {} ko {} cut {} jump {:.2} lay {:.1}",
        r.volleys,
        r.hit_pellets,
        r.pellets,
        r.spawned,
        r.first_shot.map_or("-".into(), |t| format!("{t:.2}")),
        r.first_hurt.map_or("-".into(), |t| format!("{t:.2}")),
        r.dealt,
        r.health,
        r.armour,
        r.hurts,
        r.knock_outs,
        r.cut_attacks,
        r.jump,
        r.lay
    );
    if !r.pieces.is_empty() {
        let _ = write!(out, " | PIECES {}", r.pieces);
    }
    if !r.reacts.is_empty() {
        let _ = write!(out, " | REACTS {:?}", r.reacts);
    }
    if r.other_dealt > 0.0 || r.other_died {
        let _ = write!(
            out,
            " | SECOND lost {:.0} {}",
            r.other_dealt,
            if r.other_died { "DIED" } else { "alive" }
        );
    }
    if r.died.is_some() {
        let _ = write!(
            out,
            " | body {} y {:.2} ({:.2}..{:.2}) gone {} burst {} (needs {:?}, had {}) score {} fx {:?}",
            r.corpse,
            r.rest_y.unwrap_or(f32::NAN),
            r.y_range.0,
            r.y_range.1,
            r.gone.map_or("-".into(), |t| format!("{t:.1}")),
            r.burst,
            r.explode_at,
            r.accumulated,
            r.score,
            r.effects
        );
    }
    out
}

/// `SS2_KILL` names characters (parts of their names, commas), `top:N` the N most placed, or `all`;
/// `SS2_KILL_WEAPONS` names weapons (parts of their names, commas, `grenade` for the hand grenade) or `all`;
/// `SS2_KILL_METRES` the distances (3,15,60); `SS2_KILL_SECONDS` how long each is followed (30);
/// `SS2_KILL_DIFFICULTY` (`normal`), `SS2_KILL_TRACE` (every hurt, one by one).
#[test]
fn what_weapons_do_to_characters() {
    let Ok(dir) = ss2_testkit::game_data_dir() else {
        eprintln!("skipped: no game data");
        return;
    };
    let Some(asked) = env("SS2_KILL") else {
        eprintln!("skipped: SS2_KILL is not set");
        return;
    };
    let vfs = ss2_vfs::mount_install(&dir).expect("the install mounts");
    let (kinds, bytes_of) = campaign_kinds(&vfs);
    let mut chosen: Vec<_> = kinds.into_values().collect();
    if let Some(n) = asked.strip_prefix("top:") {
        chosen.sort_by(|a, b| b.count.cmp(&a.count).then(a.name.cmp(&b.name)));
        chosen.truncate(n.parse().unwrap_or(10));
    } else if asked != "all" {
        chosen.retain(|k| asked.split(',').any(|a| k.name.contains(a)));
    }
    chosen.sort_by(|a, b| (&a.level, &a.name).cmp(&(&b.level, &b.name)));
    let weapons = weapons_named(&env("SS2_KILL_WEAPONS").unwrap_or_else(|| "all".into()));
    let metres: Vec<f32> = env("SS2_KILL_METRES")
        .unwrap_or_else(|| "3,15,60".into())
        .split(',')
        .filter_map(|m| m.parse().ok())
        .collect();
    let seconds = number("SS2_KILL_SECONDS", 30.0);
    let difficulty = match env("SS2_KILL_DIFFICULTY").as_deref() {
        Some("tourist") => Difficulty::Tourist,
        Some("easy") => Difficulty::Easy,
        Some("hard") => Difficulty::Hard,
        Some("serious") => Difficulty::Serious,
        _ => Difficulty::Normal,
    };
    let trace = number("SS2_KILL_TRACE", 0.0) > 0.0;
    // Who sees the player: the character fights back (`live`), or does not see him (`still`).
    let modes: Vec<bool> = match env("SS2_KILL_MODE").as_deref() {
        Some("live") => vec![false],
        Some("still") => vec![true],
        _ => vec![true, false],
    };
    let open = floor(Ground::Open);
    eprintln!("WEAPONS' FILES");
    let mut files = BTreeMap::new();
    for (name, index, _) in &weapons {
        if *index != u16::MAX {
            let (text, per) = nominal(&vfs, *index);
            eprintln!("  {name} ({index}): {text}");
            files.insert(*index, per);
        }
    }
    let mut standing: Option<(String, GameplayWorld)> = None;
    for kind in &mut chosen {
        if standing.as_ref().is_none_or(|(l, _)| *l != kind.level) {
            let (world, _) = stage(&vfs, &bytes_of[&kind.level]);
            standing = Some((kind.level.clone(), world));
        }
        let world = &standing.as_ref().expect("just set").1;
        let mut friendly = false;
        {
            let mut probe = session(&open, world, difficulty, 500.0);
            let one = probe
                .gameplay_mut()
                .stage_one(&kind.record, Vec3::Y * 0.05, Quat::IDENTITY);
            probe.update(&PlayInput::default(), DT);
            if let Some(p) = probe
                .gameplay()
                .alive_puppets()
                .find(|p| Some(p.entity) == one)
            {
                kind.flies =
                    p.medium() == ss2_format_cb::Medium::Air && !kind.name.starts_with("Worm");
                friendly = p.alignment != crate::entities::Alignment::Evil;
                eprintln!(
                    "KIND {} x{} in {:?}: aim point {:.2} m off the body, hulls {} mass {:?} stretch {} health {} armour {} explodes at {:?} score {} sniper x{}",
                    kind.name,
                    kind.count,
                    kind.levels,
                    p.nearest_part(p.shoot_target())
                        .map_or(f32::NAN, |(d, _)| d),
                    {
                        let v = p.hit_volumes();
                        let (lo, hi) =
                            v.iter().fold((f32::MAX, f32::MIN), |(lo, hi), (c, shape)| {
                                let half = match shape {
                                    ss2_physics::query::Shape::Box { half_extents } => {
                                        half_extents.y
                                    }
                                    ss2_physics::query::Shape::Sphere { radius } => *radius,
                                    ss2_physics::query::Shape::Capsule {
                                        half_height,
                                        radius,
                                    } => half_height + radius,
                                    _ => 0.0,
                                };
                                (
                                    lo.min(c.y - half - p.position.y),
                                    hi.max(c.y + half - p.position.y),
                                )
                            });
                        format!(
                            "{} spanning y {lo:.2}..{hi:.2} aim y {:.2}",
                            v.len(),
                            p.shoot_target().y - p.position.y
                        )
                    },
                    p.mass,
                    p.stretch,
                    p.health,
                    p.armor,
                    p.death.map(|d| (d.threshold, d.ignore_bullets)),
                    p.kill_score,
                    p.sniper_multiplier
                );
            }
        }
        if friendly {
            eprintln!("  (not the player's foe: skipped)");
            continue;
        }
        // One shot at two of them, one behind the other (2 m) and side by side (1.5 m).
        if env("SS2_KILL_PAIRS").is_some() {
            for (name, index, how) in &weapons {
                for (what, by) in [
                    ("behind", Vec3::new(0.0, 0.0, -2.0)),
                    ("beside", Vec3::new(1.5, 0.0, 0.0)),
                ] {
                    let Some(r) = shoot(
                        &vfs,
                        &open,
                        world,
                        &kind.record,
                        kind.flies,
                        *index,
                        *how,
                        10.0,
                        difficulty,
                        seconds.min(12.0),
                        false,
                        true,
                        Some(by),
                    ) else {
                        continue;
                    };
                    eprintln!("  {name:>20} pair {what}: {}", tell(&r, 0.0));
                }
            }
            continue;
        }
        for (name, index, how) in &weapons {
            for still in modes.iter().copied() {
                for &far in &metres {
                    let Some(r) = shoot(
                        &vfs,
                        &open,
                        world,
                        &kind.record,
                        kind.flies,
                        *index,
                        *how,
                        far,
                        difficulty,
                        seconds,
                        trace,
                        still,
                        None,
                    ) else {
                        eprintln!("  {name} {far} m: NOT MADE");
                        continue;
                    };
                    let per = files.get(index).copied().unwrap_or(0.0);
                    eprintln!(
                        "  {name:>20} {far:>4} m {}: {}",
                        if still { "still" } else { "live " },
                        tell(&r, per)
                    );
                }
            }
        }
    }
}

/// What one weapon does to one placed prop: volleys until each phase of it is broken.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn shoot_prop(
    vfs: &dyn Vfs,
    ground: &std::sync::Arc<ss2_world::scene::LevelScene>,
    record: &ss2_sim::Record,
    weapon: u16,
    how: Use,
    far: f32,
    seconds: f32,
) -> Option<String> {
    use crate::ai::AiProfile;
    let mut world = GameplayWorld::new();
    let mut record = record.clone();
    record.parent = None;
    record.placement = Some(ss2_sim::Transform::from_translation([0.0, 0.1, 0.0]));
    let report = world.spawn_records(&[record]);
    let id = report.entities.iter().find_map(|&(_, e)| e)?;
    world.resolve_enemy_attacks(vfs, &AiProfile::default());
    let mut s: PlaySession = session(ground, &world, Difficulty::Normal, far);
    let mut cache = WeaponDataCache::new(false);
    let mut weapons = arm(
        if how == Use::HandGrenade { 12 } else { weapon },
        vfs,
        &mut cache,
    );
    let phase_of = |s: &PlaySession| s.gameplay().prop(id).map(|p| p.model_path.clone());
    let mut last = phase_of(&s)?;
    let mut phases: Vec<(String, usize, f32)> = Vec::new();
    let (mut volleys, mut held_for, mut grenade_wait) = (0usize, 0.0f32, 0.0f32);
    let ticks = (seconds / DT) as usize;
    let mut gone = None;
    for tick in 0..ticks {
        let t = tick as f32 * DT;
        s.set_vitals(100.0, 0.0);
        let aim = s
            .gameplay()
            .damage_target_refs()
            .first()
            .map(|d| d.aim_point());
        if let Some(at) = aim {
            s.look_at(at);
        }
        let fire = aim.is_some()
            && t >= 0.5
            && match how {
                Use::Held | Use::Zoomed => true,
                Use::Tap => {
                    held_for += DT;
                    held_for % 0.9 < 0.05
                }
                Use::Charged => {
                    held_for += DT;
                    held_for % 2.6 < 2.0
                }
                Use::HandGrenade => false,
            };
        if how == Use::HandGrenade && aim.is_some() && t >= 0.5 {
            grenade_wait -= DT;
            if grenade_wait <= 0.0
                && s.throw_hand_grenade(weapons.ammo_mut(), vfs)
                    .ok()
                    .flatten()
                    .is_some()
            {
                grenade_wait = 0.1;
                volleys += 1;
            }
        }
        let events = if how == Use::HandGrenade {
            Vec::new()
        } else {
            weapons.step(DT, fire, &mut cache, vfs)
        };
        for event in events {
            let InventoryEvent::Weapon { weapon, event } = event else {
                continue;
            };
            match event {
                WeaponEvent::FuseBurned => {
                    s.explode_serious_bomb();
                    volleys += 1;
                }
                WeaponEvent::Fired { count, fire_power } => {
                    volleys += 1;
                    let _ = s.fire_weapon_shot_from(
                        weapon,
                        fire_power,
                        count,
                        None,
                        false,
                        vfs,
                        &mut [],
                    );
                }
                _ => {}
            }
        }
        s.update(&PlayInput::default(), DT);
        let _ = s.take_combat_fx();
        let _ = s.gameplay_mut().take_world_sounds();
        let _ = s.gameplay_mut().drain_sound_requests();
        let now = phase_of(&s).flatten();
        if now != last.clone().into() && now.is_some() && gone.is_none() {
            phases.push((last.clone().unwrap_or_default(), volleys, t));
            last = now;
        }
        if s.gameplay().prop(id).is_none() || s.gameplay().prop_count() == 0 {
            phases.push((last.clone().unwrap_or_default(), volleys, t));
            gone = Some(t);
            break;
        }
    }
    let short = |m: &str| m.rsplit(['/', '\\']).next().unwrap_or(m).to_owned();
    let mut out = String::new();
    for (model, v, t) in &phases {
        let _ = write!(out, " {} after {v} at {t:.1}s;", short(model));
    }
    let _ = write!(
        out,
        " {}",
        match gone {
            Some(t) => format!("GONE at {t:.1}s after {volleys}"),
            None => format!("still stands after {volleys} volleys"),
        }
    );
    Some(out)
}

/// `SS2_KILL_PROPS` names props by their model (parts of the path, commas), `top:N` the N most placed in the
/// campaign, or `all`; `SS2_KILL_WEAPONS`, `SS2_KILL_METRES` (default 5,30) and `SS2_KILL_SECONDS` (default 20).
#[test]
fn what_weapons_do_to_props() {
    use ss2_sim::wld_records::{ParsedWld, world_records_in};
    let Ok(dir) = ss2_testkit::game_data_dir() else {
        eprintln!("skipped: no game data");
        return;
    };
    let Some(asked) = env("SS2_KILL_PROPS") else {
        eprintln!("skipped: SS2_KILL_PROPS is not set");
        return;
    };
    let vfs = ss2_vfs::mount_install(&dir).expect("the install mounts");
    let mut found: BTreeMap<String, (usize, ss2_sim::Record, std::collections::BTreeSet<String>)> =
        BTreeMap::new();
    for level in ss2_vfs::levels::discover_levels(&vfs).expect("levels") {
        if !level.id.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let bytes = vfs.read(&level.wld).expect("the level reads").to_vec();
        let wld = ParsedWld::parse(&bytes).expect("a world");
        for record in world_records_in(&wld).expect("records") {
            // A static model that breaks follows the props' rule (`entities_breakables`): tried as a prop.
            if record.class == "CStaticModelEntity" && env("SS2_KILL_STATICS").is_some() {
                let model = record.members.iter().find_map(|m| match &m.value {
                    ss2_sim::RecordValue::File(f) if f.to_ascii_lowercase().ends_with(".mdl") => {
                        Some(f.clone())
                    }
                    _ => None,
                });
                if let Some(model) = model
                    && !crate::props::destruction_chain(&vfs, &model).is_empty()
                {
                    let fake = ss2_sim::Record::new(1, "SPropEntity")
                        .member("CEntity", "1", ss2_sim::RecordValue::Int(1001))
                        .member(
                            "SPropEntity",
                            "200",
                            ss2_sim::RecordValue::File(model.clone()),
                        )
                        .member(
                            "SPropEntity",
                            "en_fStretch",
                            ss2_sim::RecordValue::Float(1.0),
                        )
                        .member("SPropEntity", "50", ss2_sim::RecordValue::Ref(None))
                        .member("SPropEntity", "52", ss2_sim::RecordValue::Int(0));
                    let entry = found
                        .entry(format!("{model} (static)"))
                        .or_insert_with(|| (0, fake, Default::default()));
                    entry.0 += 1;
                    entry.2.insert(level.id.clone());
                }
                continue;
            }
            if record.class != "SPropEntity" {
                continue;
            }
            let Some(ss2_sim::RecordValue::File(model)) =
                record.find(&ss2_sim::MemberKey::named("SPropEntity", "200"))
            else {
                continue;
            };
            let Some(ss2_sim::RecordValue::Ref(None)) =
                record.find(&ss2_sim::MemberKey::named("SPropEntity", "50"))
            else {
                continue;
            };
            let entry = found
                .entry(model.clone())
                .or_insert_with(|| (0, record.clone(), Default::default()));
            entry.0 += 1;
            entry.2.insert(level.id.clone());
        }
    }
    let mut chosen: Vec<_> = found.into_iter().collect();
    if let Some(n) = asked.strip_prefix("top:") {
        chosen.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.0.cmp(&b.0)));
        chosen.truncate(n.parse().unwrap_or(10));
    } else if asked != "all" {
        chosen.retain(|(m, _)| {
            asked
                .split(',')
                .any(|a| m.to_ascii_lowercase().contains(&a.to_ascii_lowercase()))
        });
    }
    let weapons = weapons_named(&env("SS2_KILL_WEAPONS").unwrap_or_else(|| "all".into()));
    let metres: Vec<f32> = env("SS2_KILL_METRES")
        .unwrap_or_else(|| "5,30".into())
        .split(',')
        .filter_map(|m| m.parse().ok())
        .collect();
    let seconds = number("SS2_KILL_SECONDS", 20.0);
    let open = floor(Ground::Open);
    for (model, (count, record, levels)) in &chosen {
        let chain = crate::props::destruction_chain(&vfs, model.trim_end_matches(" (static)"));
        let told: Vec<String> = chain
            .iter()
            .map(|p| {
                format!(
                    "{} health {:?} body {:?}{}",
                    p.model.rsplit(['/', '\\']).next().unwrap_or(&p.model),
                    p.custom.as_ref().map(|c| c.health),
                    p.custom.as_ref().map(|c| c.body_type),
                    if p.breaks { "" } else { " (stays)" }
                )
            })
            .collect();
        eprintln!("PROP {model} x{count} in {} levels: {told:?}", levels.len());
        for (name, index, how) in &weapons {
            for &far in &metres {
                match shoot_prop(&vfs, &open, record, *index, *how, far, seconds) {
                    Some(text) => eprintln!("  {name:>20} {far:>4} m:{text}"),
                    None => eprintln!("  {name:>20} {far:>4} m: NOT MADE"),
                }
            }
        }
    }
}

/// What `SS2_KILL_WEAPONS` asks for is read by parts of the names, a weapon that has two ways to be
/// used gives both, and the hand grenade is its own.
#[test]
fn the_weapons_are_asked_for_by_parts_of_their_names() {
    let all = weapons_named("all");
    assert!(
        all.iter()
            .any(|(n, _, u)| n == "Sniper/zoomed" && matches!(u, Use::Zoomed))
    );
    assert!(all.iter().any(|(n, _, _)| n == "Cannon/charged"));
    assert!(
        all.iter()
            .any(|(_, i, u)| *i == u16::MAX && matches!(u, Use::HandGrenade))
    );
    let some = weapons_named("uzi,shotgun");
    let names: Vec<&str> = some.iter().map(|(n, _, _)| n.as_str()).collect();
    assert_eq!(names, ["AutoShotgun", "DoubleShotgun", "Uzi"]);
    assert!(weapons_named("nothing like it").is_empty());
}

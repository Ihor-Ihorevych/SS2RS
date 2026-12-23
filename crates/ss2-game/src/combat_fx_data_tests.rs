use super::*;

fn alt(weight: i64, effect: &str) -> Weighted {
    Weighted {
        weight,
        effect: effect.into(),
        scale: 1.0,
    }
}

#[test]
fn alternatives_are_picked_by_weight() {
    let list = [alt(1, "a"), alt(0, "never"), alt(3, "b")];
    let picked: Vec<&str> = (0..8)
        .filter_map(|r| pick(&list, r))
        .map(|w| w.effect.as_str())
        .collect();
    assert_eq!(picked, ["a", "b", "b", "b", "a", "b", "b", "b"]);
    assert!(pick(&[], 3).is_none());
    assert!(pick(&[alt(0, "never")], 3).is_none());
}

#[test]
fn a_flame_s_size_grows_with_the_puppet_between_the_graph_s_points() {
    let look = FlameLook {
        effect: "f.pfx".into(),
        model_effect: None,
        min_size: 0.5,
        max_size: 1.5,
        multiplier: 1.0,
        graph: vec![[0.0, 0.2], [8.0, 1.8]],
    };
    assert!((look.size(4.0, 0.5) - 1.0).abs() < 1e-6);
    assert!((look.size(4.0, 0.0) - 0.5).abs() < 1e-6);
    assert!(
        (look.size(20.0, 1.0) - 2.7).abs() < 1e-6,
        "flat past the end"
    );
    assert!(
        (look.size(-1.0, 0.5) - 0.2).abs() < 1e-6,
        "flat before the start"
    );
    let flat = FlameLook {
        graph: Vec::new(),
        ..look
    };
    assert!((flat.size(4.0, 0.5) - 1.0).abs() < 1e-6);
}

/// T09-350: a flame is as big as its puppet's box is high over the feet; how far the box goes down
/// has no part in it, and a box all under the feet or a broken one gives the smallest flame.
#[test]
fn a_flame_is_sized_by_the_top_of_the_box() {
    assert_eq!(box_top(Vec3::new(1.0, 2.5, 1.0)), 2.5);
    assert_eq!(box_top(Vec3::new(1.0, -0.5, 1.0)), 0.0);
    assert_eq!(box_top(Vec3::new(1.0, f32::NAN, 1.0)), 0.0);
}

/// T09-328: a step-up graph is a ramp from its first point to its second, and no more.
#[test]
fn a_flame_size_graph_is_read_between_its_first_two_points_only() {
    let look = FlameLook {
        effect: "f.pfx".into(),
        model_effect: None,
        min_size: 1.0,
        max_size: 1.0,
        multiplier: 2.0,
        graph: vec![[1.0, 0.5], [3.0, 1.5], [10.0, 9.0]],
    };
    assert!(
        (look.size(0.0, 0.0) - 1.0).abs() < 1e-6,
        "flat before the first point"
    );
    assert!(
        (look.size(2.0, 0.0) - 2.0).abs() < 1e-6,
        "halfway up the ramp"
    );
    assert!(
        (look.size(6.0, 0.0) - 3.0).abs() < 1e-6,
        "flat after the second, the third unread"
    );
}

/// T09-015l: the flame entity's burning sound is named by the global parameters.
#[test]
fn the_burning_sound_of_the_real_install() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let sound = flame_sound(&vfs);
    assert!(
        sound
            .as_deref()
            .is_some_and(|f| f.to_lowercase().contains("burning")),
        "{sound:?}"
    );
}

/// Data-gated census (roadmap T04-054, `--nocapture` prints it): every projectile file's trail and explosion, every
/// material's `BulletHit`, every puppet file's surface and exploding death, and the flames; every effect named reads.
#[test]
fn every_combat_effect_of_the_real_install() {
    use std::collections::{BTreeMap, BTreeSet};

    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut effects: BTreeSet<String> = BTreeSet::new();
    let name = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();

    let files = projectile_files(&vfs);
    let (mut trails, mut explosions, mut dust) = (0usize, 0usize, Vec::new());
    let mut missing: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for path in &files {
        match projectile_visual(&vfs, path) {
            Ok(v) => {
                trails += usize::from(!v.trail.is_empty());
                explosions += usize::from(!v.explosion.is_empty());
                if v.trail.is_empty() {
                    missing
                        .entry("no `Flying` event in the model's scheme".into())
                        .or_default()
                        .push(name(path));
                }
                if v.explosion.is_empty() {
                    missing
                        .entry("no `Explosion` event in the model's scheme".into())
                        .or_default()
                        .push(name(path));
                }
                if !v.surface_event.is_empty() {
                    dust.push(format!("{} -> {}", name(path), v.surface_event));
                }
                effects.extend(v.trail.iter().chain(&v.explosion).map(|w| w.effect.clone()));
            }
            Err(e) => missing
                .entry(format!("unreadable: {e}"))
                .or_default()
                .push(name(path)),
        }
    }
    println!(
        "projectile files: {}; with a trail {trails}, with an explosion {explosions}",
        files.len()
    );
    println!("surface events by bp_idEffectType: {dust:?}");
    for (why, who) in &missing {
        println!("  {why} ({}): {}", who.len(), who.join(", "));
    }

    let mut stack = vec![VfsPath::root()];
    let (mut materials, mut puppets) = (Vec::new(), Vec::new());
    while let Some(folder) = stack.pop() {
        for entry in vfs.list(&folder).unwrap() {
            let path = folder.join(&entry.name).unwrap();
            if entry.kind == EntryKind::Dir {
                stack.push(path);
            } else if path.extension() == Some("mat") {
                materials.push(path.as_str().to_string());
            } else if path.extension() == Some("ep")
                && vfs
                    .read(&path)
                    .ok()
                    .and_then(|b| EntityParams::from_bytes(&b).ok())
                    .is_some_and(|ep| nth_member(&ep.root, "SPuppetParams", 1).is_some())
            {
                puppets.push(path.as_str().to_string());
            }
        }
    }
    materials.sort();
    puppets.sort();
    let mut without = Vec::new();
    let mut bullet = 0usize;
    for path in &materials {
        let s = surface_effects(&vfs, path).unwrap();
        if s.event(BULLET_HIT_EVENT).is_empty() {
            without.push(name(path));
        } else {
            bullet += 1;
        }
        effects.extend(s.event(BULLET_HIT_EVENT).iter().map(|w| w.effect.clone()));
        effects.extend(s.event("Dust").iter().map(|w| w.effect.clone()));
    }
    println!(
        "materials: {}; with BulletHit {bullet}; without: {without:?}",
        materials.len()
    );

    let (mut surfaced, mut bursting) = (0usize, 0usize);
    let (mut no_surface, mut no_burst, mut failed) = (Vec::new(), Vec::new(), Vec::new());
    for path in &puppets {
        let explodes = crate::enemy_attacks::resolve_death(&vfs, path).is_some();
        match puppet_effects(&vfs, path) {
            Ok(p) => {
                match &p.surface {
                    Some(m) => {
                        surfaced += 1;
                        let s = surface_effects(&vfs, m).unwrap();
                        effects.extend(s.event(BULLET_HIT_EVENT).iter().map(|w| w.effect.clone()));
                    }
                    None => no_surface.push(name(path)),
                }
                if explodes {
                    if p.death.is_empty() {
                        no_burst.push(name(path));
                    } else {
                        bursting += 1;
                        effects.extend(
                            p.death
                                .iter()
                                .flat_map(|d| &d.alternatives)
                                .map(|w| w.effect.clone()),
                        );
                    }
                }
            }
            Err(e) => failed.push(format!("{}: {e}", name(path))),
        }
    }
    println!(
        "puppet files: {}; with a surface material {surfaced}; exploding with a particle burst {bursting}",
        puppets.len()
    );
    println!("  no surface material: {no_surface:?}");
    // T04-057: a hull whose shape or part (not the template) names the material has it (the big spider); the rest
    // name none anywhere, so the original spawns nothing for a hit on them either.
    assert!(
        no_surface.len() <= 24 && !no_surface.iter().any(|n| n == "spider_big.ep"),
        "{no_surface:?}"
    );
    println!("  exploding without particle effect: {no_burst:?}");
    println!("  unresolved: {failed:?}");

    let flame = flame_look(&vfs).unwrap();
    println!("flames: {flame:?}");
    effects.insert(flame.effect.clone());
    effects.extend(flame.model_effect.clone());

    let (mut read_ok, mut unread) = (0usize, Vec::new());
    for e in &effects {
        match read(&vfs, e)
            .and_then(|b| ss2_format_fx::pfx::Effect::from_bytes(&b).map_err(|err| err.to_string()))
        {
            Ok(_) => read_ok += 1,
            Err(err) => unread.push(format!("{e}: {err}")),
        }
    }
    println!(
        "effect files named: {}; read {read_ok}; unread: {unread:?}",
        effects.len()
    );

    assert!(files.len() >= 90, "{}", files.len());
    assert!(trails >= 60 && explosions >= 60);
    assert!(bullet >= 33);
    assert!(bursting >= 60, "{bursting}");
    // Every projectile file a puppet's file names is among the listed ones, so an enemy's shot is drawn.
    let listed: BTreeSet<crate::combat_fx::ProjectileSource> = files
        .iter()
        .map(|f| crate::combat_fx::ProjectileSource::of(f))
        .collect();
    let mut named = 0usize;
    for path in &puppets {
        let ep = EntityParams::from_bytes(&read(&vfs, path).unwrap()).unwrap();
        for file in ep.root.referenced_files() {
            if file.to_ascii_lowercase().contains("/genericprojectiles/") {
                named += 1;
                assert!(
                    listed.contains(&crate::combat_fx::ProjectileSource::of(file)),
                    "{path}: {file}"
                );
            }
        }
    }
    println!("projectile references of the puppet files: {named}, all listed");
    // The rocket, spelled as the weapon file has it, is among them.
    let rocket = crate::projectile_data::load_projectile_for_weapon(&vfs, 6, false).unwrap();
    assert!(
        files
            .iter()
            .any(|f| crate::combat_fx::ProjectileSource::of(f) == rocket.source),
        "the rocket's file is listed"
    );
}

/// The retail files (data-gated): puppets read their own step splash size; a file that is not there gets 1.
#[test]
fn a_puppet_s_step_stretch_is_read_and_defaults_to_one() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let grunt = "Content/SeriousSam2/Databases/Puppets/Enemies/SciFi_Grunt.ep";
    let stretch = puppet_step_stretch(&vfs, grunt);
    assert!(stretch.is_finite() && stretch > 0.0, "{stretch}");
    assert_eq!(puppet_step_stretch(&vfs, "nothing/there.ep"), 1.0);
}

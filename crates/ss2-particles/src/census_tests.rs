//! Data-gated: a census of the retail `.pfx` files by the features the simulation handles (or not), printed with
//! `cargo test -p ss2-particles census -- --nocapture`. Every file is also run for two seconds to show the simulation
//! takes all of them.

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_format_fx::pfx::{Effect, ParticleKind};
use ss2_vfs::{EntryKind, Vfs, VfsPath};

use crate::sim::{Owner, Placement};
use crate::system::{ParticleSystem, SystemConfig};

fn install_files(dir: &std::path::Path, ext: &str) -> Vec<(String, Vec<u8>)> {
    let vfs = ss2_vfs::mount_install(dir).unwrap();
    let mut stack = vec![VfsPath::root()];
    let mut out = Vec::new();
    while let Some(d) = stack.pop() {
        for e in vfs.list(&d).unwrap() {
            let path = d.join(&e.name).unwrap();
            if e.kind == EntryKind::Dir {
                stack.push(path);
            } else if path.extension() == Some(ext) {
                out.push((path.as_str().to_string(), vfs.read(&path).unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[derive(Default)]
struct Tally(BTreeMap<String, usize>);

impl Tally {
    fn add(&mut self, key: impl Into<String>) {
        *self.0.entry(key.into()).or_default() += 1;
    }
}

#[test]
fn census_of_the_retail_particle_effects() {
    let dir = ss2_testkit::require_game_data!();
    let files = install_files(&dir, "pfx");
    let mut t = Tally::default();
    let mut effects = Vec::new();
    for (path, bytes) in &files {
        let fx = Effect::from_bytes(bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
        t.add(format!("effect life type {}", fx.life_type));
        if fx
            .placement
            .offset
            .iter()
            .chain(&fx.placement.velocity)
            .any(|h| h.graph.is_some() || h.value != 0.0)
        {
            t.add("effect relative placement moves");
        }
        if fx.stretch_over_life.graph.is_some() || fx.stretch_over_distance.graph.is_some() {
            t.add("effect stretch graph");
        }
        for p in &fx.particle_effects {
            match &p.kind {
                ParticleKind::Machine(m) => {
                    t.add("pe machine");
                    t.add(format!("pe shape {}", m.particle_shape));
                    if m.particle_shape == 3 && m.member_6 {
                        t.add("pe trail joined to the emitter");
                    }
                    if m.collision.enabled {
                        t.add("pe collision (NOT simulated)");
                    }
                    if m.life.member_14 != 0.0 {
                        t.add("pe colour cycles");
                    }
                    if m.life.gradient_1.keys.len() > 1 {
                        t.add("pe colour gradient (>1 key)");
                    }
                    if m.life.gradient_3.keys.len() > 1 {
                        t.add("pe alpha gradient (>1 key)");
                    }
                    let w = &m.life.weight;
                    if w.min.value != 0.0
                        || w.max.value != 0.0
                        || w.min.graph.is_some()
                        || w.max.graph.is_some()
                    {
                        t.add("pe gravity (weight)");
                    }
                    if m.life.velocity_damping.value != 0.0
                        || m.life.velocity_damping.graph.is_some()
                    {
                        t.add("pe damping");
                    }
                    if m.life.rising.value != 0.0 || m.life.rising.graph.is_some() {
                        t.add("pe rising");
                    }
                    if m.emission.spin.min.value != 0.0 || m.emission.spin.max.value != 0.0 {
                        t.add("pe spin");
                    }
                    if m.emission.member_20 {
                        t.add("pe random start rotation");
                    }
                    for (name, h) in [
                        ("h", &m.life.h_modifier),
                        ("p", &m.life.p_modifier),
                        ("b", &m.life.b_modifier),
                    ] {
                        if h.value != 0.0 || h.graph.is_some() {
                            t.add(format!("pe turn rate {name}"));
                        }
                    }
                    if m.life.size_multiplier.graph.is_some() {
                        t.add("pe size graph");
                    }
                    if m.emission.emitting_freq.graph.is_some() {
                        t.add("pe emission rate graph");
                    }
                    t.add(format!(
                        "pe launch override {}",
                        m.emission.emitter.launch_dir_override
                    ));
                    let shape = match m.emission.emitter.shape {
                        ss2_format_fx::pfx::EmitterShape::Sphere { .. } => "sphere",
                        ss2_format_fx::pfx::EmitterShape::Box { .. } => "box",
                        ss2_format_fx::pfx::EmitterShape::Cylinder { .. } => "cylinder",
                    };
                    t.add(format!("pe emitter {shape}"));
                }
                ParticleKind::Clouds(_) => t.add("pe clouds (NOT simulated)"),
                ParticleKind::Atomic(_) => t.add("pe atomic (NOT simulated)"),
            }
            t.add(format!("pe orientation {}", p.orientation));
            t.add(format!("pe render order {}", p.rendering.render_order));
            t.add(format!("pe blend {}", p.rendering.blend));
            t.add(format!("pe distance flags {}", p.distance_flags));
            if p.texture.columns * p.texture.rows > 1 {
                t.add(if p.texture.animation_rate != 0.0 {
                    "pe atlas animated"
                } else {
                    "pe atlas still"
                });
            }
            if p.member_8 != 0.0 {
                t.add("pe start delay");
            }
            if p.member_9 {
                t.add("pe inherits owner velocity");
            }
            if !p.member_2 {
                t.add("pe disabled");
            }
        }
        effects.push(Arc::new(fx));
    }
    for (k, v) in &t.0 {
        eprintln!("{v:6}  {k}");
    }
    assert_eq!(effects.len(), 604);
    // Every effect runs: two seconds each in one system, from 10 m.
    let mut sys = ParticleSystem::new(SystemConfig {
        budget: 2_000_000,
        per_emitter_cap: 4_096,
    });
    for (i, fx) in effects.iter().enumerate() {
        let owner = Owner {
            placement: Placement::at(Vec3::new(i as f32 * 0.01, 0.0, -10.0)),
            ..Owner::default()
        };
        sys.spawn(fx.clone(), owner, 1.0, i as u64, true, false);
    }
    let started = std::time::Instant::now();
    let mut peak = 0;
    for _ in 0..120 {
        let s = sys.update(1.0 / 60.0, Vec3::ZERO);
        peak = peak.max(s.live);
    }
    eprintln!(
        "all 604 effects for 2 s: peak {peak} particles, {:.1} ms (debug build)",
        started.elapsed().as_secs_f64() * 1e3
    );
    assert!(peak > 0);
}

#[test]
#[ignore = "a dump for looking at one effect"]
fn dump_one_effect() {
    let dir = ss2_testkit::require_game_data!();
    let want = std::env::var("SS2_PFX")
        .unwrap_or_default()
        .to_ascii_lowercase();
    for (path, bytes) in install_files(&dir, "pfx") {
        if path.to_ascii_lowercase().contains(&want) {
            let fx = Effect::from_bytes(&bytes).unwrap();
            eprintln!("{path}: {fx:#?}");
        }
    }
}

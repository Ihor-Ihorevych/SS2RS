//! Data-gated (skips without `SS2_DATA_DIR`): roadmap T09-113 — over every puppet parameter file,
//! how many blasts have their attachment placed on the model's rig, how many of the graphs of the
//! shot's aim read, and how many processes force a mover, against the counts of
//! `docs/re/puppet-attacks.md` section 1.

use std::collections::{BTreeMap, BTreeSet};

use ss2_format_ep::{EntityParams, ParamObject, ParamValue};
use ss2_format_mdl::Model;
use ss2_game::aim::AimGraph;
use ss2_game::model_attach::AttachmentRig;
use ss2_game::model_clips::puppet_model;
use ss2_vfs::{EntryKind, Vfs, VfsPath};

fn ep_files(vfs: &dyn Vfs, dir: &str, out: &mut BTreeSet<String>) {
    let Ok(entries) = vfs.list(&VfsPath::new(dir).unwrap()) else {
        return;
    };
    for e in entries {
        let path = format!("{dir}/{}", e.name);
        match e.kind {
            EntryKind::Dir => ep_files(vfs, &path, out),
            EntryKind::File if e.name.ends_with(".ep") => {
                out.insert(path);
            }
            EntryKind::File => {}
        }
    }
}

fn objects<'a>(v: &'a ParamValue, out: &mut Vec<&'a ParamObject>) {
    match v {
        ParamValue::Object(o) => {
            out.push(o);
            for m in &o.members {
                objects(&m.value, out);
            }
        }
        ParamValue::List(l) => l.iter().for_each(|x| objects(x, out)),
        _ => {}
    }
}

#[test]
fn the_attachments_graphs_and_forced_movers_of_every_blast_resolve() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut files = BTreeSet::new();
    ep_files(&vfs, "content/seriousSam2/databases/puppets", &mut files);

    let mut graphs: BTreeMap<&str, (usize, usize)> = BTreeMap::new(); // set, read
    let (mut shoot_placed, mut shoot_total) = (0usize, 0usize);
    let (mut melee_placed, mut melee_total) = (0usize, 0usize);
    let mut forced: BTreeMap<String, usize> = BTreeMap::new();
    let mut processes = 0usize;
    let mut misses: BTreeSet<String> = BTreeSet::new();
    for f in &files {
        let Ok(bytes) = vfs.read(&VfsPath::new(f).unwrap()) else {
            continue;
        };
        let Ok(ep) = EntityParams::from_bytes(&bytes) else {
            continue;
        };
        let rig = puppet_model(&vfs, f)
            .and_then(|m| vfs.read(&VfsPath::new(&m.path).ok()?).ok())
            .and_then(|b| Model::from_bytes(&b).ok())
            .map(|m| AttachmentRig::from_model(&vfs, &m));
        let name = f.rsplit('/').next().unwrap();
        let mut all = Vec::new();
        for m in &ep.root.members {
            objects(&m.value, &mut all);
        }
        for o in all {
            match o.class.as_str() {
                "CSingleBlast" => {
                    shoot_total += 1;
                    let a = match o.find("sb_idBarellAttachment") {
                        Some(ParamValue::Ident(a)) if !a.is_empty() && a != "empty" => a.as_str(),
                        _ => "Barrel01",
                    };
                    if rig.as_ref().is_some_and(|r| r.has(a)) {
                        shoot_placed += 1;
                    } else {
                        misses.insert(format!("{name} shoot {a}"));
                    }
                    for key in [
                        "sb_pgrPitchOverDistance",
                        "sb_pgrScateringOverConsecutiveShoots",
                        "sb_pgrPredictionOverConsecutiveShoots",
                        "sb_pgrUDMissOverConsecutiveShoots",
                        "sb_pgrLRMissOverConsecutiveShoots",
                    ] {
                        if let Some(ParamValue::Object(g)) = o.find(key) {
                            let e = graphs.entry(key).or_default();
                            e.0 += 1;
                            e.1 += usize::from(AimGraph::from_object(g).is_some());
                        }
                    }
                }
                "CMeleeBlast" => {
                    melee_total += 1;
                    if let Some(ParamValue::Ident(a)) = o.find("mb_idAttachment")
                        && !a.is_empty()
                        && rig.as_ref().is_some_and(|r| r.has(a))
                    {
                        melee_placed += 1;
                    } else {
                        misses.insert(format!("{name} melee"));
                    }
                }
                "CShootingProcess" => {
                    processes += 1;
                    if let Some(ParamValue::Object(m)) = o.find("sp_pmcCharacterMover") {
                        *forced.entry(m.class.clone()).or_default() += 1;
                    }
                }
                _ => {}
            }
        }
    }
    println!(
        "shoot blasts with their attachment on the rig: {shoot_placed}/{shoot_total}; melee blasts: {melee_placed}/{melee_total}"
    );
    for (k, (set, read)) in &graphs {
        println!("{k}: {read} of {set} read");
    }
    println!("{processes} shooting processes, forced movers {forced:?}");
    for m in misses.iter().take(60) {
        println!("  no attachment: {m}");
    }
    assert!(shoot_total >= 160, "{shoot_total} blasts");
    assert!(
        shoot_placed * 10 >= shoot_total * 8,
        "most blasts' attachments are placed"
    );
    assert!(
        melee_placed * 2 >= melee_total,
        "half the melee blasts at least"
    );
    for (k, (set, read)) in &graphs {
        assert_eq!(set, read, "every {k} graph reads");
    }
    assert_eq!(graphs["sb_pgrPitchOverDistance"].0, 36, "spec section 1");
    assert_eq!(graphs["sb_pgrUDMissOverConsecutiveShoots"].0, 17);
    assert!(!graphs.contains_key("sb_pgrLRMissOverConsecutiveShoots"));
    assert_eq!(
        forced.values().sum::<usize>(),
        17,
        "sp_pmcCharacterMover in 17"
    );
}

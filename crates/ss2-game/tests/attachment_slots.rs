//! Data-gated (skips without `SS2_DATA_DIR`): roadmap T04-059 — every attachment slot of every retail model sits on
//! the bone it names, in both places that use slots: the gameplay's `AttachmentRig` (shot and melee origins) and the
//! level loader's drawn attachments (held models). "Before" is the rule both followed until then, the stored number
//! read as a bone id (and, in the rig, no `.rsc` skeleton).

use std::collections::{BTreeMap, BTreeSet};

use ss2_format_mdl::{Model, SkeletonSource, SlotParent};
use ss2_format_skl::Skeleton;
use ss2_game::model_attach::AttachmentRig;
use ss2_vfs::{EntryKind, Vfs, VfsPath};
use ss2_world::load::{LoadOptions, load_standalone_model};

fn mdl_files(vfs: &dyn Vfs, dir: &str, out: &mut Vec<String>) {
    let Ok(entries) = vfs.list(&VfsPath::new(dir).unwrap()) else {
        return;
    };
    for e in entries {
        let path = format!("{dir}/{}", e.name);
        match e.kind {
            EntryKind::Dir => mdl_files(vfs, &path, out),
            EntryKind::File if e.name.to_ascii_lowercase().ends_with(".mdl") => out.push(path),
            EntryKind::File => {}
        }
    }
}

/// The skeleton of `model` and where it is kept.
fn skeleton(vfs: &dyn Vfs, model: &Model) -> (&'static str, Option<Skeleton>) {
    match &model.skeleton {
        SkeletonSource::Embedded(s) => ("embedded", Some(s.clone())),
        SkeletonSource::External(path) => {
            let kind = if path.to_ascii_lowercase().ends_with(".skl") {
                ".skl"
            } else {
                ".rsc"
            };
            let read = vfs
                .read(&VfsPath::new(path).unwrap())
                .and_then(|b| Skeleton::parse(&b));
            (kind, Some(read.unwrap_or_else(|e| panic!("{path}: {e}"))))
        }
        _ => ("none", None),
    }
}

#[derive(Default)]
struct Count {
    slots: usize,
    on_bone: usize,
    origin: usize,
    missing: usize,
    /// Of `on_bone`: where the old rule put the slot on that same bone.
    before_right: usize,
}

#[test]
fn every_attachment_slot_of_every_model_sits_on_the_bone_it_names() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut files = Vec::new();
    mdl_files(&vfs, "content", &mut files);

    let mut kinds: BTreeMap<&str, Count> = BTreeMap::new();
    let mut exceptions = Vec::new();
    let mut models = 0;
    let mut wrong_models = BTreeSet::new();
    // The loader's drawn attachments of animated models: (right before, all after), and the filled, shown ones that
    // move.
    let (mut drawn_before, mut drawn_after, mut animated) = (0, 0, 0);
    let mut moved = Vec::new();
    for f in &files {
        let path = VfsPath::new(f).unwrap();
        let Ok(model) = vfs.read(&path).and_then(|b| Model::from_bytes(&b)) else {
            continue;
        };
        if model.children.is_empty() {
            continue;
        }
        models += 1;
        let (kind, skeleton) = skeleton(&vfs, &model);
        let bones: Vec<(u32, &str)> = skeleton
            .as_ref()
            .and_then(|s| s.lods().first())
            .map(|l| l.bones().iter().map(|b| (b.id, b.name.as_str())).collect())
            .unwrap_or_default();
        let short = f.trim_start_matches("content/serioussam2/models/");
        let count = kinds.entry(kind).or_default();
        let mut expected = Vec::new();
        let mut on_bones = Vec::new();
        for child in &model.children {
            count.slots += 1;
            let by_id = bones.iter().find(|b| b.0 == child.parent_bone).map(|b| b.1);
            match child.parent_among(bones.iter().map(|b| b.1)) {
                SlotParent::Bone(i) => {
                    assert_eq!(bones[i].1, child.parent_name, "{f}: {}", child.name);
                    count.on_bone += 1;
                    if by_id == Some(bones[i].1) && kind != ".rsc" {
                        count.before_right += 1;
                    } else {
                        wrong_models.insert(f.clone());
                    }
                    expected.push((child.name.as_str(), Some(child.parent_name.as_str())));
                    on_bones.push((child, by_id));
                }
                SlotParent::Origin => {
                    count.origin += 1;
                    expected.push((child.name.as_str(), None));
                    exceptions.push(format!("origin  {short} `{}` (names no bone)", child.name));
                }
                SlotParent::Missing => {
                    count.missing += 1;
                    exceptions.push(format!(
                        "missing {short} `{}` names `{}`, {kind} skeleton ({} bones)",
                        child.name,
                        child.parent_name,
                        bones.len()
                    ));
                }
            }
        }
        // The gameplay's rig: exactly those slots, each on the named bone.
        let rig = AttachmentRig::from_model(&vfs, &model);
        assert_eq!(rig.slot_bones().collect::<Vec<_>>(), expected, "{f}");

        // The loader's attachments of an animated model: every slot on a bone, on that bone.
        let options = LoadOptions {
            max_texture_size: 4,
            ..LoadOptions::default()
        };
        let Some(skinned) = load_standalone_model(&vfs, &path, &options)
            .ok()
            .and_then(|m| m.skinned)
        else {
            continue;
        };
        animated += 1;
        assert_eq!(skinned.attachments.len(), on_bones.len(), "{f}");
        for (attachment, (child, by_id)) in skinned.attachments.iter().zip(&on_bones) {
            let bone = skinned.skeleton.bone_name(attachment.bone);
            assert_eq!(
                bone,
                Some(child.parent_name.as_str()),
                "{f}: {}",
                child.name
            );
            drawn_after += 1;
            if *by_id == bone {
                drawn_before += 1;
            } else if attachment.model.is_some() && !attachment.hidden {
                moved.push(format!(
                    "{short} `{}`: {} -> {}",
                    child.name,
                    by_id.unwrap_or("(not drawn)"),
                    child.parent_name
                ));
            }
        }
    }

    let mut total = Count::default();
    println!(
        "{} models read, {models} with attachment slots",
        files.len()
    );
    println!("skeleton   slots  on the named bone (before)  origin  missing");
    for (kind, c) in &kinds {
        println!(
            "{kind:9} {:6} {:12} ({:4})        {:6} {:8}",
            c.slots, c.on_bone, c.before_right, c.origin, c.missing
        );
        total.slots += c.slots;
        total.on_bone += c.on_bone;
        total.before_right += c.before_right;
        total.origin += c.origin;
        total.missing += c.missing;
    }
    println!(
        "gameplay rig: {} of {} slots with a bone on it before, {} after; {} models had a wrong slot",
        total.before_right,
        total.on_bone,
        total.on_bone,
        wrong_models.len()
    );
    println!(
        "drawn attachments of {animated} animated models: {drawn_before} on the named bone before, {drawn_after} after"
    );
    println!("shown held models that move ({}):", moved.len());
    for m in &moved {
        println!("  {m}");
    }
    println!("exceptions ({}):", exceptions.len());
    for e in &exceptions {
        println!("  {e}");
    }

    assert_eq!((models, total.slots), (251, 1028), "mdl.md's census");
    assert_eq!((total.on_bone, total.origin, total.missing), (1007, 14, 7));
    let skl = &kinds[".skl"];
    assert_eq!((skl.on_bone, skl.before_right), (179, 9));
    // The slots whose named bone is not there: the boss ZumZum's three and a moving wall's four effects.
    assert!(
        exceptions
            .iter()
            .filter(|e| e.starts_with("missing"))
            .all(|e| e.contains("boss_zumzum.mdl") || e.contains("movingwall_01.mdl"))
    );
}

/// T04-061: what fills a slot is stretched by it, and so are the places of the held model's own slots. The bride
/// holds a zap gun 2.5 times as large: her shots leave from that much further along it, and the gun is drawn so.
#[test]
fn a_slot_s_stretch_reaches_the_held_model_and_its_slots() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let models = "content/serioussam2/models";
    let model = |path: &str| {
        let path = VfsPath::new(&format!("{models}/{path}")).unwrap();
        Model::from_bytes(&vfs.read(&path).unwrap()).unwrap()
    };

    let bride = AttachmentRig::from_model(&vfs, &model("enemies/scifisoldier/sfsoldier_bride.mdl"));
    let gun = AttachmentRig::from_model(&vfs, &model("weapons/zapgun/zapgun_tp.mdl"));
    let at = |rig: &AttachmentRig, name: &str| rig.place_at_rest(name).unwrap().position;
    let drawn = at(&bride, "Barrel01").distance(at(&bride, "Rifle"));
    let in_the_file = at(&gun, "Barrel01").length();
    assert!(
        (drawn - 2.5 * in_the_file).abs() < 1e-3,
        "{drawn} vs {in_the_file}"
    );

    let path = VfsPath::new(&format!(
        "{models}/enemies/scifisoldier/sfsoldier_bride.mdl"
    ))
    .unwrap();
    let built = load_standalone_model(&vfs, &path, &LoadOptions::default()).unwrap();
    let rifle = built
        .skinned
        .unwrap()
        .attachments
        .into_iter()
        .find(|a| a.name == "Rifle")
        .unwrap();
    assert_eq!(rifle.stretch.to_array(), [2.5; 3]);

    // A weapon pickup is its held model made larger by the wrapper's slot: five times for the Uzi.
    let wrapper = model("weapons/uzi/uzi_item.mdl");
    let child = wrapper.children.iter().find(|c| !c.hidden).unwrap();
    let place = ss2_game::model_attach::slot_at_rest(&vfs, &wrapper, child).unwrap();
    assert!(
        (place.x_axis.truncate().length() - 5.0).abs() < 1e-3,
        "{place}"
    );
}

//! The muzzle on a made-up view model (no game files, no device), and the census of the retail weapons' shots (data
//! gated; `--nocapture` prints it).

use std::sync::Arc;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_format_fx::pfx::Effect;
use ss2_format_mdl::SlotParent;

use super::*;
use crate::combat_particles::tests::effect;

/// A view model whose slots sit where the test puts them.
struct Fake {
    shots: WeaponShots,
    at: Vec3,
}

impl ViewModelSlots for Fake {
    fn shots(&self) -> &WeaponShots {
        &self.shots
    }

    fn slot_matrix(&self, slot: &ShotSlot, _time: f32) -> Option<Mat4> {
        Some(Mat4::from_translation(self.at + slot.child.translation))
    }
}

fn slot(name: &str, flare: bool) -> ShotSlot {
    ShotSlot {
        child: AttachmentChild {
            name: name.into(),
            parent_bone: 1,
            parent_name: "Body".into(),
            rotation: Quat::IDENTITY,
            translation: Vec3::new(0.0, 0.1, -0.5),
            scale: Vec3::new(2.0, 2.0, 0.5),
            model: AttachedModel::None,
            hidden: true,
        },
        flare: flare.then(|| {
            let corner = |x: f32, y: f32| Corner {
                position: Vec3::new(x, y, -1.0),
                uv: [0.5, 0.5],
            };
            Flare {
                blend: ParticleBlend::Additive,
                color: [10, 20, 30, 255],
                texture: None,
                corners: vec![corner(0.1, 0.0), corner(-0.1, 0.0), corner(0.0, 0.1)],
            }
        }),
    }
}

/// A flash and an attached smoke at the shot, and a smoke left behind a tenth of a second later.
fn fake() -> Fake {
    // 40 particles a second for 0.2 s, each living 0.2 s.
    let smoke: Arc<Effect> = Arc::new(effect(0, 0.2, 40.0, 0.2));
    let mut effects = EffectFiles::new();
    effects.insert("smoke.pfx".into(), Some(smoke));
    let action = |attached| ShotAction::Effect {
        path: "Smoke.pfx".into(),
        attached,
    };
    Fake {
        shots: WeaponShots {
            slots: vec![slot("Muzzle", true), slot("Barrel01", false)],
            events: vec![
                ShotEvent {
                    delay: 0.0,
                    slot: 0,
                    action: ShotAction::Flash,
                },
                ShotEvent {
                    delay: 0.0,
                    slot: 1,
                    action: action(true),
                },
                ShotEvent {
                    delay: 0.1,
                    slot: 0,
                    action: action(false),
                },
            ],
            effects,
            missing: Vec::new(),
            barrel: None,
            beam: None,
            pictures: Arc::default(),
        },
        at: Vec3::ZERO,
    }
}

#[test]
fn a_flash_lasts_one_frame_and_the_effects_play_when_their_event_is_due() {
    let mut model = fake();
    let mut muzzle = Muzzle::default();
    muzzle.update(&model, 1.0, None);
    assert!(muzzle.flashes().is_empty() && muzzle.effect_count() == 0);
    muzzle.fired(&model, 1.0);
    muzzle.update(&model, 1.0, None);
    assert_eq!(muzzle.flashes().len(), 1);
    assert_eq!(muzzle.effect_count(), 1, "the later one waits");
    // The flare is the slot's: turned about its own length, stretched, in the slot's place.
    let flares = muzzle.flares(&model, 1.0);
    assert_eq!(flares.len(), 1);
    assert_eq!(flares[0].vertices.len(), 3);
    assert_eq!(flares[0].blend, ParticleBlend::Additive);
    for v in &flares[0].vertices {
        assert_eq!(v.color, [10, 20, 30, 255]);
        // Stretched by (2, 2, 0.5) about the slot at (0, 0.1, -0.5): all 0.5 further ahead, 0.2 off its axis.
        assert!((v.position[2] + 1.0).abs() < 1e-5, "{:?}", v.position);
        let off = Vec3::new(v.position[0], v.position[1] - 0.1, 0.0).length();
        assert!((off - 0.2).abs() < 1e-5, "{off}");
    }
    muzzle.update(&model, 1.016, None);
    assert!(muzzle.flashes().is_empty(), "one frame");
    muzzle.update(&model, 1.11, None);
    assert_eq!(muzzle.effect_count(), 2);
    // The attached smoke follows its slot; the other stays where it started.
    model.at = Vec3::new(3.0, 0.0, 0.0);
    muzzle.update(&model, 1.15, None);
    muzzle.update(&model, 1.17, None);
    muzzle
        .system
        .build_frame(&Camera::default(), &mut muzzle.quads);
    let xs: Vec<f32> = muzzle
        .quads
        .vertices
        .iter()
        .map(|v| v.position[0])
        .collect();
    assert!(
        xs.iter().any(|x| *x > 2.0),
        "new particles at the slot's new place"
    );
    assert!(xs.iter().any(|x| *x < 1.0), "old ones where they were");
    let mut t = 1.17;
    while t < 2.5 {
        t += 0.016;
        muzzle.update(&model, t, None);
    }
    assert_eq!((muzzle.effect_count(), muzzle.system.len()), (0, 0));
}

#[test]
fn another_weapon_forgets_the_shot_and_rapid_fire_stays_bounded() {
    let model = fake();
    let mut muzzle = Muzzle::default();
    muzzle.fired(&model, 0.0);
    muzzle.clear();
    muzzle.update(&model, 1.0, None);
    assert!(muzzle.flashes().is_empty() && muzzle.effect_count() == 0);
    for i in 0..400 {
        let t = 2.0 + i as f32 * 0.005;
        muzzle.fired(&model, t);
        muzzle.update(&model, t, None);
        assert_eq!(muzzle.flashes().len(), 1, "one flare however many shots");
        assert!(muzzle.effect_count() <= MAX_EFFECTS);
        assert!(muzzle.system.live_particles() <= BUDGET);
    }
}

/// Data-gated census (roadmap T04-050): what each weapon's `Fire` animation shows at the muzzle.
#[test]
fn the_shots_of_the_retail_weapons() {
    use ss2_format_ep::{EntityParams, ParamValue};
    use ss2_game::weapon_data::{nth_member, player_weapon_indices, weapon_paths};
    use ss2_world::load::{LoadOptions, load_standalone_model};

    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut flashing = Vec::new();
    let mut quiet = Vec::new();
    for index in player_weapon_indices() {
        let (params, _) = weapon_paths(index).unwrap();
        let ep = EntityParams::from_bytes(&vfs.read(&params).unwrap()).unwrap();
        let Some(path) = nth_member(&ep.root, "SBaseWeaponParams", 0).and_then(ParamValue::as_file)
        else {
            println!("weapon {index}: no first-person model");
            continue;
        };
        let built =
            load_standalone_model(&vfs, &VfsPath::new(path).unwrap(), &LoadOptions::default())
                .unwrap();
        let Some(skinned) = built.skinned else {
            println!("weapon {index} {path}: no animated build");
            continue;
        };
        // The animation the view model plays on a shot.
        let Some(fire) = skinned
            .animations
            .iter()
            .find(|a| a.name.to_ascii_lowercase().starts_with("fire"))
        else {
            println!("weapon {index} {}: no Fire animation", name_of(path));
            quiet.push(index);
            continue;
        };
        let shots = weapon_shots(&vfs, path, &fire.name, false).unwrap();
        let slots: Vec<String> = shots
            .slots
            .iter()
            .map(|s| {
                format!(
                    "{}{}",
                    s.child.name,
                    if s.flare.is_some() { " (flare)" } else { "" }
                )
            })
            .collect();
        let events: Vec<String> = shots
            .events
            .iter()
            .map(|e| match &e.action {
                ShotAction::Flash => format!("flash at {:.3} s", e.delay),
                ShotAction::Effect { path, .. } => format!("{} at {:.3} s", name_of(path), e.delay),
                ShotAction::Casing(_) => format!("casings at {:.3} s", e.delay),
            })
            .collect();
        println!(
            "weapon {index} {} `{}`: slots {slots:?}; {events:?}; missing {:?}",
            name_of(path),
            fire.name,
            shots.missing
        );
        assert!(shots.missing.is_empty(), "{path}: {:?}", shots.missing);
        for slot in &shots.slots {
            if let Some(flare) = &slot.flare {
                println!(
                    "    flare in {}: {} triangles, {:?}, colour {:?}, texture {:?}, stretch {}",
                    slot.child.name,
                    flare.corners.len() / 3,
                    flare.blend,
                    flare.color,
                    flare.texture.as_deref().map(name_of),
                    slot.child.scale
                );
                assert_eq!(flare.blend, ParticleBlend::Additive, "{path}");
                assert!(flare.texture.is_some(), "{path}");
            }
            let bones = (0..skinned.skeleton.bones().len())
                .map(|i| skinned.skeleton.bone_name(i).unwrap_or_default());
            let parent = slot.child.parent_among(bones);
            println!(
                "    slot {} on bone `{}`: {parent:?}",
                slot.child.name, slot.child.parent_name
            );
            // Only the cannon's muzzle names none; every other names a bone that is there.
            assert_ne!(parent, SlotParent::Missing, "{path}: {}", slot.child.name);
        }
        if shots.flashes() {
            flashing.push(index);
        } else {
            quiet.push(index);
        }
    }
    println!("weapons with a flash: {flashing:?}; without: {quiet:?}");
    // The Colt, both shotguns, the Uzi, the minigun and the sniper rifle among them.
    for index in [12, 2, 3, 4, 5, 13] {
        assert!(flashing.contains(&index), "weapon {index}");
    }
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Data-gated: at the shot every flashing weapon's muzzle is ahead of the eye, below it and near the middle of the
/// view: where a gun's mouth is (by the bone ids the model stores, the minigun's would be behind the eye).
#[test]
fn every_retail_muzzle_is_in_front_of_the_eye() {
    use ss2_game::player_view::PlayerView;
    use ss2_game::weapon_data::player_weapon_indices;

    let _gpu = crate::test_frames::gpu_guard();
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut renderer = match ss2_render::Renderer::new_offscreen((16, 16)) {
        Ok(r) => r,
        Err(ss2_render::RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let mut seen = 0;
    for index in player_weapon_indices() {
        let Some(mut model) = crate::viewmodel::load_weapon_viewmodel(&mut renderer, &vfs, index)
        else {
            continue;
        };
        if !model.shots().flashes() {
            continue;
        }
        model.note_fired(1.0, 0.0);
        let posed = crate::viewmodel::Posed {
            model: &model,
            view: PlayerView::new(),
        };
        for slot in &posed.shots().slots {
            if slot.flare.is_none() {
                continue;
            }
            let at = posed
                .slot_matrix(slot, 1.001)
                .unwrap()
                .transform_point3(Vec3::ZERO);
            println!("weapon {index}: muzzle at {at}");
            assert!(
                at.z < -0.3 && at.z > -4.0 && at.x.abs() < 0.8 && at.y < 0.3 && at.y > -0.8,
                "weapon {index}: {at}"
            );
        }
        seen += 1;
    }
    assert_eq!(seen, 8);
}

/// T09-192: the Colt's and the rocket launcher's view models have the slot a projectile leaves from.
#[test]
fn the_view_models_of_the_colt_and_the_rocket_launcher_have_a_barrel() {
    use ss2_format_ep::{EntityParams, ParamValue};
    use ss2_game::weapon_data::{nth_member, weapon_paths};

    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    for index in [12u16, 6] {
        let (params, _) = weapon_paths(index).unwrap();
        let ep = EntityParams::from_bytes(&vfs.read(&params).unwrap()).unwrap();
        let path = nth_member(&ep.root, "SBaseWeaponParams", 0)
            .and_then(ParamValue::as_file)
            .unwrap();
        let shots = weapon_shots(&vfs, path, "Fire", false).unwrap();
        assert!(shots.barrel.is_some(), "weapon {index} has no barrel slot");
    }
}

#[test]
fn a_shots_casings_are_thrown_once_and_not_drawn_in_the_view() {
    let mut casing = effect(0, 0.2, 200.0, 1.5);
    casing.particle_effects[0].texture.texture =
        Some("Content/SeriousSam2/Textures/Effects/Bullets/UziBullets.tex".into());
    let mut both = casing.clone();
    both.particle_effects
        .push(effect(0, 0.2, 40.0, 0.2).particle_effects.remove(0));
    let (casings, rest) = split_casings(&both);
    assert_eq!(casings.as_ref(), Some(&casing));
    assert_eq!(rest.map(|r| r.particle_effects.len()), Some(1));
    assert_eq!(split_casings(&casing).1, None);

    let mut model = fake();
    model.shots.events = vec![ShotEvent {
        delay: 0.0,
        slot: 1,
        action: ShotAction::Casing(Arc::new(casing)),
    }];
    let sight = sight(Camera::default());
    let mut muzzle = Muzzle::default();
    muzzle.fired(&model, 0.0);
    muzzle.fired(&model, 0.0);
    muzzle.update(&model, 0.0, Some(sight));
    muzzle.update(&model, 0.1, Some(sight));
    assert_eq!(muzzle.effect_count(), 0, "none in the view's own system");
    assert_eq!(muzzle.thrown.len(), 2, "one throw a shot");
    assert!(muzzle.live_casings() > 0);
    muzzle.clear();
    muzzle.fired(&model, 0.2);
    muzzle.update(&model, 0.2, None);
    muzzle.update(&model, 0.3, None);
    assert_eq!(
        muzzle.live_casings(),
        0,
        "none with no view to throw it into"
    );
}

fn sight(camera: Camera) -> Sight {
    Sight {
        camera,
        aspect: 16.0 / 9.0,
        pass_fov_x: 1.0,
    }
}

#[test]
fn a_casing_starts_in_the_world_where_its_slot_is_seen_and_is_drawn_back_there() {
    let fov_y = 1.2_f32;
    let sight = sight(Camera {
        position: Vec3::new(10.0, 2.0, -3.0),
        rotation: Quat::from_rotation_y(0.7),
        projection: Projection::Perspective { fov_y, near: 0.1 },
    });
    let slot = Placement {
        position: Vec3::new(0.2, -0.1, -0.8),
        rotation: Quat::IDENTITY,
    };
    let world = sight.to_world(slot).unwrap().position;
    let seen = sight.camera.rotation.inverse() * (world - sight.camera.position);
    assert!((seen.z + 0.8).abs() < 1e-5, "the same depth");
    // The same share of the half screen as in the weapon's pass.
    let half_world = 0.8 * (fov_y * 0.5).tan() * sight.aspect;
    let half_pass = 0.8 * (sight.pass_fov_x * 0.5).tan();
    assert!((seen.x / half_world - 0.2 / half_pass).abs() < 1e-5);
    assert!((seen.y / half_world + 0.1 / half_pass).abs() < 1e-5);
    assert!(sight.to_pass(world).unwrap().distance(slot.position) < 1e-5);
}

/// T13-003: Renovation's Colt names the bone `Colt` as the place of a shot's effect, which is no slot of its model.
/// Data gated: needs the install with Renovation.
#[test]
fn renovations_colt_throws_its_casings_from_a_bone_of_its_skeleton() {
    let dir = ss2_testkit::require_game_data!();
    let start = ss2_vfs::start_mods(&dir, Some(&["sam2renovation".to_string()]), &[]).unwrap();
    if start.active.is_empty() {
        eprintln!(
            "SKIPPED: the install has no Renovation: {:?}",
            start.notices
        );
        return;
    }
    let path = "Content/SeriousSam2/Models/Weapons/Colt/Colt_FP.mdl";
    let shots = weapon_shots(&start.vfs, path, "Fire01", false).unwrap();
    assert!(shots.missing.is_empty(), "{:?}", shots.missing);
    let bone = shots.slots.iter().find(|s| s.child.name == "Colt").unwrap();
    assert_eq!(bone.child.parent_name, "Colt");
    assert!(
        shots
            .events
            .iter()
            .any(|e| shots.slots[e.slot].child.name == "Colt"),
        "an event of the Fire animation uses it"
    );
}

#[test]
fn a_name_that_is_no_slot_is_a_bone_without_an_offset() {
    let slot = bone_slot("Colt");
    assert_eq!(
        (slot.name.as_str(), slot.parent_name.as_str()),
        ("Colt", "Colt")
    );
    assert_ne!(
        slot.parent_bone, 0,
        "found by name among the bones, not the model's origin"
    );
    assert_eq!(slot.translation, Vec3::ZERO);
    assert_eq!(slot.rotation, Quat::IDENTITY);
    assert_eq!(slot.model, AttachedModel::None);
}

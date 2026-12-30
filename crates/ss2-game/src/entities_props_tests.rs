use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_physics::query::{
    ColliderId, DynamicCollider, PhysMaterialId, QueryFilter, QueryWorld, Shape, SpatialQuery,
};
use ss2_physics::spatial::{Layers, TriMesh};
use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::*;
use crate::free_body::FreeBody;
use crate::items::{STANDARD_ITEM_HULL, touches_item};
use crate::player_hull::PlayerHull;
use crate::projectile::DamageType;
use crate::prop_hulls::{DEFAULT_MECHANISM, HingeTemplate, HullKind, PropMechanism, TemplateHull};
use crate::props::{Custom, ModelDestruction};

const CRATE: &str = "Models/Crate.mdl";
const BROKEN: &str = "Models/Crate_phase_01.mdl";

fn prop(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SPropEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1000 + i64::from(id)))
    .member("SPropEntity", "200", RecordValue::File(CRATE.into()))
    .member("SPropEntity", "en_fStretch", RecordValue::Float(1.0))
    .member("SPropEntity", "50", RecordValue::Ref(None))
    .member("SPropEntity", "52", RecordValue::Int(0))
}

fn data(health: i32, body: u32, substitute: Substitute) -> ModelDestruction {
    ModelDestruction {
        breakable: true,
        min: Vec3::new(-1.0, 0.0, -1.0),
        max: Vec3::new(1.0, 2.0, 1.0),
        custom: Some(Custom {
            range: None,
            health,
            body_type: body,
        }),
        substitute,
    }
}

fn world_with(
    records: &[Record],
    models: &[(&str, ModelDestruction)],
) -> (GameplayWorld, Vec<EntityId>) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(records);
    let ids: Vec<EntityId> = report.entities.iter().filter_map(|&(_, e)| e).collect();
    for (path, d) in models {
        world
            .prop_models
            .insert((*path).to_string(), Some(d.clone()));
        // A mechanism of one box the size of the model's box.
        let hull = TemplateHull {
            kind: HullKind::Box {
                half: (d.max - d.min) * 0.5,
            },
            position: (d.max + d.min) * 0.5,
            rotation: ss2_core::math::Quat::IDENTITY,
            part: "Main".to_string(),
            body: true,
            hinged: false,
        };
        world.prop_mechanisms.insert(
            ((*path).to_string(), DEFAULT_MECHANISM.to_string()),
            Ok(PropMechanism {
                hulls: vec![hull],
                hinge: None,
                ..PropMechanism::default()
            }),
        );
    }
    let all: Vec<EntityId> = world.props.keys().copied().collect();
    for id in all {
        let mut p = world.props.remove(&id).unwrap();
        world.fit_prop(&mut p);
        world.props.insert(id, p);
    }
    (world, ids)
}

fn hit(world: &mut GameplayWorld, id: EntityId, amount: f32, t: DamageType, dealer: TargetId) {
    for target in world.damage_targets_mut() {
        if target.target_id() == TargetId(id.to_u64() + 1) {
            target.receive_damage(DamageHit {
                impulse: None,
                amount,
                damage_type: t,
                dealer,
                direction: Vec3::Y,
                point: Vec3::ZERO,
            });
        }
    }
}

fn pellets(world: &mut GameplayWorld, id: EntityId, count: usize, amount: f32) {
    for _ in 0..count {
        hit(world, id, amount, DamageType::Bullet, PLAYER_TARGET);
    }
}

#[test]
fn a_placed_prop_is_a_live_hit_target_with_a_collider() {
    let (world, ids) = world_with(
        &[prop(1, [5.0, 0.0, 0.0])],
        &[(CRATE, data(100, 0, Substitute::None))],
    );
    assert_eq!(world.prop_count(), 1);
    assert_eq!(world.props_placed(), 1);
    assert_eq!(world.damage_target_refs().len(), 1);
    let colliders = world.colliders();
    assert_eq!(colliders.len(), 1);
    assert_eq!(
        colliders[0].position,
        Vec3::new(5.0, 1.0, 0.0),
        "the box centre"
    );
    // A shot ray from beside it hits it.
    let mut physics = QueryWorld::new();
    physics.set_dynamic(colliders);
    let ray = ss2_physics::geometry::Ray::new(Vec3::new(0.0, 1.0, 0.0), Vec3::X).unwrap();
    let found = physics.raycast(&ray, 50.0, &QueryFilter::default());
    assert_eq!(
        found.and_then(|h| h.collider),
        Some(world.prop(ids[0]).unwrap().collider_id)
    );
}

#[test]
fn a_shot_at_a_prop_meets_its_model_s_surface() {
    // T07-009: a pellet on a prop plays the material of the prop's model, a pellet on the level its
    // triangle's, and a collider nobody knows nothing.
    use crate::combat_fx::Surface;
    use ss2_physics::query::{ColliderId, PhysMaterialId};
    let (world, ids) = world_with(
        &[prop(1, [5.0, 0.0, 0.0])],
        &[(CRATE, data(100, 0, Substitute::None))],
    );
    let collider = world.prop(ids[0]).unwrap().collider_id;
    assert_eq!(world.model_of_collider(collider), Some(CRATE));
    assert_eq!(
        world.surface_of_collider(Some(collider), PhysMaterialId(0)),
        Some(Surface::Model(CRATE.into()))
    );
    assert_eq!(
        world.surface_of_collider(None, PhysMaterialId(3)),
        Some(Surface::World(PhysMaterialId(3)))
    );
    assert_eq!(
        world.surface_of_collider(Some(ColliderId(u64::MAX - 7)), PhysMaterialId(0)),
        None
    );
}

#[test]
fn a_spawner_s_template_prop_is_not_live() {
    let mut record = prop(2, [0.0, 0.0, 0.0]);
    record
        .members
        .retain(|m| !(m.owner == "SPropEntity" && m.name == "50"));
    let record = record.member("SPropEntity", "50", RecordValue::Ref(Some(9)));
    let (world, _) = world_with(&[record], &[]);
    assert_eq!(world.props_placed(), 0);
    assert_eq!(world.dormant_prop_templates(), 1);
}

#[test]
fn a_crate_takes_a_blast_of_pellets_breaks_and_leaves_collision_and_draw() {
    let (mut world, ids) = world_with(
        &[prop(1, [5.0, 0.0, 0.0])],
        &[(CRATE, data(100, 0, Substitute::None))],
    );
    // A pistol: 20 every 0.3 s never breaks it.
    for _ in 0..20 {
        world.think_mechanisms(0.3);
        pellets(&mut world, ids[0], 1, 20.0);
        assert_eq!(world.sync_deaths(), 0);
    }
    assert_eq!(world.prop_count(), 1);
    // A shotgun: ten pellets of 15 in one instant.
    world.think_mechanisms(0.3);
    pellets(&mut world, ids[0], 10, 15.0);
    let revision = world.props_revision();
    assert_eq!(world.sync_deaths(), 1, "one break");
    assert_eq!(world.prop_count(), 0, "gone from the draw");
    assert!(world.colliders().is_empty(), "and from the collision");
    assert!(world.damage_target_refs().is_empty());
    assert!(world.props_revision() > revision);
    // Nothing left to break.
    pellets(&mut world, ids[0], 10, 15.0);
    assert_eq!(world.sync_deaths(), 0);
}

#[test]
fn a_moving_prop_s_break_carries_its_velocity() {
    let (mut world, ids) = world_with(
        &[prop(1, [5.0, 0.0, 0.0])],
        &[(CRATE, data(100, 0, Substitute::None))],
    );
    let velocity = Vec3::new(7.0, 0.0, -2.0);
    let mut body = FreeBody::new(Vec3::new(5.0, 0.0, 0.0), false);
    body.set_velocity(velocity);
    world.props.get_mut(&ids[0]).unwrap().loose = Some(body);
    world.think_mechanisms(0.3);
    pellets(&mut world, ids[0], 10, 15.0);
    assert_eq!(world.sync_deaths(), 1);
    assert_eq!(world.take_model_breaks()[0].velocity, velocity);
}

#[test]
fn a_prop_whose_model_has_no_destruction_data_is_unhurtable() {
    let (mut world, ids) = world_with(&[prop(1, [0.0; 3])], &[]);
    pellets(&mut world, ids[0], 50, 100.0);
    assert_eq!(world.sync_deaths(), 0);
    assert_eq!(world.prop_count(), 1);
}

#[test]
fn the_models_a_break_turns_into_are_named_for_loading_ahead() {
    let models = [
        (CRATE, data(50, 0, Substitute::Model(BROKEN.into()))),
        (BROKEN, data(30, 0, Substitute::None)),
    ];
    let (world, _) = world_with(&[prop(1, [0.0; 3])], &models);
    let flying = world.flying_models();
    assert_eq!(flying.substitutes.len(), 1);
    assert!(flying.substitutes.contains(BROKEN));
    assert_eq!(flying.props, [CRATE.to_string(), BROKEN.into()].into());
}

/// T03-109: a crate that a spawner makes was read in the frame it was made.
#[test]
fn the_props_spawners_make_are_named_for_loading_ahead() {
    let mut world = GameplayWorld::new();
    // What a spawner owns names it.
    let template = Record {
        placement: Some(Transform::from_translation([50.0, 0.0, 0.0])),
        ..Record::new(200, "SPropEntity")
    }
    .member("CEntity", "1", RecordValue::Int(200))
    .member("SPropEntity", "200", RecordValue::File(CRATE.into()))
    .member("SPropEntity", "50", RecordValue::Ref(Some(100)));
    let spawner = Record {
        placement: Some(Transform::from_translation([50.0, 0.0, 0.0])),
        ..Record::new(100, "SSpawnerEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text(String::new()))
    .member("CEntity", "1", RecordValue::Int(100))
    .member("SSpawnerEntity", "120", RecordValue::Ref(Some(200)));
    world.spawn_records(&[spawner, template]);
    assert_eq!(world.prop_count(), 0, "the template is dormant");
    world.resolve_props(&ss2_vfs::MemoryVfs::new());
    let props = world.flying_models().props;
    assert_eq!(props, [CRATE.to_string()].into());
}

#[test]
fn a_substitute_model_is_the_next_phase_and_a_kick_takes_every_phase() {
    let models = [
        (CRATE, data(50, 0, Substitute::Model(BROKEN.into()))),
        (BROKEN, data(30, 0, Substitute::None)),
    ];
    let (mut world, ids) = world_with(&[prop(1, [0.0; 3])], &models);
    pellets(&mut world, ids[0], 1, 60.0);
    assert_eq!(world.sync_deaths(), 1);
    let p = world.prop(ids[0]).unwrap();
    assert!(p.present(), "the first break leaves the broken model");
    assert_eq!(p.model_path.as_deref(), Some(BROKEN));
    assert_eq!(world.colliders().len(), 1, "still in the way of a shot");
    // The second phase has its own health (30).
    world.think_mechanisms(1.0);
    pellets(&mut world, ids[0], 1, 31.0);
    assert_eq!(world.sync_deaths(), 1);
    assert_eq!(world.prop_count(), 0);

    // A kick breaks both phases at once.
    let (mut world, ids) = world_with(&[prop(1, [0.0; 3])], &models);
    hit(&mut world, ids[0], 40.0, DamageType::Kicking, PLAYER_TARGET);
    world.sync_deaths();
    assert_eq!(world.prop_count(), 0);
}

#[test]
fn models_that_name_each_other_as_substitute_do_not_break_for_ever() {
    // A mod, or another patch level: A breaks into B and B into A. A kick (every phase) used to go round for ever.
    let models = [
        (CRATE, data(50, 0, Substitute::Model(BROKEN.into()))),
        (BROKEN, data(30, 0, Substitute::Model(CRATE.into()))),
    ];
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut world, ids) = world_with(&[prop(1, [0.0; 3])], &models);
        hit(&mut world, ids[0], 40.0, DamageType::Kicking, PLAYER_TARGET);
        world.sync_deaths();
        let _ = tx.send(world.prop_count());
    });
    let left = rx
        .recv_timeout(std::time::Duration::from_secs(20))
        .expect("the break ended");
    assert_eq!(left, 0, "the prop is gone after the longest chain");
}

#[test]
fn something_that_is_not_the_player_hurts_six_times_as_much() {
    let (mut world, ids) = world_with(
        &[prop(1, [0.0; 3])],
        &[(CRATE, data(100, 0, Substitute::None))],
    );
    hit(&mut world, ids[0], 20.0, DamageType::Bullet, TargetId(77));
    assert_eq!(world.sync_deaths(), 1, "20 x 6 is above 100");
}

#[test]
fn a_broken_prop_fires_its_death_spawner_once_where_it_stood() {
    let spawner = Record {
        placement: Some(Transform::from_translation([50.0, 0.0, 0.0])),
        ..Record::new(100, "SSpawnerEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text(String::new()))
    .member("CEntity", "1", RecordValue::Int(100))
    .member("SSpawnerEntity", "1", RecordValue::Int(1))
    .member("SSpawnerEntity", "2", RecordValue::Int(1))
    .member("SSpawnerEntity", "120", RecordValue::Ref(Some(200)))
    .member("SSpawnerEntity", "200", RecordValue::Int(3));
    let lizard = Record {
        placement: Some(Transform::from_translation([50.0, 0.0, 0.0])),
        ..Record::new(200, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(200))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(40))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(40))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
    .member("SPuppetEntity", "30", RecordValue::Ref(Some(100)));
    let crate_ = prop(1, [5.0, 0.0, 0.0]).member(
        "SPropEntity",
        "en_henDeathSpawner",
        RecordValue::Ref(Some(100)),
    );
    let (mut world, ids) = world_with(
        &[spawner, lizard, crate_],
        &[(CRATE, data(10, 0, Substitute::None))],
    );
    assert_eq!(world.puppet_count(), 0, "the spawner's template sleeps");
    let crate_id = *ids.last().unwrap();
    assert_eq!(world.prop_census().2, 1, "one prop names a death spawner");
    pellets(&mut world, crate_id, 1, 50.0);
    world.sync_deaths();
    let live: Vec<_> = world.alive_puppets().collect();
    assert_eq!(live.len(), 1, "the spawnee exists");
    assert_eq!(live[0].health, 40.0);
    assert_eq!(
        live[0].position,
        Vec3::new(5.0, 0.0, 0.0),
        "where the crate stood"
    );
}

#[test]
fn a_prop_can_be_broken_by_its_serial() {
    let (mut world, _) = world_with(
        &[prop(1, [0.0; 3]), prop(2, [9.0, 0.0, 0.0])],
        &[(CRATE, data(100, 0, Substitute::None))],
    );
    let id = world.prop_by_serial(1002).expect("serial of record 2");
    assert!(world.break_prop(id, false));
    assert_eq!(world.sync_deaths(), 1);
    assert_eq!(world.prop_count(), 1);
    assert!(!world.break_prop(id, false), "already gone");
}

/// Data-gated census over the retail worlds: the props placed, what their models give them, and
/// how many name a death spawner. Prints the table.
#[test]
fn the_retail_props_get_health_from_their_models_and_name_their_death_spawners() {
    use ss2_vfs::Vfs;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let (mut placed, mut health, mut spawners, mut templates, mut named) = (0, 0, 0, 0, 0);
    let (mut models, mut unread, mut chains, mut embedded) = (0, 0, 0, 0);
    let mut silent = 0;
    let mut bodies = [0_usize; 8];
    let mut worlds = 0;
    for level in &levels {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        // Only the worlds that place a prop (a quarter of the time of spawning every world).
        let Ok(records) = ss2_sim::wld_records::world_records(&bytes) else {
            continue;
        };
        let props_here = |r: &&Record| r.members.iter().any(|m| m.owner == "SPropEntity");
        if !records.iter().any(|r| props_here(&r)) {
            continue;
        }
        named += records
            .iter()
            .filter(props_here)
            .filter(|r| {
                matches!(
                    r.find(&ss2_sim::MemberKey::named(
                        "SPropEntity",
                        "en_henDeathSpawner"
                    )),
                    Some(RecordValue::Ref(Some(_)))
                ) && !super::super::is_dormant_template(r, "SPropEntity")
            })
            .count();
        let mut world = GameplayWorld::new();
        if world.spawn_level(&bytes).is_err() {
            continue;
        }
        world.resolve_props(&vfs);
        let (n, h, s) = world.prop_census();
        placed += n;
        health += h;
        spawners += s;
        templates += world.dormant_prop_templates();
        worlds += usize::from(n > 0);
        silent += world.props.values().filter(|p| p.effects_off).count();
        for data in world.prop_models.values() {
            match data {
                None => unread += 1,
                Some(d) => {
                    models += 1;
                    chains += usize::from(matches!(d.substitute, Substitute::Model(_)));
                    embedded += usize::from(d.substitute == Substitute::Embedded);
                    if let Some(c) = &d.custom {
                        bodies[(c.body_type as usize).min(7)] += 1;
                    }
                }
            }
        }
    }
    eprintln!(
        "T09-084: {placed} placed props in {worlds} worlds ({templates} spawner templates are \
         dormant); {health} have health from their model, {named} name a death spawner of which {spawners} resolve to a spawner of the level; \
         {models} model reads ({unread} unread), {chains} with a substitute phase, {embedded} \
         with an embedded one; body types of the models {bodies:?}"
    );
    assert!(placed > 1_500, "{placed}");
    assert!(
        health > placed / 2,
        "most props can break: {health} of {placed}"
    );
    assert!(spawners > 0);
    eprintln!("T09-828: {silent} props with collision effects off");
    assert!(
        silent > 0 && silent < placed / 4,
        "the record's flag is read: {silent} of {placed}"
    );
}

#[test]
fn a_script_destroys_one_phase_of_a_prop_and_an_argument_takes_them_all() {
    let models = [
        (CRATE, data(50, 0, Substitute::Model(BROKEN.into()))),
        (BROKEN, data(30, 0, Substitute::None)),
    ];
    let (mut world, ids) = world_with(&[prop(1, [0.0; 3]), prop(2, [9.0, 0.0, 0.0])], &models);
    assert!(world.prop_action(&ids[..1], "Open", &[]).is_none());
    assert!(
        world
            .prop_action(&ids[..1], "DestroyOnePhase", &[])
            .is_some()
    );
    assert_eq!(
        world.prop(ids[0]).unwrap().model_path.as_deref(),
        Some(BROKEN)
    );
    assert!(world.prop(ids[0]).unwrap().present());
    // T09-027a: the name the scripts use.
    world.prop_action(&ids[..1], "macDestroyOnePhase", &[]);
    assert!(!world.prop(ids[0]).unwrap().present());
    world.prop_action(&ids[1..], "DestroyOnePhase", &[MacroValue::Int(1)]);
    assert!(
        !world.prop(ids[1]).unwrap().present(),
        "every phase at once"
    );
    assert_eq!(world.prop_count(), 0);
}

#[test]
fn a_prop_that_reports_damage_tells_its_first_hit_once() {
    // T09-166: `5_1_village`'s bridge arm is waited for as `Arm.Damaged`.
    let models = [(CRATE, data(500, 0, Substitute::None))];
    let (mut world, ids) = world_with(&[prop(1, [0.0; 3])], &models);
    hit(&mut world, ids[0], 1.0, DamageType::Piercing, PLAYER_TARGET);
    world.think_triggers(0.05, Vec3::splat(100.0));
    assert!(
        world.take_event_log().is_empty(),
        "nothing armed, nothing said"
    );
    world.set_event_log(true);
    world.action_for_test(MacroValue::Entity(ids[0]), "ReportDamage", &[]);
    for _ in 0..2 {
        hit(&mut world, ids[0], 1.0, DamageType::Piercing, PLAYER_TARGET);
    }
    for _ in 0..3 {
        world.think_triggers(0.05, Vec3::splat(100.0));
    }
    let said = ("Damaged".to_string(), Some(ids[0]));
    assert_eq!(
        world
            .take_event_log()
            .iter()
            .filter(|e| **e == said)
            .count(),
        1
    );
}

/// T09-318: the original's killers meet characters and the player only, whichever way they hurt.
#[test]
fn a_killer_leaves_the_prop_that_stands_in_it_alone() {
    let models = [(CRATE, data(500, 0, Substitute::None))];
    let carrier = Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(9, "SKillerEntity")
    }
    .member("CEntity", "1", RecordValue::Int(9));
    let (mut world, ids) = world_with(&[prop(1, [0.0; 3]), carrier], &models);
    let mut killer = crate::hazards::Killer::new(0, [40.0, 0.0, 0.0]);
    for instant in [true, false] {
        killer.instant = instant;
        killer.period = 0.1;
        killer.amount = 100_000.0;
        world.insert_killer(ids[1], killer.clone());
        for _ in 0..8 {
            world.step_killers(None, 0.02);
        }
        world.sync_deaths();
        assert_eq!(world.prop_count(), 1, "instant: {instant}");
    }
}

const PLATFORM: &str = "Models/Platform.mdl";
const STICK: &str = "Models/Stick.mdl";

fn hull(kind: HullKind, position: Vec3, rotation: Quat, part: &str, hinged: bool) -> TemplateHull {
    TemplateHull {
        kind,
        position,
        rotation,
        part: part.to_string(),
        body: part != "Main",
        hinged,
    }
}

/// A platform at (0, 10, 0): a fixed bracket on the +X side of the hinge and a slab 4 long towards
/// -X; a stick of health 20 from the slab's free end down to a foot under the bracket, tied to the
/// slab by `joint`.
fn hanging_world(joint: &[Record]) -> (GameplayWorld, EntityId, EntityId) {
    let platform =
        prop(1, [0.0, 10.0, 0.0]).member("SPropEntity", "200", RecordValue::File(PLATFORM.into()));
    let platform = Record {
        members: platform
            .members
            .into_iter()
            .filter(|m| !matches!(&m.value, RecordValue::File(p) if p == CRATE))
            .collect(),
        ..platform
    };
    let stick = prop(2, [-2.0, 8.0, 0.0]);
    let stick = Record {
        members: stick
            .members
            .into_iter()
            .filter(|m| !matches!(&m.value, RecordValue::File(p) if p == CRATE))
            .collect(),
        ..stick
    }
    .member("SPropEntity", "200", RecordValue::File(STICK.into()));
    let mut records = vec![platform, stick];
    records.extend_from_slice(joint);
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&records);
    let platform = report.entities[0].1.unwrap();
    let stick = report.entities[1].1.unwrap();
    world.set_gravity(Vec3::new(0.0, -30.0, 0.0));
    let along = Quat::from_rotation_z(std::f32::consts::FRAC_PI_4);
    world.prop_mechanisms.insert(
        (PLATFORM.into(), DEFAULT_MECHANISM.into()),
        Ok(PropMechanism {
            hulls: vec![
                hull(
                    HullKind::Box {
                        half: Vec3::new(0.4, 1.0, 1.0),
                    },
                    Vec3::new(0.6, 0.0, 0.0),
                    Quat::IDENTITY,
                    "Main",
                    false,
                ),
                hull(
                    HullKind::Box {
                        half: Vec3::new(2.0, 0.15, 2.0),
                    },
                    Vec3::new(-2.0, 0.0, 0.0),
                    Quat::IDENTITY,
                    "Platform",
                    true,
                ),
            ],
            hinge: Some(HingeTemplate {
                part: "Platform".into(),
                pivot: Vec3::ZERO,
                axis: Vec3::Z,
                min: 0.0,
                max: std::f32::consts::FRAC_PI_2,
            }),
            ..PropMechanism::default()
        }),
    );
    world.prop_mechanisms.insert(
        (STICK.into(), DEFAULT_MECHANISM.into()),
        Ok(PropMechanism {
            hulls: vec![hull(
                HullKind::Capsule {
                    half_length: 2.6,
                    radius: 0.2,
                },
                Vec3::ZERO,
                // Its upper end towards -X.
                along,
                "Stick",
                false,
            )],
            hinge: None,
            ..PropMechanism::default()
        }),
    );
    world.prop_models.insert(PLATFORM.into(), None);
    world
        .prop_models
        .insert(STICK.into(), Some(data(20, 0, Substitute::None)));
    let all: Vec<EntityId> = world.props.keys().copied().collect();
    for id in all {
        let mut p = world.props.remove(&id).unwrap();
        world.fit_prop(&mut p);
        world.props.insert(id, p);
    }
    world.hang_props();
    (world, platform, stick)
}

fn tie(a: Option<u32>, b: Option<u32>) -> Record {
    Record {
        placement: Some(Transform::from_translation([-3.8, 9.8, 0.0])),
        ..Record::new(50, "CTestJointEntity")
    }
    .member("CTestJointEntity", "3", RecordValue::Ref(a))
    .member("CTestJointEntity", "5", RecordValue::Ref(b))
}

fn shot_at(world: &mut GameplayWorld, id: EntityId, amount: f32, point: Vec3) {
    for target in world.damage_targets_mut() {
        if target.target_id() == TargetId(id.to_u64() + 1) {
            target.receive_damage(DamageHit {
                impulse: None,
                amount,
                damage_type: DamageType::Piercing,
                dealer: PLAYER_TARGET,
                direction: Vec3::Y,
                point,
            });
        }
    }
    world.sync_deaths();
}

fn released(world: &GameplayWorld, id: EntityId) -> bool {
    world.prop(id).unwrap().swing().unwrap().released()
}

#[test]
fn a_hit_on_the_slab_lets_a_hanging_platform_go_and_one_on_the_bracket_does_not() {
    let (mut world, platform, stick) = hanging_world(&[tie(Some(2), Some(1))]);
    assert_eq!(world.prop(stick).unwrap().braces(), Some(platform));
    let layers: Vec<Layers> = world.colliders().iter().map(|c| c.layers).collect();
    assert_eq!(
        layers
            .iter()
            .filter(|l| l.0 & Layers::PLATFORM.0 != 0)
            .count(),
        3,
        "the bracket, the slab and the stick stop the walker, whatever holds them (T09-914)"
    );
    for _ in 0..60 {
        world.think_mechanisms(1.0 / 60.0);
    }
    assert!(
        !released(&world, platform),
        "it holds until something hits it"
    );
    shot_at(&mut world, platform, 40.0, Vec3::new(1.0, 10.0, 0.0));
    assert!(!released(&world, platform), "the bracket is fixed");
    // T03-109: the parts it will be drawn in can be loaded before it swings.
    let still = world.prop(platform).unwrap();
    assert!(still.swung_part().is_none());
    assert_eq!(still.hinged_bone(), Some("Platform"));
    shot_at(&mut world, platform, 40.0, Vec3::new(-2.0, 9.85, 0.0));
    assert!(released(&world, platform));
    let revision = world.props_revision();
    for _ in 0..120 {
        world.think_mechanisms(1.0 / 60.0);
    }
    assert!(world.props_revision() > revision, "drawn again");
    let p = world.prop(platform).unwrap();
    let (bone, moved) = p.swung_part().unwrap();
    assert_eq!(bone, "Platform");
    // The slab's free end hangs under the hinge.
    let end = moved.transform_point3(
        p.model_transform
            .inverse()
            .transform_point3(Vec3::new(-4.0, 10.0, 0.0)),
    );
    assert!((end - Vec3::new(0.0, 6.0, 0.0)).length() < 1e-3, "{end}");
    let slab = p.hulls().iter().find(|h| h.hinged).unwrap();
    assert!((slab.position - Vec3::new(0.0, 8.0, 0.0)).length() < 1e-3);
    // The stick hangs from that end.
    let hanging = world.prop(stick).unwrap().hulls()[0];
    assert!((hanging.rotation * Vec3::Y).y.abs() > 0.99, "{hanging:?}");
}

/// Where a player dropped at `from` comes to rest among the colliders of `world`.
fn dropped(world: &GameplayWorld, from: Vec3) -> Vec3 {
    use ss2_physics::controller::{WalkConfig, WalkInput, Walker};
    let mut physics = QueryWorld::new();
    physics.set_dynamic(world.colliders());
    let mut walker = Walker::new(from);
    for _ in 0..90 {
        walker.step(
            &physics,
            &WalkConfig::default(),
            Vec3::new(0.0, -30.0, 0.0),
            &WalkInput::default(),
            1.0 / 60.0,
        );
    }
    walker.position
}

/// T09-914: the swing over the pit of `1_6_inside_temple` hangs on a joint of the level, and the player fell through it.
#[test]
fn the_player_stands_on_what_hangs_on_a_joint_or_a_hinge() {
    let joint = Record {
        placement: Some(Transform::from_translation([0.0, 12.0, 0.0])),
        ..Record::new(50, "CTestJointEntity")
    }
    .member("CTestJointEntity", "3", RecordValue::Ref(Some(1)))
    .member("CTestJointEntity", "5", RecordValue::Ref(None));
    let (mut world, ids) = world_with(
        &[prop(1, [0.0, 0.0, 0.0]), joint],
        &[(CRATE, data(100, 0, Substitute::None))],
    );
    world.props.get_mut(&ids[0]).unwrap().mass = 625.0;
    world.hang_weights();
    let swing = world.prop(ids[0]).unwrap();
    assert!(swing.pendulum.is_some() && !world.prop_is_free(swing));
    let at = dropped(&world, Vec3::new(0.3, 3.0, 0.3));
    assert!((at.y - 2.0).abs() < 0.05, "on the hung prop: {at}");

    // The slab of a hanging platform, level at 10, with its half thickness over that.
    let (world, _, _) = hanging_world(&[tie(Some(2), Some(1))]);
    let at = dropped(&world, Vec3::new(-2.5, 11.5, 0.0));
    assert!((at.y - 10.15).abs() < 0.05, "on the slab: {at}");
}

#[test]
fn a_hit_on_the_stick_or_its_breaking_lets_the_platform_go() {
    let (mut world, platform, stick) = hanging_world(&[tie(Some(2), Some(1))]);
    shot_at(&mut world, stick, 5.0, Vec3::new(-2.0, 8.0, 0.0));
    assert!(world.prop(stick).unwrap().present(), "5 does not break it");
    assert!(released(&world, platform));

    let (mut world, platform, stick) = hanging_world(&[tie(Some(2), Some(1))]);
    world.break_prop(stick, false);
    world.sync_deaths();
    assert!(!world.prop(stick).unwrap().present());
    assert!(released(&world, platform));
    world.think_mechanisms(1.0 / 60.0);
    assert!(world.prop(platform).unwrap().swing().unwrap().angle() > 0.0);
}

#[test]
fn a_platform_the_level_ties_to_the_world_or_drives_is_held() {
    let (world, platform, stick) = hanging_world(&[tie(None, Some(1))]);
    assert!(world.prop(platform).unwrap().swing().is_none());
    assert!(world.prop(stick).unwrap().braces().is_none());
    let motor = Record::new(60, "CGenericMotorEntity").member(
        "CGenericMotorEntity",
        "3",
        RecordValue::Ref(Some(1)),
    );
    // A platform a motor drives hangs like any other until a script's torque holds or frees it
    // (T09-529).
    let (world, platform, _) = hanging_world(&[motor]);
    assert!(world.prop(platform).unwrap().swing().is_some());
    let (world, platform, _) = hanging_world(&[]);
    assert!(
        world.prop(platform).unwrap().swing().is_some(),
        "with no tie at all it hangs"
    );
}

/// T09-529, the ledge trap of `2_3_branchester`: the pitch axis of the motor that drives a hinge
/// platform holds the slab level while it has torque, brings it back at its velocity, and lets
/// gravity have it when the torque is 0.
#[test]
fn a_motor_holds_a_hinge_platform_level_and_lets_it_fall() {
    use crate::macros::MacroValue::Int;
    let motor = Record::new(60, "CGenericMotorEntity").member(
        "CGenericMotorEntity",
        "3",
        RecordValue::Ref(Some(1)),
    );
    let (mut world, platform, _) = hanging_world(&[motor]);
    let motor = *world.motors.keys().next().expect("the motor");
    let angle = |world: &GameplayWorld| world.prop(platform).unwrap().swing().unwrap().angle();
    let run = |world: &mut GameplayWorld, seconds: f32| {
        for _ in 0..(seconds * 60.0) as u32 {
            world.think_mechanisms(1.0 / 60.0);
        }
    };
    let set = |world: &mut GameplayWorld, torque: i64, velocity: i64, position: i64| {
        for (name, value) in [
            ("SetTorqueP", torque),
            ("SetAngVelocityP", velocity),
            ("SetPositionP", position),
        ] {
            assert!(
                world.motor_action(&[motor], name, &[Int(value)]).is_some(),
                "{name} is carried out"
            );
        }
    };

    // Held level with torque, a hit on the slab does not let it go.
    set(&mut world, 40000, 720, 0);
    shot_at(&mut world, platform, 40.0, Vec3::new(-2.0, 9.85, 0.0));
    run(&mut world, 2.0);
    assert_eq!(angle(&world), 0.0, "the motor holds it");

    // Torque 0 and a target of 180 degrees: the motor lets go and the slab falls to its limit.
    set(&mut world, 0, 0, 180);
    run(&mut world, 0.25);
    let falling = angle(&world);
    assert!(
        falling > 0.0 && falling < std::f32::consts::FRAC_PI_2,
        "{falling}"
    );
    run(&mut world, 4.0);
    assert_eq!(angle(&world), std::f32::consts::FRAC_PI_2);

    // Torque again with the target 0: back up at no more than 720 degrees per second.
    set(&mut world, 40000, 720, 0);
    run(&mut world, 0.05);
    let rising = angle(&world);
    assert!(
        rising > 0.0 && rising < std::f32::consts::FRAC_PI_2,
        "{rising}"
    );
    assert!(
        (std::f32::consts::FRAC_PI_2 - rising) <= 720f32.to_radians() * 0.05 + 1e-3,
        "{rising}"
    );
    run(&mut world, 0.5);
    assert_eq!(angle(&world), 0.0);

    // A motor given a number but no torque has woken the platform: it falls.
    set(&mut world, 0, 0, 0);
    run(&mut world, 4.0);
    assert_eq!(angle(&world), std::f32::consts::FRAC_PI_2);
}

/// T09-566: a hinge platform's motor survives a quick save: one that holds the slab level still
/// holds it after a load, and one that has let it go carries on falling exactly as the unsaved world
/// does.
#[test]
fn a_hinge_motor_keeps_its_hold_across_a_load() {
    use crate::macros::MacroValue::Int;
    let motor = Record::new(60, "CGenericMotorEntity").member(
        "CGenericMotorEntity",
        "3",
        RecordValue::Ref(Some(1)),
    );
    let (mut world, platform, _) = hanging_world(&[motor]);
    let motor = *world.motors.keys().next().expect("the motor");
    let angle = |world: &GameplayWorld| world.prop(platform).unwrap().swing().unwrap().angle();
    let run = |world: &mut GameplayWorld, seconds: f32| {
        for _ in 0..(seconds * 60.0) as u32 {
            world.think_mechanisms(1.0 / 60.0);
        }
    };
    let set = |world: &mut GameplayWorld, torque: i64, velocity: i64, position: i64| {
        for (name, value) in [
            ("SetTorqueP", torque),
            ("SetAngVelocityP", velocity),
            ("SetPositionP", position),
        ] {
            assert!(world.motor_action(&[motor], name, &[Int(value)]).is_some());
        }
    };
    let after_a_save = |world: &GameplayWorld| {
        let bytes = rmp_serde::to_vec_named(world).expect("encodes");
        let mut loaded: GameplayWorld = rmp_serde::from_slice(&bytes).expect("decodes");
        loaded.adopt_level_data(world);
        loaded
    };

    // Held level with torque: saved, it is still held.
    set(&mut world, 40000, 720, 0);
    run(&mut world, 0.5);
    let mut loaded = after_a_save(&world);
    shot_at(&mut loaded, platform, 40.0, Vec3::new(-2.0, 9.85, 0.0));
    run(&mut loaded, 2.0);
    assert_eq!(angle(&loaded), 0.0, "the motor still holds it");

    // Let go and saved in mid-fall: the loaded world falls as the other does, bit for bit.
    set(&mut world, 0, 0, 180);
    run(&mut world, 0.25);
    assert!(angle(&world) > 0.0, "it is falling");
    let mut loaded = after_a_save(&world);
    run(&mut world, 4.0);
    run(&mut loaded, 4.0);
    assert_eq!(angle(&loaded), std::f32::consts::FRAC_PI_2);
    assert_eq!(
        rmp_serde::to_vec_named(&loaded).unwrap(),
        rmp_serde::to_vec_named(&world).unwrap(),
        "what a load puts back plays on as the world that was saved"
    );

    // And the motor still answers a script after the load.
    set(&mut loaded, 40000, 720, 0);
    run(&mut loaded, 1.0);
    assert_eq!(angle(&loaded), 0.0, "brought back up");
}

/// An item lying on the slab falls to the floor when the platform is hit, where a player standing
/// on the floor takes it; and two runs are bit for bit the same.
#[test]
fn what_lies_on_a_hit_platform_falls_to_the_floor_and_can_be_taken() {
    let run = || {
        let (mut world, platform, _) = hanging_world(&[tie(Some(2), Some(1))]);
        let floor = TriMesh::new(
            &[
                Vec3::new(-20.0, 0.0, -20.0),
                Vec3::new(20.0, 0.0, -20.0),
                Vec3::new(20.0, 0.0, 20.0),
                Vec3::new(-20.0, 0.0, 20.0),
            ],
            &[0, 2, 1, 0, 3, 2],
        )
        .unwrap();
        let mut physics = QueryWorld::new();
        physics
            .set_static(floor, vec![Default::default(); 2])
            .unwrap();
        let hull = STANDARD_ITEM_HULL;
        let middle = Vec3::Y * ((hull.bottom + hull.top) * 0.5);
        let mut at = Vec3::new(-2.0, 11.0, 0.0);
        let mut body = FreeBody::new(at, false);
        let mut step = |world: &mut GameplayWorld, at: &mut Vec3, body: &mut FreeBody| {
            world.think_mechanisms(1.0 / 60.0);
            physics.set_dynamic(world.colliders());
            let surfaces = crate::free_body::SurfaceTable::default();
            *at = body.step(
                &physics,
                &hull,
                middle,
                *at,
                30.0,
                false,
                1.0 / 60.0,
                surfaces.for_body(crate::free_body::Surface::DEFAULT),
            );
        };
        for _ in 0..120 {
            step(&mut world, &mut at, &mut body);
        }
        assert!((at.y - 10.15).abs() < 0.05, "it lies on the slab: {at}");
        let feet = |at: Vec3| PlayerHull::standing(Vec3::new(at.x, 0.0, at.z));
        assert!(!touches_item(Mat4::from_translation(at), &hull, &feet(at)));
        shot_at(&mut world, platform, 40.0, Vec3::new(-3.0, 9.85, 0.0));
        let mut trace = Vec::new();
        for _ in 0..600 {
            step(&mut world, &mut at, &mut body);
            trace.push(at.to_array().map(f32::to_bits));
        }
        assert!(at.y < 0.1, "on the floor: {at}");
        assert!(touches_item(Mat4::from_translation(at), &hull, &feet(at)));
        trace
    };
    assert_eq!(run(), run());
}

#[test]
fn only_the_dynamic_shadow_setting_casts_a_shadow() {
    let with = |value: Option<i64>| {
        let record = prop(1, [0.0; 3]);
        match value {
            Some(v) => record.member("SPropEntity", "204", RecordValue::Int(v)),
            None => record,
        }
    };
    assert!(!casts_dynamic_shadow(&with(None)), "no setting, no shadow");
    assert!(!casts_dynamic_shadow(&with(Some(0))), "0 is the baked one");
    assert!(casts_dynamic_shadow(&with(Some(1))), "1 is the dynamic one");
    assert!(!casts_dynamic_shadow(&with(Some(2))), "2 is none");
    let template = prop(2, [0.0; 3]).member("SPropProperties", "13", RecordValue::Int(1));
    assert!(casts_dynamic_shadow(&template), "a template's own record");
}

#[test]
fn a_character_carries_a_crate_and_drops_it_when_it_dies() {
    use crate::macros::{ActionOutcome, MacroValue};
    let giver = Record {
        placement: Some(Transform::from_translation([6.0, 0.0, 0.0])),
        ..Record::new(2, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(2))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100));
    let (mut world, ids) = world_with(
        &[prop(1, [0.0; 3]), giver],
        &[(CRATE, data(50, 1, Substitute::None))],
    );
    let (crate_, giver) = (ids[0], ids[1]);
    let middle = |w: &GameplayWorld| {
        crate::prop_hulls::bounds_of(w.props[&crate_].hulls())
            .unwrap()
            .center()
    };
    let done = world.action_for_test(
        MacroValue::Entity(giver),
        "macPickTool",
        &[MacroValue::Entity(crate_)],
    );
    assert_eq!(done, ActionOutcome::Done);
    assert!(world.is_item_held(crate_));
    // It goes where the holder goes, in nobody's way.
    world.puppet_mut(giver).unwrap().position = Vec3::new(9.0, 0.0, 3.0);
    world.step_picks();
    let chest = world.puppet(giver).unwrap().shoot_target();
    assert!((middle(&world) - chest).length() < 1e-3);
    assert!(
        !world.take_prop(crate_),
        "the player cannot take it out of its hands"
    );
    // The holder dies: the crate falls.
    world.puppet_mut(giver).unwrap().alive = false;
    world.step_picks();
    assert!(!world.is_item_held(crate_));
    let body = world.props[&crate_].loose.expect("a body of its own");
    assert!(body.is_awake() && !world.props[&crate_].carried);
}

#[test]
fn a_prop_of_a_model_stored_in_the_world_has_its_hulls_and_is_free() {
    let bytes = crate::prop_hulls::tests::world_with_a_model();
    let parsed = ss2_sim::wld_records::ParsedWld::parse(&bytes).unwrap();
    let record = Record {
        placement: Some(Transform::from_translation([3.0, 0.0, 0.0])),
        ..Record::new(1, "SPropEntity")
    }
    .member("SPropEntity", "200", RecordValue::Ref(Some(9)));
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(std::slice::from_ref(&record));
    let id = report.entities[0].1.unwrap();
    world.collect_in_world_mechanisms(&[record], &parsed);
    let mut prop = world.props.remove(&id).unwrap();
    world.fit_prop(&mut prop);
    // A mass and a body part, as a free prop has.
    prop.mass = 1.0;
    for hull in &mut prop.hulls {
        hull.body = true;
    }
    assert_eq!(prop.hulls.len(), 2);
    assert!((prop.hulls[1].position - Vec3::new(3.0, 1.25, 0.0)).length() < 1e-5);
    assert!(world.prop_is_free(&prop), "it moves like any other prop");
    assert_eq!(prop.model_key().as_deref(), Some("\nworld#9"));
    world.props.insert(id, prop);
    assert_eq!(
        world.in_world_prop_models().into_iter().collect::<Vec<_>>(),
        [(9, "\nworld#9".to_string())]
    );
    // Broken into a file model when the level is uploaded: a restart shows the whole one again.
    world.props.get_mut(&id).unwrap().model_path = Some("content/broken.mdl".to_string());
    assert_eq!(
        world.in_world_prop_models().into_iter().collect::<Vec<_>>(),
        [(9, "\nworld#9".to_string())]
    );
}

/// T09-860: a spawner's template is no prop yet; its model is loaded for its copies.
#[test]
fn a_template_s_model_stored_in_the_world_is_loaded_too() {
    let bytes = crate::prop_hulls::tests::world_with_a_model();
    let parsed = ss2_sim::wld_records::ParsedWld::parse(&bytes).unwrap();
    let template =
        Record::new(1, "SPropEntity").member("SPropEntity", "200", RecordValue::Ref(Some(9)));
    let mut world = GameplayWorld::new();
    world.collect_in_world_mechanisms(&[template], &parsed);
    assert!(world.props.is_empty());
    assert_eq!(
        world.in_world_prop_models().into_iter().collect::<Vec<_>>(),
        [(9, "\nworld#9".to_string())]
    );
}

#[test]
fn a_prop_active_on_start_falls_only_when_nothing_holds_it_up() {
    let active =
        |id, at: [f32; 3], value| prop(id, at).member("SPropEntity", "53", RecordValue::Int(value));
    // One in the air, one in the air but not active, one on the first floor below.
    let (mut world, ids) = world_with(
        &[
            active(1, [0.0, 3.0, 0.0], 1),
            active(2, [5.0, 3.0, 0.0], 0),
            active(3, [10.0, 0.05, 0.0], 1),
        ],
        &[(CRATE, data(10, 0, Substitute::None))],
    );
    for id in &ids {
        world.props.get_mut(id).unwrap().mass = 10.0;
    }
    let mut physics = QueryWorld::new();
    physics.set_dynamic(vec![DynamicCollider {
        id: ColliderId(999),
        layers: Layers::BODY,
        shape: Shape::Box {
            half_extents: Vec3::new(20.0, 0.5, 20.0),
        },
        position: Vec3::new(0.0, -0.5, 0.0),
        material: PhysMaterialId::default(),
    }]);
    world.wake_active_props(&physics);
    assert!(world.props[&ids[0]].loose.is_some_and(|b| b.is_awake()));
    assert!(world.props[&ids[1]].loose.is_none());
    assert!(world.props[&ids[2]].loose.is_none());
}

#[test]
fn a_record_s_pose_animation_keys_its_hulls() {
    let posed = prop(1, [0.0; 3]).member("SPropEntity", "24", RecordValue::Text("Pose01".into()));
    let (world, ids) = world_with(&[posed], &[]);
    assert_eq!(
        world.props[&ids[0]].mechanism_key(),
        Some((CRATE.to_string(), format!("{DEFAULT_MECHANISM}\nPose01")))
    );
}

/// T06-066: the effects that hang on a prop end when it breaks, as a static model's do.
#[test]
fn an_effect_on_a_prop_that_breaks_stops_emitting() {
    let fire = Record {
        parent: Some(1),
        ..Record::new(2, "CEffectEntity")
    }
    .member("CEffectEntity", "en_bAutoStart", RecordValue::Int(1));
    let (mut world, ids) = world_with(
        &[prop(1, [0.0; 3]), fire],
        &[(CRATE, data(100, 0, Substitute::None))],
    );
    assert_eq!(world.effect_emitting(ids[1]), Some(true));
    assert!(world.break_prop(ids[0], false));
    world.sync_deaths();
    assert_eq!(world.effect_emitting(ids[1]), Some(false));
}

/// T09-146: the shot that lets a platform go also pushes its slab: by the mass of its mechanism.
#[test]
fn a_shot_on_the_slab_pushes_it_round_its_hinge() {
    let turned = |mass: f32| {
        let (mut world, platform, _) = hanging_world(&[tie(Some(2), Some(1))]);
        world.props.get_mut(&platform).unwrap().mass = mass;
        for target in world.damage_targets_mut() {
            if target.target_id() == TargetId(platform.to_u64() + 1) {
                target.receive_damage(DamageHit {
                    impulse: Some(Vec3::NEG_Y * 1000.0),
                    amount: 40.0,
                    damage_type: DamageType::Piercing,
                    dealer: PLAYER_TARGET,
                    direction: Vec3::NEG_Y,
                    point: Vec3::new(-3.0, 10.15, 0.0),
                });
            }
        }
        world.think_mechanisms(0.1);
        world.prop(platform).unwrap().swing().unwrap().angle()
    };
    assert!(turned(200.0) > turned(2000.0));
    assert!(turned(2000.0) > turned(0.0), "no mass, gravity alone");
}

/// T09-828: a break of every phase deals the blast of the first phase only.
#[test]
fn a_kick_through_every_phase_of_a_prop_blasts_once() {
    let blasting = |substitute| {
        let mut d = data(30, 0, substitute);
        if let Some(c) = &mut d.custom {
            c.range = Some(crate::props::RangeDamage {
                damage: 40.0,
                hot_spot: 1.0,
                falloff: 5.0,
                impulse: 0.0,
                up_ratio: 0.0,
            });
        }
        d
    };
    let models = [
        (CRATE, blasting(Substitute::Model(BROKEN.into()))),
        (BROKEN, blasting(Substitute::None)),
    ];
    let (mut world, ids) = world_with(&[prop(1, [0.0; 3])], &models);
    hit(&mut world, ids[0], 40.0, DamageType::Kicking, PLAYER_TARGET);
    world.sync_deaths();
    assert_eq!(world.take_death_explosions().len(), 1);
}

#[test]
fn a_platform_falls_when_a_script_unlinks_its_last_tie_to_the_world() {
    let named = |id| Record {
        id,
        ..tie(None, Some(1))
    };
    let (mut world, platform, _) = hanging_world(&[named(50), named(51)]);
    let joints: Vec<EntityId> = world.external_joints.keys().copied().collect();
    assert_eq!(joints.len(), 2);
    assert!(world.prop(platform).unwrap().swing().is_none(), "held");
    world.external_joint_action(&joints[..1], "Unlink", &[]);
    assert!(
        world.prop(platform).unwrap().swing().is_none(),
        "still tied"
    );
    world.external_joint_action(&joints[1..], "Unlink", &[]);
    assert!(released(&world, platform));
}

#[test]
fn a_model_stored_in_the_world_gets_the_hulls_of_what_it_breaks_into() {
    let record =
        Record::new(1, "SPropEntity").member("SPropEntity", "200", RecordValue::Ref(Some(9)));
    let next = Substitute::Model(BROKEN.to_string());
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(std::slice::from_ref(&record));
    let id = report.entities[0].1.unwrap();
    world
        .prop_models
        .insert("\nworld#9".to_string(), Some(data(100, 0, next)));
    assert_eq!(world.props[&id].model_key().as_deref(), Some("\nworld#9"));
    world.resolve_props(&ss2_vfs::MemoryVfs::new());
    // Read (and here found missing): it is known when the first phase breaks.
    assert!(world.prop_models.contains_key(BROKEN));
}

// ---- the swing of `1_6_inside_temple` (T09-915) ---------------------------------------------------------

const DT: f32 = 1.0 / 60.0;

/// A plank 2 m over the floor, 12 m under a hinge joint along X, 625 kilograms.
fn swing_world() -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    let id = world.test_hang_box_prop(
        7,
        Vec3::new(0.0, 2.0, 0.0),
        Vec3::new(2.0, 0.15, 2.0),
        625.0,
        Vec3::new(0.0, 14.0, 0.0),
    );
    (world, id)
}

fn hung_angle(world: &GameplayWorld, id: EntityId) -> f32 {
    world.prop(id).unwrap().hung().unwrap().angle()
}

/// Land a player of 100 kilograms on it at `feet` and let `ticks` of 1/60 s go by with him standing there.
fn stood_on(world: &mut GameplayWorld, id: EntityId, feet: Vec3, ticks: usize) {
    let on = Some(ColliderId(id.to_u64()));
    world.hung_stand(on, feet, 100.0, 12.0);
    for _ in 0..ticks {
        world.think_mechanisms(DT);
        world.hung_stand(on, world_feet(world, id, feet), 100.0, 0.0);
    }
}

/// Where the point of the plank that was at `feet` is now.
fn world_feet(world: &GameplayWorld, id: EntityId, feet: Vec3) -> Vec3 {
    world.prop(id).unwrap().hung().unwrap().carried(feet, 0.0)
}

#[test]
fn a_prop_on_a_hinge_joint_hangs_as_a_swing_and_one_on_a_ball_joint_as_a_weight() {
    let (world, id) = swing_world();
    let prop = world.prop(id).unwrap();
    assert!(prop.hung().is_some());
    assert!(prop.pendulum.is_none(), "not the ball's");
    assert!(!world.prop_is_free(prop));
    assert!(prop.swing().is_none(), "and not a platform's slab");

    // The same prop on a joint that is no hinge keeps what 0.1.4 has.
    let mut world = GameplayWorld::new();
    let id = world.test_add_box_prop(
        8,
        Vec3::new(0.0, 2.0, 0.0),
        Vec3::new(2.0, 0.15, 2.0),
        625.0,
    );
    world.prop_joints.push(PropJoint {
        a: Some(id),
        b: None,
        anchor: Vec3::new(0.0, 14.0, 0.0),
        motor: false,
        entity: None,
        break_force: -1.0,
        host: None,
        pullable: false,
        hinge: None,
    });
    world.hang_weights();
    let prop = world.prop(id).unwrap();
    assert!(prop.hung().is_none() && prop.pendulum.is_some());
}

#[test]
fn a_landing_moves_the_hulls_and_the_drawn_model_together_and_the_prop_hangs_on_afterwards() {
    let (mut world, id) = swing_world();
    let before = world.prop(id).unwrap().hulls()[0];
    let drawn = world.prop(id).unwrap().model_transform;
    let revision = world.props_revision();
    world.think_mechanisms(DT);
    assert_eq!(
        world.props_revision(),
        revision,
        "hanging still is not a change"
    );
    stood_on(&mut world, id, Vec3::new(0.0, 2.15, 1.5), 60);
    assert!(hung_angle(&world, id).abs() > 1e-3);
    assert!(world.props_revision() > revision);
    let prop = world.prop(id).unwrap();
    let hull = prop.hulls()[0];
    // The collision hull is where the drawn model says: the model's middle goes where the hull's does.
    let model = prop.model_transform.transform_point3(Vec3::ZERO);
    assert!(
        (model - hull.position).length() < 1e-4,
        "{model} {}",
        hull.position
    );
    assert!(hull.position.distance(before.position) > 0.001);
    assert!(!prop.model_transform.abs_diff_eq(drawn, 1e-4));
    let swing = *prop.hung().unwrap();
    assert!((swing.carry(&before).position - hull.position).length() < 1e-4);
    // And the position and rotation the snapshot and the readers see.
    assert!(prop.position.distance(Vec3::new(0.0, 2.0, 0.0)) > 0.001);
    assert!(prop.rotation.angle_between(Quat::IDENTITY) > 1e-4);
    // Nobody on it: it swings on by itself and comes to rest.
    for _ in 0..60 * 100 {
        world.think_mechanisms(DT);
    }
    assert!(world.prop(id).unwrap().hung().unwrap().at_rest());
    assert!(
        world
            .prop(id)
            .unwrap()
            .model_transform
            .abs_diff_eq(drawn, 1e-4)
    );
}

#[test]
fn the_carried_player_goes_with_the_swing_as_he_does_with_a_lift() {
    use ss2_physics::controller::{WalkConfig, WalkInput, Walker};
    use ss2_physics::query::QueryWorld;
    let (mut world, id) = swing_world();
    let mut physics = QueryWorld::new();
    physics.set_dynamic(world.colliders());
    let walk = WalkConfig::default();
    let gravity = Vec3::new(0.0, -30.0, 0.0);
    let mut walker = Walker::new(Vec3::new(0.3, 2.15 + 1.0, 1.4));
    let (mut rider, mut door_rider) = (None, None);
    let mut landed = false;
    let mut most = 0.0f32;
    let mut sway = (f32::MAX, f32::MIN);
    for tick in 0..600 {
        // Once he stands, a shove (a hit, a blast) sets the whole swing going well past what a landing does.
        if tick == 90 {
            let prop = world.props.get_mut(&id).unwrap();
            let (swing, _, _) = prop.hung.as_mut().unwrap();
            swing.kick(Vec3::new(0.0, 2.0, 0.0), Vec3::Z * -8000.0, 625.0);
            assert!(swing.rate().abs() > 0.5, "{}", swing.rate());
        }
        world.think_mechanisms(DT);
        physics.set_dynamic(world.colliders());
        let stood = walker.grounded;
        let fall = walker.velocity.y;
        crate::play::carry_walker(
            &mut walker,
            &mut rider,
            &mut door_rider,
            &world,
            &walk,
            &physics,
            DT,
        );
        walker.step(&physics, &walk, gravity, &WalkInput::default(), DT);
        door_rider = world.door_rider_on(walker.ground_collider(), walker.position);
        crate::play::stand_on_hung(&walker, &mut world, stood, fall, gravity.y, DT);
        landed |= walker.grounded;
        if landed {
            assert!(
                walker.grounded,
                "tick {tick}: in the air at {}",
                walker.position
            );
            assert_eq!(walker.ground_collider(), Some(ColliderId(id.to_u64())));
            // His feet are on the plank's top where he stands.
            let top = world.prop(id).unwrap().hulls()[0];
            let up = top.rotation * Vec3::Y;
            let local = top.rotation.inverse() * (walker.position - top.position);
            assert!(
                (local.y - 0.15).abs() < 0.06,
                "tick {tick}: {local} on {up}"
            );
            assert!(local.x.abs() < 2.0 && local.z.abs() < 2.0);
        }
        most = most.max(hung_angle(&world, id).abs());
        if tick > 90 {
            sway = (sway.0.min(walker.position.z), sway.1.max(walker.position.z));
        }
    }
    assert!(landed && most > 0.3, "{most}");
    assert!(sway.1 - sway.0 > 2.0, "he went with it: {sway:?}");
}

#[test]
fn a_swing_still_in_a_team_s_session_ignores_landings_and_comes_back_to_rest() {
    let (mut world, id) = swing_world();
    stood_on(&mut world, id, Vec3::new(0.0, 2.15, 1.5), 30);
    assert!(hung_angle(&world, id).abs() > 1e-4);
    world.set_hung_still(true);
    world.think_mechanisms(DT);
    assert_eq!(hung_angle(&world, id), 0.0, "put back at once");
    let drawn = world.prop(id).unwrap().model_transform;
    assert!(drawn.abs_diff_eq(Mat4::from_translation(Vec3::new(0.0, 2.0, 0.0)), 1e-5));
    stood_on(&mut world, id, Vec3::new(0.0, 2.15, 1.5), 120);
    assert_eq!(hung_angle(&world, id), 0.0);
    // 0.1.4 has it still and so has a guest: what it sends is the level's pose.
    let hull = world.prop(id).unwrap().hulls()[0];
    assert!(hull.position.abs_diff_eq(Vec3::new(0.0, 2.0, 0.0), 1e-5));
    world.set_hung_still(false);
    stood_on(&mut world, id, Vec3::new(0.0, 2.15, 1.5), 30);
    assert!(
        hung_angle(&world, id).abs() > 1e-4,
        "alone again, it swings"
    );
}

#[test]
fn a_save_holds_the_swing_and_an_older_save_gets_it_from_the_level() {
    let (mut world, id) = swing_world();
    stood_on(&mut world, id, Vec3::new(0.0, 2.15, 1.5), 45);
    let after_a_save = |world: &GameplayWorld| {
        let bytes = rmp_serde::to_vec_named(world).expect("encodes");
        let mut loaded: GameplayWorld = rmp_serde::from_slice(&bytes).expect("decodes");
        loaded.adopt_level_data(world);
        loaded
    };
    // Saved in mid-swing, the loaded world swings on as the other does, bit for bit.
    let mut loaded = after_a_save(&world);
    assert!(hung_angle(&loaded, id).abs() > 1e-4);
    for _ in 0..600 {
        world.think_mechanisms(DT);
        loaded.think_mechanisms(DT);
    }
    assert_eq!(
        rmp_serde::to_vec_named(&loaded).unwrap(),
        rmp_serde::to_vec_named(&world).unwrap()
    );
    // A save of 0.1.4 holds the prop as a weight of a ball joint, at rest, and no joint of a hinge.
    let (fresh, id) = swing_world();
    let mut old = fresh.clone();
    {
        let prop = old.props.get_mut(&id).unwrap();
        let centre = Vec3::new(0.0, 2.0, 0.0);
        prop.hung = None;
        prop.pendulum = Some((
            Pendulum::new(Vec3::new(0.0, 14.0, 0.0), centre).unwrap(),
            prop.position,
            prop.rotation,
        ));
    }
    old.prop_joints[0].hinge = None;
    let bytes = rmp_serde::to_vec_named(&old).unwrap();
    let mut loaded: GameplayWorld = rmp_serde::from_slice(&bytes).expect("decodes");
    assert!(loaded.prop(id).unwrap().hung().is_none());
    loaded.adopt_level_data(&fresh);
    let prop = loaded.prop(id).unwrap();
    assert!(prop.hung().is_some() && prop.pendulum.is_none());
    stood_on(&mut loaded, id, Vec3::new(0.0, 2.15, 1.5), 30);
    assert!(hung_angle(&loaded, id).abs() > 1e-4);
}

// ---- T09-917: the later states of a prop: what the walker is stopped by is where the prop is drawn ----

/// The first model of a prop and what its break leaves: boxes 2 and 1 high.
fn crate_and_remnant() -> [(&'static str, ModelDestruction); 2] {
    let remnant = ModelDestruction {
        max: Vec3::new(1.0, 1.0, 1.0),
        ..data(30, 0, Substitute::None)
    };
    [
        (CRATE, data(50, 0, Substitute::Model(BROKEN.into()))),
        (BROKEN, remnant),
    ]
}

/// The middle of the box of the one collider of the prop `id`, and where its model's origin is drawn.
fn collider_and_drawn(world: &GameplayWorld, id: EntityId) -> (Vec3, Vec3) {
    let prop = world.prop(id).unwrap();
    let own: Vec<_> = world
        .colliders()
        .into_iter()
        .filter(|c| c.id == prop.collider_id())
        .collect();
    assert_eq!(own.len(), 1, "one hull");
    (
        own[0].position,
        prop.drawn_transform().transform_point3(Vec3::ZERO),
    )
}

#[test]
fn a_prop_a_spawner_makes_later_is_solid_on_both_layers_where_it_is_drawn() {
    let (mut world, _) = world_with(&[], &[(CRATE, data(100, 0, Substitute::None))]);
    let template = prop(200, [50.0, 0.0, 0.0]);
    let id = world
        .spawn_copy(&template, Vec3::new(7.0, 3.0, -2.0), [0.0, 0.0, 0.0, 1.0])
        .expect("the copy is made");
    let mut copy = world.props.remove(&id).expect("a prop");
    world.fit_prop(&mut copy);
    world.props.insert(id, copy);
    let colliders = world.colliders();
    assert_eq!(colliders.len(), 1);
    assert_eq!(colliders[0].layers, FIXED_LAYERS, "the walker's layer too");
    assert!(colliders[0].layers.0 & Layers::PLATFORM.0 != 0);
    let (hull, drawn) = collider_and_drawn(&world, id);
    assert_eq!(drawn, Vec3::new(7.0, 3.0, -2.0));
    assert_eq!(hull, Vec3::new(7.0, 4.0, -2.0), "the box round the model");
    let at = dropped(&world, Vec3::new(7.2, 9.0, -2.2));
    assert!((at.y - 5.0).abs() < 0.05, "stands on the copy: {at}");
}

#[test]
fn what_a_broken_prop_leaves_is_solid_where_it_is_drawn_and_nothing_when_it_is_gone() {
    let (mut world, ids) = world_with(&[prop(1, [4.0, 0.0, 0.0])], &crate_and_remnant());
    assert!((dropped(&world, Vec3::new(4.0, 6.0, 0.0)).y - 2.0).abs() < 0.05);
    pellets(&mut world, ids[0], 1, 60.0);
    assert_eq!(world.sync_deaths(), 1);
    let p = world.prop(ids[0]).unwrap();
    assert_eq!(
        p.model_path.as_deref(),
        Some(BROKEN),
        "the remnant is drawn"
    );
    assert_eq!(world.colliders()[0].layers, FIXED_LAYERS);
    // The player no longer stands at the old height: the remnant is half as high, and that is solid.
    let at = dropped(&world, Vec3::new(4.0, 6.0, 0.0));
    assert!(
        (at.y - 1.0).abs() < 0.05,
        "on the remnant, not in the air: {at}"
    );
    // The last phase goes: no collider, and the player falls past where it was.
    world.think_mechanisms(1.0);
    pellets(&mut world, ids[0], 1, 31.0);
    assert_eq!(world.sync_deaths(), 1);
    assert!(world.colliders().is_empty());
    assert!(
        dropped(&world, Vec3::new(4.0, 6.0, 0.0)).y < -5.0,
        "nothing left to stand on"
    );
}

#[test]
fn a_prop_moved_before_it_breaks_leaves_its_remnant_where_it_lay() {
    let (mut world, ids) = world_with(&[prop(1, [0.0, 0.0, 0.0])], &crate_and_remnant());
    world
        .props
        .get_mut(&ids[0])
        .unwrap()
        .shift(Vec3::new(5.0, 3.0, 1.0));
    pellets(&mut world, ids[0], 1, 60.0);
    world.sync_deaths();
    let (hull, drawn) = collider_and_drawn(&world, ids[0]);
    assert_eq!(drawn, Vec3::new(5.0, 3.0, 1.0));
    assert_eq!(
        hull,
        Vec3::new(5.0, 3.5, 1.0),
        "the remnant's box, at the model"
    );
}

#[test]
fn a_prop_in_the_hands_is_no_collider_and_is_one_again_where_it_is_put_down() {
    let (mut world, ids) = world_with(&[prop(1, [0.0, 0.0, 0.0])], &crate_and_remnant());
    assert!(world.take_prop(ids[0]));
    assert!(world.colliders().is_empty(), "it hangs in the hands");
    world
        .props
        .get_mut(&ids[0])
        .unwrap()
        .shift(Vec3::new(2.0, 1.5, 0.0));
    assert!(world.colliders().is_empty());
    assert!(world.release_prop(Vec3::ZERO));
    let (hull, drawn) = collider_and_drawn(&world, ids[0]);
    assert_eq!(drawn, Vec3::new(2.0, 1.5, 0.0));
    assert_eq!(hull, Vec3::new(2.0, 2.5, 0.0), "put down where it is drawn");
    assert_eq!(world.colliders()[0].layers, FIXED_LAYERS);
}

#[test]
fn a_save_gives_the_broken_and_the_moved_prop_their_collision_back() {
    let (mut world, ids) = world_with(
        &[prop(1, [4.0, 0.0, 0.0]), prop(2, [10.0, 0.0, 0.0])],
        &crate_and_remnant(),
    );
    world
        .props
        .get_mut(&ids[1])
        .unwrap()
        .shift(Vec3::new(0.0, 6.0, 3.0));
    pellets(&mut world, ids[0], 1, 60.0);
    world.sync_deaths();
    let bytes = rmp_serde::to_vec_named(&world).expect("encodes");
    let mut loaded: GameplayWorld = rmp_serde::from_slice(&bytes).expect("decodes");
    loaded.adopt_level_data(&world);
    assert_eq!(loaded.colliders(), world.colliders());
    for id in &ids {
        let (hull, drawn) = collider_and_drawn(&loaded, *id);
        let model = loaded.prop(*id).unwrap().model_path.clone();
        let height = if model.as_deref() == Some(BROKEN) {
            0.5
        } else {
            1.0
        };
        assert_eq!(hull, drawn + Vec3::new(0.0, height, 0.0), "{model:?}");
    }
}

/// A weight on a cable that a boss has shoved, and has swung, then breaks: what is left is where it is drawn.
#[test]
fn a_swinging_weight_that_breaks_leaves_a_remnant_solid_where_it_is_drawn() {
    let joint = Record {
        placement: Some(Transform::from_translation([0.0, 12.0, 0.0])),
        ..Record::new(50, "CTestJointEntity")
    }
    .member("CTestJointEntity", "3", RecordValue::Ref(Some(1)))
    .member("CTestJointEntity", "5", RecordValue::Ref(None));
    let (mut world, ids) = world_with(&[prop(1, [0.0, 0.0, 0.0]), joint], &crate_and_remnant());
    world.set_gravity(Vec3::new(0.0, -30.0, 0.0));
    world.props.get_mut(&ids[0]).unwrap().mass = 625.0;
    world.hang_weights();
    assert!(world.prop(ids[0]).unwrap().pendulum.is_some(), "a weight");
    // A boss's shove: the weight swings.
    if let Some((pendulum, _, _)) = world.props.get_mut(&ids[0]).unwrap().pendulum.as_mut() {
        pendulum.shove(Vec3::new(1.5, 0.0, 0.0), 1.0 / 60.0);
    }
    for _ in 0..20 {
        world.think_mechanisms(1.0 / 60.0);
    }
    let (hull, drawn) = collider_and_drawn(&world, ids[0]);
    let before = world.prop(ids[0]).unwrap().drawn_transform();
    assert!(drawn.x.abs() > 0.05, "it has swung: {drawn}");
    // Its hull is the model's box, where the model is drawn.
    let centre = before.transform_point3(Vec3::new(0.0, 1.0, 0.0));
    assert!(hull.distance(centre) < 0.05, "{hull} against {centre}");
    // It breaks while it swings.
    pellets(&mut world, ids[0], 1, 60.0);
    world.sync_deaths();
    for _ in 0..3 {
        world.think_mechanisms(1.0 / 60.0);
    }
    let (hull, _) = collider_and_drawn(&world, ids[0]);
    let drawn = world.prop(ids[0]).unwrap().drawn_transform();
    let centre = drawn.transform_point3(Vec3::new(0.0, 0.5, 0.0));
    assert!(
        hull.distance(centre) < 0.05,
        "{hull} against the drawn {centre}"
    );
}

/// The same for a body on a hinge of the level that a player sets swinging (the swing of `1_6_inside_temple` is not
/// breakable: this is for what a mod or a later level may hang so).
#[test]
fn a_swing_that_breaks_while_it_swings_leaves_a_remnant_solid_where_it_is_drawn() {
    let (mut world, id) = swing_world();
    world.test_give_substitute(id, Vec3::ZERO, Vec3::new(1.0, 0.15, 1.0));
    stood_on(&mut world, id, Vec3::new(0.0, 2.15, 1.5), 45);
    assert!(hung_angle(&world, id).abs() > 1e-4, "it swings");
    assert!(world.break_prop(id, false));
    world.sync_deaths();
    for _ in 0..30 {
        world.think_mechanisms(DT);
    }
    let prop = world.prop(id).unwrap();
    assert!(
        prop.model_path
            .as_deref()
            .is_some_and(|p| p.ends_with(".broken"))
    );
    let (hull, drawn) = collider_and_drawn(&world, id);
    assert!(
        hull.distance(drawn) < 0.05,
        "{hull} against the drawn {drawn}"
    );
}

/// A co-op guest's copy of a prop the host has moved and broken: the collision the guest's own walker meets is where
/// the model is (the guest predicts his walking against his own copy).
#[test]
fn a_guest_s_copy_of_a_moved_and_broken_prop_is_solid_where_the_host_has_it() {
    let (mut world, ids) = world_with(&[prop(1, [4.0, 0.0, 0.0])], &crate_and_remnant());
    // The host says: one break done, and the model lies at (6, 0, 5), turned a quarter about Y.
    let to = Mat4::from_rotation_translation(
        Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        Vec3::new(6.0, 0.0, 5.0),
    );
    let mut copy = world.props.remove(&ids[0]).unwrap();
    assert!(world.catch_up_substitute(&mut copy, 1));
    copy.follow(to);
    world.props.insert(ids[0], copy);
    let (hull, drawn) = collider_and_drawn(&world, ids[0]);
    assert_eq!(
        world.prop(ids[0]).unwrap().model_path.as_deref(),
        Some(BROKEN)
    );
    assert!(drawn.distance(Vec3::new(6.0, 0.0, 5.0)) < 1e-4, "{drawn}");
    assert!(
        hull.distance(Vec3::new(6.0, 0.5, 5.0)) < 1e-3,
        "the remnant's box, {hull}"
    );
    assert_eq!(world.colliders()[0].layers, FIXED_LAYERS);
    // And one the host has in a hand is nobody's collider on the guest.
    world.props.get_mut(&ids[0]).unwrap().held_elsewhere = true;
    assert!(world.colliders().is_empty());
}

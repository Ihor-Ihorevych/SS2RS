use ss2_core::math::Vec3;
use ss2_physics::query::{QueryFilter, QueryWorld, SpatialQuery};
use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::*;
use crate::projectile::DamageType;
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
        min: Vec3::new(-1.0, 0.0, -1.0),
        max: Vec3::new(1.0, 2.0, 1.0),
        custom: Some(Custom {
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
fn a_prop_whose_model_has_no_destruction_data_is_unhurtable() {
    let (mut world, ids) = world_with(&[prop(1, [0.0; 3])], &[]);
    pellets(&mut world, ids[0], 50, 100.0);
    assert_eq!(world.sync_deaths(), 0);
    assert_eq!(world.prop_count(), 1);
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
    world.prop_action(&ids[..1], "DestroyOnePhase", &[]);
    assert!(!world.prop(ids[0]).unwrap().present());
    world.prop_action(&ids[1..], "DestroyOnePhase", &[MacroValue::Int(1)]);
    assert!(
        !world.prop(ids[1]).unwrap().present(),
        "every phase at once"
    );
    assert_eq!(world.prop_count(), 0);
}

//! Data-gated: spawn every entity record of two retail worlds, and reflect an `.ep` record
//! (skips without `SS2_DATA_DIR`). Run with `--nocapture` to see the counts.

use std::collections::BTreeMap;

use ss2_format_ep::{EntityParams, ParamObject, ParamValue};
use ss2_sim::reflect::{ClassDesc, PropertyDesc, PropertyType, PropertyValue};
use ss2_sim::wld_records::world_records;
use ss2_sim::{
    ClassSpec, Classes, EntityModel, MemberKey, Record, RecordMember, RecordValue, World,
};
use ss2_vfs::{Vfs, VfsPath};

const DOCKING_BAY: &str = "Content/SeriousSam2/Levels/Multiplayer/DM_DockingBay/DockingBay.wld";
const VILLAGE: &str = "Content/SeriousSam2/Levels/01_MDigBo/1_3_Village/1_3_Village.wld";
const BRANCHESTER: &str =
    "Content/SeriousSam2/Levels/02_Magnor/2_3_Branchester/2_3_Branchester.wld";

/// A few engine-side classes with bindings to the record header (`wld-root.md`): the editor
/// name, the serial and, for the world and chapter info entities, the chapter chain
/// (`mechanism-classes-world-info.md`). Every other class is left unregistered on purpose.
fn classes() -> Classes {
    let mut c = Classes::new();
    let base = |name: &str| {
        ClassDesc::new(name)
            .property(PropertyDesc::new("name", PropertyType::Text))
            .property(PropertyDesc::new("serial", PropertyType::U32))
    };
    let bind = |spec: ClassSpec| {
        spec.bind("name", MemberKey::named("CEntityProperties", "4"))
            .bind("serial", MemberKey::named("CEntity", "1"))
    };
    c.register(
        bind(ClassSpec::new(base("CWorldInfoEntity").property(
            PropertyDesc::new("first_chapter", PropertyType::Entity),
        )))
        .bind("first_chapter", MemberKey::named("CWorldInfoEntity", "2")),
    )
    .unwrap();
    c.register(
        bind(ClassSpec::new(base("CChapterInfoEntity").property(
            PropertyDesc::new("next_chapter", PropertyType::Entity),
        )))
        .bind("next_chapter", MemberKey::named("CChapterInfoEntity", "2")),
    )
    .unwrap();
    for name in [
        "CStaticModelEntity",
        "CSpawnMarkerEntity",
        "CPointLightEntity",
    ] {
        c.register(bind(ClassSpec::new(base(name)))).unwrap();
    }
    c
}

fn read(vfs: &dyn Vfs, path: &str) -> Vec<u8> {
    vfs.read(&VfsPath::new(path).unwrap()).unwrap()
}

/// Spawn every record of a world and check the report; returns the records and the model.
fn spawn_world(vfs: &dyn Vfs, path: &str) -> (Vec<Record>, EntityModel) {
    let records = world_records(&read(vfs, path)).unwrap();
    let mut m = EntityModel::simple(classes(), 60);
    let report = m.spawn_records(&records);
    let with_parent = records.iter().filter(|r| r.parent.is_some()).count();
    println!("{path}: {} records", records.len());
    for (class, n) in &report.per_class {
        let unknown = if report.unknown.contains_key(class) {
            "  (placeholder)"
        } else {
            ""
        };
        println!("  {n:6}  {class}{unknown}");
    }
    println!(
        "  unknown classes: {} ({} records); members set {}, missing {}, unfit {}; refs unresolved {}; parents linked {}, missing {}",
        report.unknown.len(),
        report.unknown.values().sum::<usize>(),
        report.members_set,
        report.members_missing,
        report.members_unfit,
        report.refs_unresolved,
        report.parents_linked,
        report.parents_missing
    );
    assert_eq!(report.refused, 0);
    assert_eq!(report.entities.len(), records.len());
    assert_eq!(m.world().len(), records.len(), "every record is an entity");
    assert_eq!(report.per_class.values().sum::<usize>(), records.len());
    let known: usize = report
        .per_class
        .iter()
        .filter(|(c, _)| !report.unknown.contains_key(*c))
        .map(|(_, n)| n)
        .sum();
    assert_eq!(
        known + report.unknown.values().sum::<usize>(),
        records.len()
    );
    assert_eq!(
        report.members_unfit, 0,
        "every bound member has the property's type"
    );
    assert_eq!(
        report.refs_unresolved, 0,
        "the chapter chain points at entities of the world"
    );
    assert_eq!(report.parents_linked + report.parents_missing, with_parent);
    // A few ticks of lifecycle over the whole world (all inert here) change nothing.
    for t in 0..3 {
        m.tick(&ss2_sim::TickContext {
            tick: t,
            tick_hz: 60,
        });
    }
    assert_eq!(m.world().len(), records.len());
    (records, m)
}

#[test]
fn every_entity_record_of_two_worlds_spawns() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();

    // DockingBay (wld-root.md's worked example): a world info, a static model, a chapter info,
    // serials 0, 1, 2.
    let (records, m) = spawn_world(&vfs, DOCKING_BAY);
    let names: Vec<&str> = records.iter().map(|r| r.class.as_str()).collect();
    assert_eq!(
        names,
        [
            "CWorldInfoEntity",
            "CStaticModelEntity",
            "CChapterInfoEntity"
        ]
    );
    let ids = m.entities();
    for (i, &e) in ids.iter().enumerate() {
        assert_eq!(m.get(e, "serial").unwrap(), PropertyValue::U32(i as u32));
    }
    assert_eq!(
        m.get(ids[1], "name").unwrap(),
        PropertyValue::Text("StaticModel001".into())
    );
    assert_eq!(
        m.get(ids[0], "first_chapter").unwrap(),
        PropertyValue::Entity(ids[2]),
        "the world info names the chapter info entity"
    );
    let chapter = m.world_transform(ids[2]).unwrap();
    println!("DockingBay chapter info record placement: {chapter:?}");
    // wld-root.md: the chapter info entity's top aspect is at world (22.4866, 0, 30.4261).
    let [x, y, z] = chapter.translation;
    assert!(
        (x - 22.4866).abs() < 1e-3 && y.abs() < 1e-3 && (z - 30.4261).abs() < 1e-3,
        "{chapter:?}"
    );

    // A campaign world: thousands of records of dozens of classes, most of them placeholders.
    let (records, m) = spawn_world(&vfs, BRANCHESTER);
    assert!(records.len() > 500);
    let spawners = records
        .iter()
        .filter(|r| r.class == "SSpawnerEntity")
        .count();
    assert!(spawners > 0, "record-less spawners are spawned too");
    // A child record's placement is relative to its parent record: a static model's world
    // placement read from its renderable by ss2-format-wld (`CAspect.7`) equals the spawned
    // entity's world transform, the parent's world × the record's placement.
    let wld = ss2_format_wld::World::from_bytes(&read(&vfs, BRANCHESTER)).unwrap();
    let by_serial: BTreeMap<u32, ss2_sim::EntityId> = m
        .entities()
        .into_iter()
        .filter_map(|e| match m.get(e, "serial") {
            Ok(PropertyValue::U32(s)) => Some((s, e)),
            _ => None,
        })
        .collect();
    let (mut children, mut matched) = (0, 0);
    for sm in &wld.static_models {
        let e = by_serial[&sm.serial];
        if m.parent_of(e).unwrap().is_none() {
            continue;
        }
        children += 1;
        let t = m.world_transform(e).unwrap().translation;
        let d = (0..3)
            .map(|i| (t[i] - sm.translation[i]).abs())
            .fold(0.0, f32::max);
        matched += usize::from(d < 1e-2);
    }
    println!(
        "branchester: {matched} of {children} child static models at their renderable's world placement"
    );
    assert!(children > 0);
    assert_eq!(matched, children);

    // Spawning is deterministic: the same records give the same handles and placements.
    let mut again = EntityModel::simple(classes(), 60);
    again.spawn_records(&records);
    assert_eq!(again.entities(), m.entities());
    for e in m.entities() {
        let a = m.world_transform(e).unwrap();
        let b = again.world_transform(e).unwrap();
        assert_eq!(
            a.translation.map(f32::to_bits),
            b.translation.map(f32::to_bits)
        );
    }
}

fn param_value(v: &ParamValue) -> RecordValue {
    match v {
        ParamValue::Int(i) => RecordValue::Int(*i),
        ParamValue::Float(f) => RecordValue::Float(*f),
        ParamValue::Ident(s) | ParamValue::Text(s) => RecordValue::Text(s.clone()),
        ParamValue::Enum { value, .. } => RecordValue::Int(i64::from(*value)),
        ParamValue::Null => RecordValue::Ref(None),
        ParamValue::File(p) => RecordValue::File(p.clone()),
        ParamValue::Object(o) => RecordValue::Struct(param_members(o)),
        ParamValue::List(l) => RecordValue::List(l.iter().map(param_value).collect()),
        ParamValue::Bytes(b) => {
            RecordValue::List(b.iter().map(|&x| RecordValue::Int(x.into())).collect())
        }
    }
}

fn param_members(o: &ParamObject) -> Vec<RecordMember> {
    o.members
        .iter()
        .map(|m| RecordMember::new(&m.owner, &m.name, param_value(&m.value)))
        .collect()
}

/// The `.ep` a puppet of the village links to (`wld-entities.md`, "Links to `.ep` files"): its
/// root object as a record, reflected into a class built from its own scalar members.
#[test]
fn an_ep_record_is_reflected_by_name_and_position() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let records = world_records(&read(&vfs, VILLAGE)).unwrap();
    let ep_path = records
        .iter()
        .flat_map(|r| &r.members)
        .find_map(|m| match (&m.name[..], &m.value) {
            ("ep_pppPuppetParams", RecordValue::File(p)) => Some(p.clone()),
            _ => None,
        })
        .expect("a puppet of the village links an .ep");
    let ep = EntityParams::from_bytes(&read(&vfs, &ep_path)).unwrap();
    let record = Record {
        members: param_members(&ep.root),
        ..Record::new(1, &ep.root.class)
    };

    // One property per scalar member, bound by qualified name, plus each class's first member
    // bound by position.
    let mut desc = ClassDesc::new(&ep.root.class);
    let mut bindings = Vec::new();
    let mut expected = BTreeMap::new();
    for (i, m) in record.members.iter().enumerate() {
        let ty = match m.value {
            RecordValue::Int(_) => PropertyType::I32,
            RecordValue::Float(_) => PropertyType::F32,
            RecordValue::Text(_) | RecordValue::File(_) => PropertyType::Text,
            _ => continue,
        };
        if let RecordValue::Int(v) = m.value
            && i32::try_from(v).is_err()
        {
            continue;
        }
        let name = format!("p{i}");
        desc = desc.property(PropertyDesc::new(&name, ty));
        let first_of_owner = record.members.iter().position(|x| x.owner == m.owner) == Some(i);
        let key = if first_of_owner {
            MemberKey::at(&m.owner, 0)
        } else {
            MemberKey::named(&m.owner, &m.name)
        };
        // A name declared twice by one class is reached by the first; skip later twins.
        if !first_of_owner && record.find(&key) != Some(&m.value) {
            continue;
        }
        bindings.push((name.clone(), key));
        expected.insert(name, m.value.clone());
    }
    let mut spec = ClassSpec::new(desc);
    for (name, key) in bindings {
        spec = spec.bind(&name, key);
    }
    let mut c = Classes::new();
    c.register(spec).unwrap();
    let mut m = EntityModel::simple(c, 60);
    let report = m.spawn_records(std::slice::from_ref(&record));
    println!(
        "{ep_path}: class {} with {} members, {} scalar members reflected",
        ep.root.class,
        record.members.len(),
        expected.len()
    );
    assert!(expected.len() >= 3);
    assert_eq!(report.members_set, expected.len());
    assert_eq!((report.members_missing, report.members_unfit), (0, 0));
    let e = report.entities[0].1.unwrap();
    for (name, value) in expected {
        let got = m.get(e, &name).unwrap();
        let want = match value {
            RecordValue::Int(v) => PropertyValue::I32(v as i32),
            RecordValue::Float(f) => PropertyValue::F32(f as f32),
            RecordValue::Text(s) | RecordValue::File(s) => PropertyValue::Text(s),
            _ => unreachable!(),
        };
        assert!(got.same_bits(&want), "{name}: {got:?} != {want:?}");
    }
}

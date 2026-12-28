//! T09-886: a character placed with a model of its own is drawn and animated by that model, everything else about it is
//! its parameter file's, and a co-op guest sees the same though the host names only the file.

use ss2_sim::{Record, RecordValue};

use super::kind_hash;
use crate::entities::GameplayWorld;
use crate::entities::tests::{punch_hit, puppet_record};
use crate::model_clips::{own_model_params, params_file};

const FILE: &str = "Databases/Puppets/NPC/Native.ep";
const TOWNSMAN: &str = "Models/NPC/Townsman.mdl";

fn native(id: u32, own: Option<&str>) -> Record {
    let link = own.map_or(RecordValue::Ref(None), |m| RecordValue::File(m.into()));
    puppet_record(id, 100, 100, 0, 0)
        .member(
            "SPuppetEntity",
            "en_pppPuppetParams",
            RecordValue::File(FILE.into()),
        )
        .member("SPuppetEntity", "en_pmcInstanceModel", link)
}

fn spawner(owner: u32) -> Record {
    Record::new(100, "SSpawnerEntity")
        .member("SSpawnerEntity", "1", RecordValue::Int(1))
        .member("SSpawnerEntity", "2", RecordValue::Int(1))
        .member("SSpawnerEntity", "120", RecordValue::Ref(Some(owner)))
}

#[test]
fn the_name_of_an_own_model_ends_as_the_parameter_file_does() {
    let own = own_model_params(FILE, TOWNSMAN);
    assert_eq!(params_file(&own), FILE);
    assert_eq!(params_file(FILE), FILE);
    assert_eq!(own.rsplit('/').next(), Some("Native.ep"));
    let path = ss2_vfs::VfsPath::new(&own).expect("still a path");
    assert_eq!(params_file(path.as_str()), FILE.to_lowercase());
}

#[test]
fn a_character_placed_with_a_model_of_its_own_is_found_by_it() {
    let mut world = GameplayWorld::new();
    let made = world.spawn_records(&[native(1, Some(TOWNSMAN)), native(2, None)]);
    let of = |i: usize| world.puppet(made.entities[i].1.unwrap()).unwrap();
    assert_eq!(of(0).params_path.as_deref(), Some(FILE));
    assert_eq!(
        of(0).model_params(),
        Some(own_model_params(FILE, TOWNSMAN).as_str())
    );
    assert_eq!(of(1).model_params(), Some(FILE));
    // Both are read before the level begins.
    let kinds: Vec<String> = world.puppet_kinds().into_iter().map(|(p, _)| p).collect();
    assert!(kinds.contains(&FILE.to_owned()) && kinds.contains(&own_model_params(FILE, TOWNSMAN)));
}

#[test]
fn a_guest_sees_the_own_model_of_what_the_host_s_spawner_made_and_of_its_body() {
    let level = [spawner(200), native(200, Some(TOWNSMAN))];
    let own = own_model_params(FILE, TOWNSMAN);
    let mut host = GameplayWorld::new();
    let first = host.spawn_records(&level).entities[0].1.unwrap();
    let man = host.trigger_spawner_spawn_one(first).expect("made");
    assert_eq!(host.puppet(man).unwrap().model_params(), Some(own.as_str()));

    let mut guest = GameplayWorld::new();
    guest.set_replica_mode(true);
    guest.spawn_records(&level);
    let told = host.replica_capture();
    // The host says the kind it always said: a guest of an older version finds the same template.
    let net = told.puppets.iter().find(|p| p.id == man).unwrap();
    assert_eq!(net.kind, kind_hash(FILE));
    assert_eq!(guest.replica_apply(&told), 0);
    let here = guest.replica_local_id(man.to_u64());
    assert_eq!(
        guest.puppet(here).unwrap().model_params(),
        Some(own.as_str())
    );

    for target in host.damage_targets_mut() {
        target.receive_damage(punch_hit(1.0e6));
    }
    host.sync_deaths();
    let body = |world: &GameplayWorld| {
        let of_the_man = world.corpses().find(|c| c.entity == man);
        of_the_man.expect("a body").params_path.clone()
    };
    assert_eq!(body(&host).as_deref(), Some(own.as_str()));
    let told = host.replica_capture();
    assert!(
        told.corpses
            .iter()
            .all(|c| c.params_path.as_deref() == Some(FILE))
    );
    guest.replica_apply(&told);
    assert_eq!(body(&guest).as_deref(), Some(own.as_str()));
    assert_eq!(guest.replica_own_model(man.to_u64()), Some(own));
    assert_eq!(guest.replica_own_model(first.to_u64()), None);
}

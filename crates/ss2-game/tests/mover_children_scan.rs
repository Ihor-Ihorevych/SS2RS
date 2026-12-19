//! Data-gated, ignored survey (T09-690): which entity classes have a parent chain that reaches a
//! mover, per level, and which classes hang under other moving parents. It prints and asserts
//! nothing:
//! `cargo test -p ss2-game --release --test mover_children_scan -- --ignored --nocapture`.
//! `SCAN_PARENTS=1` adds the table of every (child class, direct parent class) pair that is not a
//! mover; `SCAN_NAMES=<class>` lists the editor names of one class under a mover.

use std::collections::BTreeMap;

use ss2_sim::Record;
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;

/// (child class, parent class) -> (count, levels).
type Table = BTreeMap<(String, String), (usize, Vec<String>)>;

fn count(table: &mut Table, key: (String, String), level: &str) {
    let entry = table.entry(key).or_default();
    entry.0 += 1;
    if !entry.1.iter().any(|l| l == level) {
        entry.1.push(level.to_string());
    }
}

/// The class of the nearest mover among the parents of `record`.
fn mover_ancestor(
    records: &[Record],
    by_id: &BTreeMap<u32, &Record>,
    record: &Record,
) -> Option<String> {
    let mut up = record.parent;
    for _ in 0..records.len() {
        let parent = up.and_then(|p| by_id.get(&p))?;
        if parent.class.contains("Mover") || parent.class.contains("Rotator") {
            return Some(parent.class.clone());
        }
        up = parent.parent;
    }
    None
}

#[test]
#[ignore = "a survey of the retail levels; prints, asserts nothing"]
fn which_classes_hang_under_a_mover() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = discover_levels(&vfs).unwrap();
    let names_of = std::env::var("SCAN_NAMES").ok();
    let parents = std::env::var("SCAN_PARENTS").is_ok();
    let (mut under_mover, mut direct) = (Table::new(), Table::new());
    for info in &levels {
        let bytes = vfs.read(&info.wld).unwrap();
        let records = ss2_sim::wld_records::world_records(&bytes).unwrap();
        let by_id: BTreeMap<u32, &Record> = records.iter().map(|r| (r.id, r)).collect();
        for record in &records {
            if let Some(mover) = mover_ancestor(&records, &by_id, record) {
                if names_of.as_deref() == Some(record.class.as_str()) {
                    println!("  {} {} {:?}", info.id, record.class, record.name);
                }
                count(&mut under_mover, (record.class.clone(), mover), &info.id);
            }
            if let Some(parent) = record.parent.and_then(|p| by_id.get(&p)) {
                count(
                    &mut direct,
                    (record.class.clone(), parent.class.clone()),
                    &info.id,
                );
            }
        }
    }
    for ((class, mover), (n, levels)) in &under_mover {
        println!("{class:44} under {mover:24} x{n:4}  {}", levels.join(","));
    }
    if parents {
        for ((class, parent), (n, levels)) in &direct {
            if !parent.contains("Mover") {
                println!(
                    "PARENT {class:40} under {parent:32} x{n:4} in {} levels",
                    levels.len()
                );
            }
        }
    }
}

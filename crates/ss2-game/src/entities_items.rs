//! The pickup hulls of the item models (`crate::items` module docs): a child of `entities`.

use ss2_sim::{MemberKey, Record, RecordValue};
use ss2_vfs::{Vfs, VfsPath};

use super::GameplayWorld;
use crate::hull::Hull;

/// The model path a spawner's item template names.
fn template_model(record: &Record) -> Option<String> {
    ["en_strBodyPath"].iter().find_map(|name| {
        match record.find(&MemberKey::named("SBaseItemEntity", name)) {
            Some(RecordValue::File(p) | RecordValue::Text(p)) if !p.is_empty() => Some(p.clone()),
            _ => None,
        }
    })
}

impl GameplayWorld {
    /// Read the pickup hull of every item model the level's items and spawner templates name
    /// (the default mechanism's, [`Hull::from_model`]) and give it to the items; copies made
    /// later get it from the same cache. A model that cannot be read leaves its items the
    /// standard ball ([`crate::items::STANDARD_ITEM_HULL`]). Returns how many models gave a hull.
    /// Part of [`Self::resolve_enemy_attacks`], the resolve pass the app runs after loading.
    pub fn resolve_item_hulls(&mut self, vfs: &dyn Vfs) -> usize {
        let mut wanted: std::collections::BTreeSet<String> = self
            .items
            .values()
            .filter_map(|i| i.model_path.clone())
            .chain(
                self.spawner_setups
                    .values()
                    .filter_map(|s| template_model(&s.template)),
            )
            .collect();
        wanted.retain(|path| !self.item_hulls.contains_key(path));
        let read = |path: &str| vfs.read(&VfsPath::new(path).ok()?).ok();
        for path in wanted {
            if let Some(hull) = read(&path).and_then(|bytes| Hull::from_model(&bytes, &read)) {
                self.item_hulls.insert(path, hull);
            }
        }
        for item in self.items.values_mut() {
            if let Some(hull) = item
                .model_path
                .as_ref()
                .and_then(|p| self.item_hulls.get(p))
            {
                item.hull = *hull;
            }
        }
        self.item_hulls.len()
    }
}

//! What a developer's layers and `inspect` read of the world (roadmap T11-005). Nothing here
//! changes it.

use ss2_world::nav::NavMesh;

use super::GameplayWorld;

impl GameplayWorld {
    /// The level's navigation mesh, if it has one.
    #[must_use]
    pub fn nav_mesh(&self) -> Option<&NavMesh> {
        self.nav.as_ref().map(ss2_world::nav::NavGraph::mesh)
    }
}

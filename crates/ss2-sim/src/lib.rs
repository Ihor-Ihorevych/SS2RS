//! ss2-sim — entity model, fixed-step simulation and replication hooks (track T08)

pub mod bus;
pub mod entity;
pub mod model;
pub mod record;
pub mod reflect;
pub mod save;
pub mod scenario;
pub mod schedule;
pub mod think;
pub mod tick;
pub mod wld_macro;
pub mod wld_records;
pub mod world;

#[cfg(test)]
mod model_tests;

pub use bus::{Audience, BusConfig, BusError, EventBus, Outbox, Replicated};
pub use entity::{ClassId, EntityId};
pub use model::{
    Behavior, ClassError, ClassSpec, Classes, EntityModel, PLACEHOLDER_CLASS, SpawnReport,
    Transform,
};
pub use record::{MemberKey, Record, RecordMember, RecordValue};
pub use reflect::{
    ClassDesc, ClassRegistry, PropertyDesc, PropertyType, PropertyValue, RegistryError,
    ReplicationAttr, ReplicationMode,
};
pub use schedule::{Phase, Schedule, ScheduleError, Simulation, TickContext};
pub use think::{Think, ThinkQueue, due_tick_after};
pub use tick::{FrameTicks, TickConfig, TickConfigError, TickLoop};
pub use world::{Change, LifecycleEvent, SimpleWorld, World, WorldError};

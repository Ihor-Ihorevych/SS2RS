//! Entity records from the bytes of a `.wld` world (roadmap T08-002; specs `docs/re/wld-root.md`,
//! `wld-entities.md`, `ctsemeta-objects.md`).
//!
//! A world is a CTSEMETA object graph with one `CWorld` root. Its entity list (`CWorld.1`) holds
//! every entity; for each entity that has a serial, a **property record** in `CWorld.5` (an extra
//! record after `EDOB`) names it (`CEntityProperties.2`). [`world_records`] makes one [`Record`]
//! per entity of `CWorld.1`, **in that list's order**:
//!
//! * the class is the entity object's class (`CStaticModelEntity`, …);
//! * the members are the entity object's members (the runtime copy, `en_…`) followed by its
//!   property record's members (the editor data, `ep_…`), each qualified by its declaring class,
//!   base class first; spawners and the few other entities without a record have only the first;
//! * the id is the entity's object id, and a reference to a property record is rewritten to the
//!   object id of the entity it describes, so references between records resolve to entities;
//! * the parent is the record's parent record (`CEntityProperties.5`), the name `.4`, the
//!   placement `.3` (a `QuatVect`: rotation `(x, y, z, w)` and translation). The placement is
//!   **relative to the parent record** (world space for a record without a parent): checked on
//!   the retail data (`tests/spawn_install.rs`), where parent × placement equals the world
//!   placement of the entity's renderable (`CAspect.7`);
//! * identifiers become their text, references to other files ([`RecordValue::File`]) their path,
//!   enumerations and integers [`RecordValue::Int`].

use std::collections::BTreeMap;

use ss2_meta::{Container, Decoded, Object, Struct, Value};

use crate::model::Transform;
use crate::record::{Record, RecordMember, RecordValue};

/// Why a world's records could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WldRecordError(pub String);

impl std::fmt::Display for WldRecordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, ".wld entity records: {}", self.0)
    }
}

impl std::error::Error for WldRecordError {}

fn bad(what: impl Into<String>) -> WldRecordError {
    WldRecordError(what.into())
}

struct Reader<'a> {
    container: &'a Container<'a>,
    decoded: &'a Decoded,
    objects: BTreeMap<u32, &'a Object>,
    files: BTreeMap<u32, &'a str>,
    /// Property record object id → entity object id.
    entity_of_record: BTreeMap<u32, u32>,
}

impl Reader<'_> {
    fn member<'v>(&self, s: &'v Struct, owner: &str, name: &str) -> Option<&'v Value> {
        self.decoded.types.member(s, owner, name)
    }

    fn members(&self, s: &Struct) -> Vec<RecordMember> {
        let Some(layout) = self.decoded.types.members(s.type_id) else {
            return Vec::new();
        };
        layout
            .iter()
            .zip(&s.values)
            .map(|(m, v)| RecordMember::new(&m.owner_name, &m.name, self.value(v)))
            .collect()
    }

    fn reference(&self, id: Option<u32>) -> RecordValue {
        match id {
            Some(id) => match self.files.get(&id) {
                Some(path) => RecordValue::File((*path).to_string()),
                None => self.owned(id).unwrap_or_else(|| {
                    RecordValue::Ref(Some(*self.entity_of_record.get(&id).unwrap_or(&id)))
                }),
            },
            None => RecordValue::Ref(None),
        }
    }

    /// An object that is part of the data of what points at it (an ammunition list and its
    /// entries), read in its place.
    fn owned(&self, id: u32) -> Option<RecordValue> {
        let object = self.objects.get(&id)?;
        let class = self.decoded.types.type_name(object.type_id)?;
        matches!(class, "CAmmoItemContainer" | "CAmmoItem").then(|| self.value(&object.value))
    }

    fn value(&self, v: &Value) -> RecordValue {
        match v {
            Value::F32(f) => RecordValue::Float(f64::from(*f)),
            Value::F64(f) => RecordValue::Float(*f),
            Value::Ident(i) => {
                RecordValue::Text(self.container.ident(*i).unwrap_or("").to_string())
            }
            Value::Ref(id) => self.reference(*id),
            Value::String(s) => RecordValue::Text(s.clone()),
            Value::Struct(s) => RecordValue::Struct(self.members(s)),
            Value::List(items) => RecordValue::List(items.iter().map(|i| self.value(i)).collect()),
            Value::Bytes(b) => {
                RecordValue::List(b.iter().map(|&x| RecordValue::Int(x.into())).collect())
            }
            other => RecordValue::Int(other.as_i64().unwrap_or(0)),
        }
    }

    fn placement(&self, record: &Struct) -> Option<Transform> {
        let qv = self.member(record, "CEntityProperties", "3")?.as_struct()?;
        let rot = self.member(qv, "QuatVect", "1")?.as_struct()?;
        let pos = self.member(qv, "QuatVect", "2")?.as_struct()?;
        let f = |s: &Struct, owner: &str, n: &str| {
            self.member(s, owner, n)
                .and_then(Value::as_f64)
                .map(|v| v as f32)
        };
        Some(Transform::new(
            [
                f(rot, "Quaternion4f", "1")?,
                f(rot, "Quaternion4f", "2")?,
                f(rot, "Quaternion4f", "3")?,
                f(rot, "Quaternion4f", "4")?,
            ],
            [
                f(pos, "Vector3f", "1")?,
                f(pos, "Vector3f", "2")?,
                f(pos, "Vector3f", "3")?,
            ],
        ))
    }
}

/// A world file's container and objects, decoded once. A level load reads many things from one
/// world: each `*_in` function here takes this instead of parsing the bytes again.
pub struct ParsedWld<'a> {
    /// The file's container.
    pub container: Container<'a>,
    /// Its decoded objects.
    pub decoded: Decoded,
}

impl<'a> ParsedWld<'a> {
    /// Parse and decode `bytes`.
    ///
    /// # Errors
    /// When the bytes are not a container or its objects do not decode.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, WldRecordError> {
        let container = Container::parse(bytes).map_err(|e| bad(e.to_string()))?;
        let decoded = container.decode_objects().map_err(|e| bad(e.to_string()))?;
        Ok(Self { container, decoded })
    }
}

/// One [`Record`] per entity of the world in `bytes`, in the order of its entity list.
///
/// # Errors
/// When the bytes are not a world with one root.
pub fn world_records(bytes: &[u8]) -> Result<Vec<Record>, WldRecordError> {
    world_records_in(&ParsedWld::parse(bytes)?)
}

/// [`world_records`] of a world already decoded.
///
/// # Errors
/// As [`world_records`].
pub fn world_records_in(parsed: &ParsedWld<'_>) -> Result<Vec<Record>, WldRecordError> {
    let ParsedWld { container, decoded } = parsed;
    let objects: BTreeMap<u32, &Object> = decoded
        .objects
        .iter()
        .chain(&decoded.extra)
        .map(|o| (o.id, o))
        .collect();
    let files = container
        .external_objects
        .iter()
        .filter_map(|x| {
            let path = container.files.get(x.file_ref as usize)?;
            Some((x.object_id, path.path.as_ref()))
        })
        .collect();
    let class_of = |o: &Object| decoded.types.type_name(o.type_id).unwrap_or("");
    let mut roots = decoded.objects.iter().filter(|o| class_of(o) == "CWorld");
    let root = match (roots.next(), roots.next()) {
        (Some(r), None) => r,
        _ => return Err(bad("the file must have exactly one CWorld")),
    };
    let root = root
        .value
        .as_struct()
        .ok_or_else(|| bad("CWorld is not a structure"))?;
    let refs = |name: &str| -> Result<Vec<u32>, WldRecordError> {
        match decoded.types.member(root, "CWorld", name) {
            Some(Value::List(items)) => Ok(items.iter().filter_map(Value::as_ref_id).collect()),
            _ => Err(bad(format!("CWorld.{name} is not a list"))),
        }
    };
    let entity_list = refs("1")?;
    let record_list = refs("5")?;

    let mut reader = Reader {
        container,
        decoded,
        objects,
        files,
        entity_of_record: BTreeMap::new(),
    };
    let mut record_of_entity: BTreeMap<u32, &Struct> = BTreeMap::new();
    for rid in record_list {
        let s = reader
            .objects
            .get(&rid)
            .and_then(|o| o.value.as_struct())
            .ok_or_else(|| bad(format!("property record {rid} is missing")))?;
        if let Some(entity) = reader
            .member(s, "CEntityProperties", "2")
            .and_then(Value::as_ref_id)
        {
            reader.entity_of_record.insert(rid, entity);
            record_of_entity.insert(entity, s);
        }
    }

    let mut out = Vec::with_capacity(entity_list.len());
    for eid in entity_list {
        let object = reader
            .objects
            .get(&eid)
            .ok_or_else(|| bad(format!("entity {eid} is missing")))?;
        let entity = object
            .value
            .as_struct()
            .ok_or_else(|| bad(format!("entity {eid} is not a structure")))?;
        let mut record = Record::new(eid, class_of(object));
        record.members = reader.members(entity);
        if let Some(props) = record_of_entity.get(&eid) {
            record.members.extend(reader.members(props));
            record.name = reader
                .member(props, "CEntityProperties", "4")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            record.placement = reader.placement(props);
            record.parent = reader
                .member(props, "CEntityProperties", "5")
                .and_then(Value::as_ref_id)
                .and_then(|p| reader.entity_of_record.get(&p).copied());
        }
        out.push(record);
    }
    Ok(out)
}

/// The classes of the objects a spawner points at that are not entities (T09-075; spec
/// `docs/re/spawner-spawn-side.md`): formations, launchers, a multi-spawner's template list and a
/// spawn effect configuration.
pub const SPAWN_OBJECT_CLASSES: [&str; 10] = [
    "CLineFormation",
    "CVFormation",
    "CRectFormation",
    "CPieSliceFormation",
    "CMarkersFormation",
    "SRelativeRandomConeLauncher",
    "SMarkersLauncher",
    "CSpawnTemplateProvider",
    "CWeightedSpawnTemplate",
    "CSpawnEffectConfiguration",
];

/// The non-entity objects a spawner works with ([`SPAWN_OBJECT_CLASSES`]), as records keyed by
/// their object id: the id a spawner record's reference to them holds
/// (`SSpawnerProperties.12` the launcher, `.13` the formation, `ep_sfcSpawnEffectConfig`; a
/// multi-spawner's `SMultiSpawnerProperties.2` the template provider). References inside them are
/// read like [`world_records`]' own: a reference to a property record becomes the entity's id, a
/// file reference a path.
///
/// # Errors
/// When the file is not a world.
pub fn spawner_objects(bytes: &[u8]) -> Result<BTreeMap<u32, Record>, WldRecordError> {
    objects_of_classes(&ParsedWld::parse(bytes)?, &SPAWN_OBJECT_CLASSES)
}

/// [`spawner_objects`] of a world already decoded.
///
/// # Errors
/// As [`spawner_objects`].
pub fn spawner_objects_in(parsed: &ParsedWld<'_>) -> Result<BTreeMap<u32, Record>, WldRecordError> {
    objects_of_classes(parsed, &SPAWN_OBJECT_CLASSES)
}

/// The classes of the movers a tactic holds (`STacticEntity.en_hmcCharacterMover`, T09-046; spec
/// `docs/re/behavior-mover-classes.md`): the base `SMoveCharacter` and its 13 subclasses that
/// the worlds store (`CMCMarkersMovingOrdered` 755, `CMCCircleAroundFoe` 32, `CMCDontMove` 32 ...).
pub const MOVER_OBJECT_CLASSES: [&str; 19] = [
    "SMoveCharacter",
    "CMCTowardsFoe",
    "CMCDontMove",
    "CMCCircleAroundFoe",
    "CMCAwayFromFoe",
    "CMCPatternMoving",
    "CMCStayInArea",
    "CMCDummy",
    "CMCAirAttack",
    "CMCDiamond",
    "CMCMellon",
    "CMCMarkersMovingOrdered",
    "CMCMarkersMovingClosestToFoe",
    "CMCMarkersMovingRandom",
    // The graphs a pattern mover's members point at.
    "CValueGraph",
    "CLinearGraph",
    "CStepUpGraph",
    "CStepDownGraph",
    "CSineGraph",
];

/// The mover objects of a world ([`MOVER_OBJECT_CLASSES`]) as records keyed by their object id,
/// the id a tactic record's `en_hmcCharacterMover` (and a tactic property record's
/// `ep_hmcCharacterMover`) holds. References inside them are read like [`world_records`]' own;
/// a mover whose graph members point at graph objects keeps those as plain references.
///
/// # Errors
/// When the file is not a world.
pub fn mover_objects(bytes: &[u8]) -> Result<BTreeMap<u32, Record>, WldRecordError> {
    objects_of_classes(&ParsedWld::parse(bytes)?, &MOVER_OBJECT_CLASSES)
}

/// [`mover_objects`] of a world already decoded.
///
/// # Errors
/// As [`mover_objects`].
pub fn mover_objects_in(parsed: &ParsedWld<'_>) -> Result<BTreeMap<u32, Record>, WldRecordError> {
    objects_of_classes(parsed, &MOVER_OBJECT_CLASSES)
}

/// The non-entity objects of the given classes, keyed by object id (the shared walk of
/// [`spawner_objects`] and [`mover_objects`]).
fn objects_of_classes(
    parsed: &ParsedWld<'_>,
    classes: &[&str],
) -> Result<BTreeMap<u32, Record>, WldRecordError> {
    let ParsedWld { container, decoded } = parsed;
    let objects: BTreeMap<u32, &Object> = decoded
        .objects
        .iter()
        .chain(&decoded.extra)
        .map(|o| (o.id, o))
        .collect();
    let files = container
        .external_objects
        .iter()
        .filter_map(|x| {
            let path = container.files.get(x.file_ref as usize)?;
            Some((x.object_id, path.path.as_ref()))
        })
        .collect();
    let class_of = |o: &Object| decoded.types.type_name(o.type_id).unwrap_or("");
    let mut entity_of_record = BTreeMap::new();
    for o in decoded.objects.iter().chain(&decoded.extra) {
        if let Some(s) = o.value.as_struct()
            && let Some(entity) = decoded
                .types
                .member(s, "CEntityProperties", "2")
                .and_then(Value::as_ref_id)
        {
            entity_of_record.insert(o.id, entity);
        }
    }
    let reader = Reader {
        container,
        decoded,
        objects,
        files,
        entity_of_record,
    };
    let mut out = BTreeMap::new();
    for o in decoded.objects.iter().chain(&decoded.extra) {
        let class = class_of(o);
        if !classes.contains(&class) {
            continue;
        }
        let Some(s) = o.value.as_struct() else {
            continue;
        };
        let mut record = Record::new(o.id, class);
        record.members = reader.members(s);
        out.insert(o.id, record);
    }
    Ok(out)
}

/// Every spawned `SAnimatedMoverEntity`'s own animation set (roadmap T07-057; specs
/// `docs/re/door-mover-rules.md` section 8, `docs/re/mechanism-classes-movers.md` section 3,
/// `docs/re/ans.md`), keyed by the mover's own entity id (the same id [`world_records`] gives
/// that entity's [`Record::id`]).
///
/// `SAnimatedMoverProperties.10` (`ep_peacAnimConfig`) is a reference to a `CEntityAnimConfiguration`
/// object; its own `.1` names a `CAnimHost`; a `CAnimHost.1` is a list of `CAnimSetInstance`s,
/// stored by value, each naming one `CAnimSet` through its own `.1` — the exact chain `tools/re/door_mover_verify.py`
/// already walks for the data-gated counts of `docs/re/door-mover-rules.md` section 8 (its own
/// "648 animations in all", "every one of the 648 animations has exactly two envelopes"). A
/// `CAnimSet` found this way has the **same object shape** `.ans` files and `.mdl`-embedded sets
/// do (`ans.md`'s own "the data stores identifiers of animations", `CAnimation`/`CAnimEnvelope`
/// and the rest), so [`ss2_format_ans::AnimSet::from_object`] reads it unchanged — the only
/// difference is that a mover's own two envelopes (translation, rotation) target one bone named
/// `AnimatedMover`, not a skeleton (`door-mover-rules.md` section 8's own "sampled as one bone").
///
/// A mover whose chain does not resolve at any link (no `ep_peacAnimConfig`, an unexpected class,
/// a `CAnimSet` [`ss2_format_ans::AnimSet::from_object`] itself refuses) is simply absent from the
/// result — never an error: the data already has movers with no animation set at all (3 of 277,
/// `door-mover-rules.md` section 8's own data facts).
///
/// # Errors
/// [`WldRecordError`] if the bytes are not a `.wld` with exactly one `CWorld` object (the same
/// failure [`world_records`] would report for the same bytes).
pub fn mover_anim_sets(
    bytes: &[u8],
) -> Result<BTreeMap<u32, ss2_format_ans::AnimSet>, WldRecordError> {
    entity_anim_sets(&ParsedWld::parse(bytes)?, "SAnimatedMoverProperties", "10")
}

/// [`mover_anim_sets`] of a world already decoded.
///
/// # Errors
/// As [`mover_anim_sets`].
pub fn mover_anim_sets_in(
    parsed: &ParsedWld<'_>,
) -> Result<BTreeMap<u32, ss2_format_ans::AnimSet>, WldRecordError> {
    entity_anim_sets(parsed, "SAnimatedMoverProperties", "10")
}

/// Every spawned `SCameraEntity`'s own animation set (roadmap T09-080; `docs/re/cutscenes.md`),
/// keyed like [`mover_anim_sets`]: `SCameraProperties.10` is the same reference to a
/// `CEntityAnimConfiguration`, and its sets have the same shape (the camera's envelopes drive the
/// view instead of one bone). A camera whose chain does not resolve is absent from the result.
///
/// # Errors
/// As [`mover_anim_sets`].
pub fn camera_anim_sets(
    bytes: &[u8],
) -> Result<BTreeMap<u32, ss2_format_ans::AnimSet>, WldRecordError> {
    entity_anim_sets(&ParsedWld::parse(bytes)?, "SCameraProperties", "10")
}

/// [`camera_anim_sets`] of a world already decoded.
///
/// # Errors
/// As [`camera_anim_sets`].
pub fn camera_anim_sets_in(
    parsed: &ParsedWld<'_>,
) -> Result<BTreeMap<u32, ss2_format_ans::AnimSet>, WldRecordError> {
    entity_anim_sets(parsed, "SCameraProperties", "10")
}

/// The animation sets behind the `CEntityAnimConfiguration` that member `member` of every
/// property record of class `props_class` points to (the shared walk of [`mover_anim_sets`] and
/// [`camera_anim_sets`]).
fn entity_anim_sets(
    parsed: &ParsedWld<'_>,
    props_class: &str,
    member: &str,
) -> Result<BTreeMap<u32, ss2_format_ans::AnimSet>, WldRecordError> {
    let ParsedWld { container, decoded } = parsed;
    let objects: BTreeMap<u32, &Object> = decoded
        .objects
        .iter()
        .chain(&decoded.extra)
        .map(|o| (o.id, o))
        .collect();
    let class_of = |o: &Object| decoded.types.type_name(o.type_id).unwrap_or("");
    let mut roots = decoded.objects.iter().filter(|o| class_of(o) == "CWorld");
    let root = match (roots.next(), roots.next()) {
        (Some(r), None) => r,
        _ => return Err(bad("the file must have exactly one CWorld")),
    };
    let root = root
        .value
        .as_struct()
        .ok_or_else(|| bad("CWorld is not a structure"))?;
    let Some(Value::List(record_list)) = decoded.types.member(root, "CWorld", "5") else {
        return Err(bad("CWorld.5 is not a list"));
    };

    let ref_obj = |v: Option<&Value>| -> Option<&Object> {
        objects.get(&v.and_then(Value::as_ref_id)?).copied()
    };

    let mut out = BTreeMap::new();
    for rid in record_list {
        let Some(&props) = rid.as_ref_id().and_then(|id| objects.get(&id)) else {
            continue;
        };
        if class_of(props) != props_class {
            continue;
        }
        let Some(props) = props.value.as_struct() else {
            continue;
        };
        let Some(entity_id) = decoded
            .types
            .member(props, "CEntityProperties", "2")
            .and_then(Value::as_ref_id)
        else {
            continue;
        };
        let Some(cfg) = ref_obj(decoded.types.member(props, props_class, member)) else {
            continue;
        };
        let Some(cfg) = cfg.value.as_struct() else {
            continue;
        };
        let Some(host) = ref_obj(decoded.types.member(cfg, "CEntityAnimConfiguration", "1")) else {
            continue;
        };
        let Some(host) = host.value.as_struct() else {
            continue;
        };
        let Some(Value::List(instances)) = decoded.types.member(host, "CAnimHost", "1") else {
            continue;
        };
        let mut animations = Vec::new();
        let mut name = String::new();
        for inst in instances {
            // `CAnimHost.1` holds each `CAnimSetInstance` by value, not by reference.
            let Some(inst) = inst.as_struct() else {
                continue;
            };
            let Some(set_id) = decoded
                .types
                .member(inst, "CAnimSetInstance", "1")
                .and_then(Value::as_ref_id)
            else {
                continue;
            };
            if let Ok(set) = ss2_format_ans::AnimSet::from_object(container, decoded, set_id) {
                if name.is_empty() {
                    name = set.name;
                }
                animations.extend(set.animations);
            }
        }
        if !animations.is_empty() {
            out.insert(entity_id, ss2_format_ans::AnimSet { name, animations });
        }
    }
    Ok(out)
}

/// The entity each external joint of a world hangs on (T09-229), keyed by the joint entity's id
/// (the [`Record::id`] of its record): a `CTestJointEntity`'s renderable (`CTestJointEntity.8`, a
/// `CJointRenderable`) is an aspect whose parent aspect (`CAspect.1`) is a model renderable of
/// another entity (its `CAspect.5`), the palm a ball is tied to in `1_1_jungle`. The original
/// takes the joint away with that renderable when the entity's model breaks. A joint whose chain
/// does not resolve, or that hangs on nothing, is absent.
///
/// # Errors
/// When the file cannot be read as a set of objects.
pub fn joint_hosts(bytes: &[u8]) -> Result<BTreeMap<u32, u32>, WldRecordError> {
    joint_hosts_in(&ParsedWld::parse(bytes)?)
}

/// [`joint_hosts`] of a world already decoded.
///
/// # Errors
/// As [`joint_hosts`].
pub fn joint_hosts_in(parsed: &ParsedWld<'_>) -> Result<BTreeMap<u32, u32>, WldRecordError> {
    let ParsedWld { decoded, .. } = parsed;
    let objects: BTreeMap<u32, &Object> = decoded
        .objects
        .iter()
        .chain(&decoded.extra)
        .map(|o| (o.id, o))
        .collect();
    let class_of = |o: &Object| decoded.types.type_name(o.type_id).unwrap_or("");
    let member_ref = |o: &Object, owner: &str, name: &str| -> Option<u32> {
        decoded
            .types
            .member(o.value.as_struct()?, owner, name)
            .and_then(Value::as_ref_id)
    };
    let mut out = BTreeMap::new();
    for joint in decoded.objects.iter().chain(&decoded.extra) {
        if class_of(joint) != "CTestJointEntity" {
            continue;
        }
        let host = member_ref(joint, "CTestJointEntity", "8")
            .and_then(|r| objects.get(&r))
            .and_then(|renderable| member_ref(renderable, "CAspect", "1"))
            .and_then(|r| objects.get(&r))
            .and_then(|parent| member_ref(parent, "CAspect", "5"));
        if let Some(host) = host.filter(|&h| h != joint.id) {
            out.insert(joint.id, host);
        }
    }
    Ok(out)
}

/// The classes of the objects that name the riders a puppet is placed with
/// (`docs/re/puppet-carry-rides.md` 4): the list a puppet's `en_hcpInstanceMounts` (and a property
/// record's `ep_hcpInstanceMounts`) holds, and its entries.
pub const MOUNT_OBJECT_CLASSES: [&str; 2] = ["CCharacterMounts", "CCharacterMount"];

/// The mount lists of a world ([`MOUNT_OBJECT_CLASSES`]) as records keyed by object id.
///
/// # Errors
/// When the file is not a world.
pub fn mount_objects(bytes: &[u8]) -> Result<BTreeMap<u32, Record>, WldRecordError> {
    objects_of_classes(&ParsedWld::parse(bytes)?, &MOUNT_OBJECT_CLASSES)
}

/// [`mount_objects`] of a world already decoded.
///
/// # Errors
/// As [`mount_objects`].
pub fn mount_objects_in(parsed: &ParsedWld<'_>) -> Result<BTreeMap<u32, Record>, WldRecordError> {
    objects_of_classes(parsed, &MOUNT_OBJECT_CLASSES)
}

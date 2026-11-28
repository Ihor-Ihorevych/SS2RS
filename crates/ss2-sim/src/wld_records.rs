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
                None => RecordValue::Ref(Some(*self.entity_of_record.get(&id).unwrap_or(&id))),
            },
            None => RecordValue::Ref(None),
        }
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

/// One [`Record`] per entity of the world in `bytes`, in the order of its entity list.
pub fn world_records(bytes: &[u8]) -> Result<Vec<Record>, WldRecordError> {
    let container = Container::parse(bytes).map_err(|e| bad(e.to_string()))?;
    let decoded = container.decode_objects().map_err(|e| bad(e.to_string()))?;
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
        container: &container,
        decoded: &decoded,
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

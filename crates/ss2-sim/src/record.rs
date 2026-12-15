//! Entity records: the design data an entity is spawned from, and how class properties are read from
//! it (roadmap T08-002).
//!
//! A [`Record`] is engine-generic: a class name and a list of **qualified members** (the class that
//! declares the member, the member name, a [`RecordValue`]), base class first, which is the shape of
//! both a CTSEMETA object of a `.wld` (`docs/re/wld-root.md`, `wld-entities.md`: the entity object
//! followed by its property record) and the root object of an `.ep` file (`docs/re/ep.md`:
//! `ss2_format_ep::ParamObject`). [`crate::wld_records`] makes records from a world's bytes.
//!
//! A class says which record member feeds which property with a [`MemberKey`]: **by name**
//! (optionally qualified by the declaring class, since member names repeat along a class chain,
//! often as plain numbers), or **by position** among the members a class declares, for records that
//! declare one name twice (`CBloomProperties.21`, `docs/re/environment.md`).

use crate::entity::EntityId;
use crate::model::Transform;
use crate::reflect::{PropertyType, PropertyValue};

/// One value of a record member.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
#[derive(serde::Serialize, serde::Deserialize)]
pub enum RecordValue {
    /// An integer of any width, a flag word, an enumeration or a boolean.
    Int(i64),
    /// A float.
    Float(f64),
    /// Text, or an identifier resolved to its text.
    Text(String),
    /// A reference to a file (a model, an `.ep`, a sound), as its path.
    File(String),
    /// A reference to another record of the same set, by its [`Record::id`], or null.
    Ref(Option<u32>),
    /// A list or fixed array.
    List(Vec<RecordValue>),
    /// A structure stored by value (a vector, a placement): its members, base first.
    Struct(Vec<RecordMember>),
}

/// A member of a record or structure.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RecordMember {
    /// The class that declares the member.
    pub owner: String,
    /// The member's name (often a number as text).
    pub name: String,
    /// The value.
    pub value: RecordValue,
}

impl RecordMember {
    /// A member.
    pub fn new(owner: &str, name: &str, value: RecordValue) -> Self {
        Self {
            owner: owner.to_string(),
            name: name.to_string(),
            value,
        }
    }
}

/// The design data of one entity.
#[derive(Clone, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Record {
    /// An id unique in the set of records spawned together; [`RecordValue::Ref`] points at it.
    pub id: u32,
    /// The class name the record asks for.
    pub class: String,
    /// The editor name (may be empty).
    pub name: String,
    /// The record of the parent entity, if any.
    pub parent: Option<u32>,
    /// The placement relative to the parent record's entity (to the world for a record without a
    /// parent), if the record has one.
    pub placement: Option<Transform>,
    /// The members, base class first.
    pub members: Vec<RecordMember>,
}

impl Record {
    /// A record with no members.
    pub fn new(id: u32, class: &str) -> Self {
        Self {
            id,
            class: class.to_string(),
            ..Self::default()
        }
    }

    /// Add a member.
    #[must_use]
    pub fn member(mut self, owner: &str, name: &str, value: RecordValue) -> Self {
        self.members.push(RecordMember::new(owner, name, value));
        self
    }

    /// The value `key` selects, if the record has it.
    pub fn find(&self, key: &MemberKey) -> Option<&RecordValue> {
        key.find(&self.members)
    }
}

/// Which member of a record feeds a property.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberKey {
    /// The first member called `name`, declared by `owner` when given.
    Named {
        /// The declaring class, or `None` for any.
        owner: Option<String>,
        /// The member name.
        name: String,
    },
    /// The `index`-th member (from 0) that `owner` declares.
    At {
        /// The declaring class.
        owner: String,
        /// The position among that class's members.
        index: usize,
    },
}

impl MemberKey {
    /// The member `name` declared by `owner`.
    pub fn named(owner: &str, name: &str) -> Self {
        Self::Named {
            owner: Some(owner.to_string()),
            name: name.to_string(),
        }
    }

    /// The first member called `name`, whoever declares it.
    pub fn any(name: &str) -> Self {
        Self::Named {
            owner: None,
            name: name.to_string(),
        }
    }

    /// The `index`-th member that `owner` declares.
    pub fn at(owner: &str, index: usize) -> Self {
        Self::At {
            owner: owner.to_string(),
            index,
        }
    }

    /// The value this key selects in `members`.
    pub fn find<'a>(&self, members: &'a [RecordMember]) -> Option<&'a RecordValue> {
        match self {
            Self::Named { owner, name } => members
                .iter()
                .find(|m| m.name == *name && owner.as_ref().is_none_or(|o| *o == m.owner))
                .map(|m| &m.value),
            Self::At { owner, index } => members
                .iter()
                .filter(|m| m.owner == *owner)
                .nth(*index)
                .map(|m| &m.value),
        }
    }
}

fn number(v: &RecordValue) -> Option<f32> {
    match v {
        RecordValue::Float(f) => Some(*f as f32),
        RecordValue::Int(i) => Some(*i as f32),
        _ => None,
    }
}

/// Convert a record value to a property of type `ty`, or `None` when it does not fit: integers must
/// be in range, a `Bool` is a non-zero integer, an `F32` may come from an integer, a `Vec3` from a
/// list or structure of three numbers, `Text` from text or a file path, and an `Entity` from a
/// reference, which `resolve` maps to a spawned entity (`None` from `resolve` gives the null
/// entity: the target was not spawned).
pub fn to_property(
    value: &RecordValue,
    ty: PropertyType,
    resolve: &dyn Fn(u32) -> Option<EntityId>,
) -> Option<PropertyValue> {
    Some(match (ty, value) {
        (PropertyType::Bool, RecordValue::Int(i)) => PropertyValue::Bool(*i != 0),
        (PropertyType::I32, RecordValue::Int(i)) => PropertyValue::I32(i32::try_from(*i).ok()?),
        (PropertyType::U32, RecordValue::Int(i)) => PropertyValue::U32(u32::try_from(*i).ok()?),
        (PropertyType::F32, v) => PropertyValue::F32(number(v)?),
        (PropertyType::Vec3, RecordValue::List(items)) if items.len() == 3 => {
            PropertyValue::Vec3([number(&items[0])?, number(&items[1])?, number(&items[2])?])
        }
        (PropertyType::Vec3, RecordValue::Struct(members)) if members.len() == 3 => {
            PropertyValue::Vec3([
                number(&members[0].value)?,
                number(&members[1].value)?,
                number(&members[2].value)?,
            ])
        }
        (PropertyType::Text, RecordValue::Text(s) | RecordValue::File(s)) => {
            PropertyValue::Text(s.clone())
        }
        (PropertyType::Entity, RecordValue::Ref(r)) => {
            PropertyValue::Entity(r.and_then(resolve).unwrap_or(EntityId::NULL))
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: u32) -> Option<EntityId> {
        None
    }

    fn bloom_like() -> Record {
        Record::new(7, "CBloomEntity")
            .member(
                "CEntityProperties",
                "4",
                RecordValue::Text("Bloom01".into()),
            )
            .member("CBloomProperties", "21", RecordValue::Float(1.5))
            .member("CBloomProperties", "3", RecordValue::Float(88.0))
            .member("CBloomProperties", "21", RecordValue::Float(2.5))
    }

    #[test]
    fn members_are_found_by_qualified_name_any_name_and_position() {
        let r = bloom_like();
        assert_eq!(
            r.find(&MemberKey::named("CBloomProperties", "3")),
            Some(&RecordValue::Float(88.0))
        );
        assert_eq!(
            r.find(&MemberKey::named("CBloomProperties", "21")),
            Some(&RecordValue::Float(1.5)),
            "a name declared twice gives the first"
        );
        assert_eq!(
            r.find(&MemberKey::at("CBloomProperties", 2)),
            Some(&RecordValue::Float(2.5)),
            "the second `21` is only reachable by position"
        );
        assert_eq!(
            r.find(&MemberKey::any("4")),
            Some(&RecordValue::Text("Bloom01".into()))
        );
        assert_eq!(r.find(&MemberKey::named("CBloomEntity", "4")), None);
        assert_eq!(r.find(&MemberKey::at("CBloomProperties", 3)), None);
    }

    #[test]
    fn values_convert_to_property_types_only_when_they_fit() {
        use PropertyType as T;
        use PropertyValue as P;
        use RecordValue as R;
        let ok = |v: &R, t| to_property(v, t, &none);
        assert_eq!(ok(&R::Int(1), T::Bool), Some(P::Bool(true)));
        assert_eq!(ok(&R::Int(0), T::Bool), Some(P::Bool(false)));
        assert_eq!(ok(&R::Int(-1), T::I32), Some(P::I32(-1)));
        assert_eq!(ok(&R::Int(-1), T::U32), None, "out of range");
        assert_eq!(ok(&R::Int(1 << 40), T::I32), None);
        assert_eq!(ok(&R::Int(3), T::F32), Some(P::F32(3.0)));
        assert_eq!(ok(&R::Float(0.25), T::F32), Some(P::F32(0.25)));
        assert_eq!(ok(&R::Float(0.25), T::I32), None);
        let v = R::List(vec![R::Float(1.0), R::Int(2), R::Float(3.0)]);
        assert_eq!(ok(&v, T::Vec3), Some(P::Vec3([1.0, 2.0, 3.0])));
        let s = R::Struct(vec![
            RecordMember::new("Vector3f", "1", R::Float(4.0)),
            RecordMember::new("Vector3f", "2", R::Float(5.0)),
            RecordMember::new("Vector3f", "3", R::Float(6.0)),
        ]);
        assert_eq!(ok(&s, T::Vec3), Some(P::Vec3([4.0, 5.0, 6.0])));
        assert_eq!(ok(&R::List(vec![R::Int(1)]), T::Vec3), None);
        assert_eq!(
            ok(&R::File("a.ep".into()), T::Text),
            Some(P::Text("a.ep".into()))
        );
        assert_eq!(ok(&R::Text("x".into()), T::F32), None);
        assert_eq!(
            ok(&R::Ref(None), T::Entity),
            Some(P::Entity(EntityId::NULL))
        );
        let target = EntityId::new(3, 1);
        let resolve = |id: u32| (id == 9).then_some(target);
        assert_eq!(
            to_property(&R::Ref(Some(9)), T::Entity, &resolve),
            Some(P::Entity(target))
        );
        assert_eq!(
            to_property(&R::Ref(Some(8)), T::Entity, &resolve),
            Some(P::Entity(EntityId::NULL)),
            "a reference to something not spawned is null"
        );
    }
}

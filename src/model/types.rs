//! The types of expressions, and the code that compares, converts and
//! normalizes values of each.
use crate::explain::Code;
use crate::model::collections::longer;
use crate::model::ir::{
    Ir, and, choose, equal, implies, is_raw, not, or, or_default, parts, tuple,
};
use crate::model::{Domain, FieldType};
use crate::{Error, Result};
use std::collections::BTreeSet;

/// The static type of an expression. Compound types are structural: two
/// records agree when their members agree name by name, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Ty {
    Int,
    Bool,
    Enum(BTreeSet<u32>),
    Record(Vec<(String, Ty)>),
    Map {
        keys: Domain,
        value: Box<Ty>,
    },
    Optional(Box<Ty>),
    /// The literal `nothing`, before the context says what it is nothing of.
    Nothing,
    Set(Domain),
    List {
        capacity: usize,
        element: Box<Ty>,
    },
    /// Each case's tag and members, in declaration order.
    Variant(Vec<(u32, Vec<(String, Ty)>)>),
}

impl Ty {
    pub(super) fn of(domain: &Domain) -> Self {
        match domain {
            Domain::Integer { .. } => Self::Int,
            Domain::Boolean => Self::Bool,
            Domain::Enum(ids) => Self::Enum(ids.iter().copied().collect()),
        }
    }

    pub(super) fn of_kind(kind: &FieldType) -> Self {
        match kind {
            FieldType::Scalar(domain) => Self::of(domain),
            FieldType::Map { keys, value, .. } => Self::Map {
                keys: keys.clone(),
                value: Box::new(Self::of_kind(value)),
            },
            FieldType::Record(members) => Self::Record(
                members
                    .iter()
                    .map(|(name, kind)| (name.clone(), Self::of_kind(kind)))
                    .collect(),
            ),
            FieldType::Optional(value) => Self::Optional(Box::new(Self::of_kind(value))),
            FieldType::Set { elements, .. } => Self::Set(elements.clone()),
            FieldType::List { capacity, element } => Self::List {
                capacity: *capacity,
                element: Box::new(Self::of_kind(element)),
            },
            FieldType::Variant { tags, cases } => Self::Variant(
                tags.raws()
                    .into_iter()
                    .zip(cases)
                    .map(|(tag, (_, members))| {
                        (
                            u32::try_from(tag).unwrap_or(u32::MAX),
                            members
                                .iter()
                                .map(|(name, kind)| (name.clone(), Self::of_kind(kind)))
                                .collect(),
                        )
                    })
                    .collect(),
            ),
        }
    }

    pub(super) fn noun(&self) -> &'static str {
        match self {
            Self::Int => "a number",
            Self::Bool => "a true/false value",
            Self::Enum(_) => "an enum value",
            Self::Record(_) => "a record",
            Self::Map { .. } => "a map",
            Self::Optional(_) => "a value that may be nothing",
            Self::Nothing => "nothing",
            Self::Set(_) => "a set",
            Self::List { .. } => "a list",
            Self::Variant(_) => "an enum value with members",
        }
    }

    pub(super) fn is_scalar(&self) -> bool {
        matches!(self, Self::Int | Self::Bool | Self::Enum(_))
    }

    /// The type of a value that may be either `self` or `other`, if they agree.
    pub(super) fn join(&self, other: &Self) -> Option<Self> {
        Some(match (self, other) {
            (Self::Int, Self::Int) => Self::Int,
            (Self::Bool, Self::Bool) => Self::Bool,
            (Self::Enum(left), Self::Enum(right)) => Self::Enum(left | right),
            (Self::Record(left), Self::Record(right)) if left.len() == right.len() => {
                let mut members = Vec::with_capacity(left.len());
                for ((name, left), (other, right)) in left.iter().zip(right) {
                    if name != other {
                        return None;
                    }
                    members.push((name.clone(), left.join(right)?));
                }
                Self::Record(members)
            }
            (
                Self::Map { keys, value },
                Self::Map {
                    keys: other_keys,
                    value: other_value,
                },
            ) if keys == other_keys => Self::Map {
                keys: keys.clone(),
                value: Box::new(value.join(other_value)?),
            },
            (Self::Set(left), Self::Set(right)) if left == right => Self::Set(left.clone()),
            (Self::Variant(left), Self::Variant(right)) if left.len() == right.len() => {
                let mut cases = Vec::with_capacity(left.len());
                for ((tag, left), (other, right)) in left.iter().zip(right) {
                    if tag != other {
                        return None;
                    }
                    let Self::Record(members) =
                        Self::Record(left.clone()).join(&Self::Record(right.clone()))?
                    else {
                        return None;
                    };
                    cases.push((*tag, members));
                }
                Self::Variant(cases)
            }
            (Self::Variant(cases), Self::Enum(ids)) | (Self::Enum(ids), Self::Variant(cases))
                if bare_tags(cases, ids) =>
            {
                Self::Variant(cases.clone())
            }
            (
                Self::List { capacity, element },
                Self::List {
                    capacity: other,
                    element: other_element,
                },
            ) if capacity == other => Self::List {
                capacity: *capacity,
                element: Box::new(element.join(other_element)?),
            },
            (Self::Nothing, Self::Nothing) => Self::Nothing,
            (Self::Nothing, Self::Optional(value)) | (Self::Optional(value), Self::Nothing) => {
                Self::Optional(value.clone())
            }
            (Self::Nothing, value) | (value, Self::Nothing) => {
                Self::Optional(Box::new(value.clone()))
            }
            (Self::Optional(left), Self::Optional(right)) => {
                Self::Optional(Box::new(left.join(right)?))
            }
            (Self::Optional(left), right) | (right, Self::Optional(left)) => {
                Self::Optional(Box::new(left.join(right)?))
            }
            _ => return None,
        })
    }

    pub(super) fn member(&self, name: &str) -> Option<(usize, &Ty)> {
        let Self::Record(members) = self else {
            return None;
        };
        let mut offset = 0;
        for (member, ty) in members {
            if member == name {
                return Some((offset, ty));
            }
            offset += ty.width();
        }
        None
    }

    pub(super) fn width(&self) -> usize {
        match self {
            Self::Int | Self::Bool | Self::Enum(_) => 1,
            Self::Record(members) => members.iter().map(|(_, ty)| ty.width()).sum(),
            Self::Map { keys, value } => keys.size().saturating_mul(value.width()),
            Self::Optional(value) => value.width() + 1,
            Self::Nothing => 1,
            Self::Set(elements) => elements.size(),
            Self::List { capacity, element } => capacity * element.width() + 1,
            Self::Variant(cases) => {
                1 + cases
                    .iter()
                    .flat_map(|(_, members)| members)
                    .map(|(_, ty)| ty.width())
                    .sum::<usize>()
            }
        }
    }
}

/// Whether every id in `ids` is the tag of a case without members.
pub(super) fn bare_tags(cases: &[(u32, Vec<(String, Ty)>)], ids: &BTreeSet<u32>) -> bool {
    ids.iter().all(|id| {
        cases
            .iter()
            .any(|(tag, members)| tag == id && members.is_empty())
    })
}

/// The parts of a variant value: its tag, then each case's members.
pub(super) fn split_variant(
    parts: Vec<Ir>,
    cases: &[(u32, Vec<(String, Ty)>)],
) -> (Ir, Vec<Vec<Ir>>) {
    let mut parts = parts.into_iter();
    let tag = parts.next().unwrap_or(Ir::Const(0));
    let payloads = cases
        .iter()
        .map(|(_, members)| {
            let width = members.iter().map(|(_, ty)| ty.width()).sum();
            parts.by_ref().take(width).collect()
        })
        .collect();
    (tag, payloads)
}

/// `parts` of a value of type `from`, laid out as the wider type `to`: a value
/// becomes present, `nothing` becomes an absent value of the right width.
pub(super) fn coerce(parts: Vec<Ir>, from: &Ty, to: &Ty) -> Vec<Ir> {
    match (from, to) {
        (Ty::Nothing, Ty::Optional(value)) => std::iter::repeat_with(|| Ir::Const(0))
            .take(1 + value.width())
            .collect(),
        (Ty::Optional(from), Ty::Optional(to)) => {
            let mut parts = parts.into_iter();
            let tag = parts.next().unwrap_or(Ir::Const(0));
            let mut out = vec![tag];
            out.extend(coerce(parts.collect(), from, to));
            out
        }
        (from, Ty::Optional(to)) => {
            let mut out = vec![Ir::Const(1)];
            out.extend(coerce(parts, from, to));
            out
        }
        (Ty::Record(from), Ty::Record(to)) => {
            let mut parts = parts.into_iter();
            let mut out = Vec::new();
            for ((_, from), (_, to)) in from.iter().zip(to) {
                let member = parts.by_ref().take(from.width()).collect();
                out.extend(coerce(member, from, to));
            }
            out
        }
        (
            Ty::List { element: from, .. },
            Ty::List {
                capacity,
                element: to,
            },
        ) => {
            let mut parts = parts.into_iter();
            let mut out = vec![parts.next().unwrap_or(Ir::Const(0))];
            for _ in 0..*capacity {
                let item = parts.by_ref().take(from.width()).collect();
                out.extend(coerce(item, from, to));
            }
            out
        }
        (Ty::Enum(_), Ty::Variant(cases)) => {
            let mut parts = parts;
            let width = Ty::Variant(cases.clone()).width();
            parts.extend(std::iter::repeat_with(|| Ir::Const(0)).take(width - 1));
            parts
        }
        (Ty::Variant(from), Ty::Variant(to)) => {
            let (tag, payloads) = split_variant(parts, from);
            let mut out = vec![tag];
            for (payload, ((_, from), (_, to))) in payloads.into_iter().zip(from.iter().zip(to)) {
                out.extend(coerce(
                    payload,
                    &Ty::Record(from.clone()),
                    &Ty::Record(to.clone()),
                ));
            }
            out
        }
        (Ty::Map { value: from, .. }, Ty::Map { keys, value: to }) => {
            let mut parts = parts.into_iter();
            let mut out = Vec::new();
            for _ in 0..keys.size() {
                let entry = parts.by_ref().take(from.width()).collect();
                out.extend(coerce(entry, from, to));
            }
            out
        }
        _ => parts,
    }
}

/// Whether two values laid out as `ty` are equal. An absent optional equals
/// another absent one whatever its slots hold.
pub(super) fn equal_as(left: Vec<Ir>, right: Vec<Ir>, ty: &Ty) -> Ir {
    let all = |checks: Vec<Ir>| checks.into_iter().reduce(and).unwrap_or(Ir::Const(1));
    match ty {
        Ty::Int | Ty::Bool | Ty::Enum(_) => {
            match (left.into_iter().next(), right.into_iter().next()) {
                (Some(left), Some(right)) => equal(left, right),
                _ => Ir::Const(1),
            }
        }
        Ty::Nothing => Ir::Const(1),
        Ty::Variant(cases) => {
            let (left_tag, left) = split_variant(left, cases);
            let (right_tag, right) = split_variant(right, cases);
            let mut checks = vec![equal(left_tag.clone(), right_tag)];
            for (((tag, members), left), right) in cases.iter().zip(left).zip(right) {
                if members.is_empty() {
                    continue;
                }
                checks.push(implies(
                    is_raw(&left_tag, i64::from(*tag)),
                    equal_as(left, right, &Ty::Record(members.clone())),
                ));
            }
            all(checks)
        }
        Ty::List { capacity, element } => {
            let (mut left, mut right) = (left.into_iter(), right.into_iter());
            let (Some(length), Some(other)) = (left.next(), right.next()) else {
                return Ir::Const(1);
            };
            let width = element.width();
            let mut checks = vec![equal(length.clone(), other)];
            for position in 0..*capacity {
                let same = equal_as(
                    left.by_ref().take(width).collect(),
                    right.by_ref().take(width).collect(),
                    element,
                );
                checks.push(implies(longer(&length, position), same));
            }
            all(checks)
        }
        Ty::Set(_) => all(left
            .into_iter()
            .zip(right)
            .map(|(left, right)| equal(left, right))
            .collect()),
        Ty::Optional(value) => {
            let (mut left, mut right) = (left.into_iter(), right.into_iter());
            let (Some(left_tag), Some(right_tag)) = (left.next(), right.next()) else {
                return Ir::Const(1);
            };
            let same_tag = equal(left_tag.clone(), right_tag);
            let values = equal_as(left.collect(), right.collect(), value);
            let absent_or_equal = or(not(left_tag), values);
            and(same_tag, absent_or_equal)
        }
        Ty::Record(members) => {
            let (mut left, mut right) = (left.into_iter(), right.into_iter());
            all(members
                .iter()
                .map(|(_, member)| {
                    let width = member.width();
                    equal_as(
                        left.by_ref().take(width).collect(),
                        right.by_ref().take(width).collect(),
                        member,
                    )
                })
                .collect())
        }
        Ty::Map { keys, value } => {
            let (mut left, mut right) = (left.into_iter(), right.into_iter());
            let width = value.width();
            all((0..keys.size())
                .map(|_| {
                    equal_as(
                        left.by_ref().take(width).collect(),
                        right.by_ref().take(width).collect(),
                        value,
                    )
                })
                .collect())
        }
    }
}

/// `parts`, to be written to a place of type `kind`, with every absent
/// optional's slots set to their first values, so each value has one encoding.
pub(super) fn canonical(parts: Vec<Ir>, kind: &FieldType) -> Vec<Ir> {
    match kind {
        FieldType::Scalar(_) | FieldType::Set { .. } => parts,
        FieldType::Optional(value) => {
            let mut parts = parts.into_iter();
            let tag = parts.next().unwrap_or(Ir::Const(0));
            let inner = canonical(parts.collect(), value);
            let mut out = vec![tag.clone()];
            for (part, default) in inner.into_iter().zip(value.defaults()) {
                out.push(or_default(&tag, part, default));
            }
            out
        }
        FieldType::Record(members) => {
            let mut parts = parts.into_iter();
            members
                .iter()
                .flat_map(|(_, member)| {
                    canonical(parts.by_ref().take(member.width()).collect(), member)
                })
                .collect()
        }
        FieldType::Map { keys, value, .. } => {
            let mut parts = parts.into_iter();
            (0..keys.size())
                .flat_map(|_| canonical(parts.by_ref().take(value.width()).collect(), value))
                .collect()
        }
        FieldType::Variant { tags, cases } => {
            let mut parts = parts.into_iter();
            let tag = parts.next().unwrap_or(Ir::Const(0));
            let mut out = vec![tag.clone()];
            for (raw, (_, members)) in tags.raws().into_iter().zip(cases) {
                let record = FieldType::Record(members.clone());
                let payload = canonical(parts.by_ref().take(record.width()).collect(), &record);
                let taken = is_raw(&tag, raw);
                for (part, default) in payload.into_iter().zip(record.defaults()) {
                    out.push(or_default(&taken, part, default));
                }
            }
            out
        }
        FieldType::List { capacity, element } => {
            let mut parts = parts.into_iter();
            let length = parts.next().unwrap_or(Ir::Const(0));
            let mut out = vec![length.clone()];
            for position in 0..*capacity {
                let item = canonical(parts.by_ref().take(element.width()).collect(), element);
                let shown = longer(&length, position);
                for (part, default) in item.into_iter().zip(element.defaults()) {
                    out.push(or_default(&shown, part, default));
                }
            }
            out
        }
    }
}

/// The value inside an optional, faulting with `message` when it is nothing.
pub(super) fn unwrap(ir: Ir, ty: Ty, message: &str) -> (Ir, Ty) {
    let Ty::Optional(value) = ty else {
        return (ir, ty);
    };
    let mut parts = parts(ir).into_iter();
    let tag = parts.next().unwrap_or(Ir::Const(0));
    let inner = parts
        .map(|part| choose(tag.clone(), part, Ir::Absent(message.to_string())))
        .collect();
    unwrap(tuple(inner), *value, message)
}

pub(super) fn expect(actual: &Ty, wanted: &Ty, what: &str, line: usize) -> Result<()> {
    if actual == wanted {
        Ok(())
    } else {
        Err(Error::at(
            line,
            format!("{what} needs {}, found {}", wanted.noun(), actual.noun()),
        )
        .coded(Code::TypeMismatch))
    }
}

/// Whether a value of type `ty` can be stored as `kind`. Integer ranges are
/// checked when the value is written.
pub(super) fn assignable(ty: &Ty, kind: &FieldType) -> bool {
    match (ty, kind) {
        (Ty::Int, FieldType::Scalar(Domain::Integer { .. }))
        | (Ty::Bool, FieldType::Scalar(Domain::Boolean)) => true,
        (Ty::Enum(ids), FieldType::Scalar(Domain::Enum(allowed))) => {
            ids.iter().all(|id| allowed.contains(id))
        }
        (Ty::Record(members), FieldType::Record(wanted)) => {
            members.len() == wanted.len()
                && members
                    .iter()
                    .zip(wanted)
                    .all(|((name, ty), (other, kind))| name == other && assignable(ty, kind))
        }
        (
            Ty::Map { keys, value },
            FieldType::Map {
                keys: wanted_keys,
                value: wanted,
                ..
            },
        ) => keys == wanted_keys && assignable(value, wanted),
        (
            Ty::Set(elements),
            FieldType::Set {
                elements: wanted, ..
            },
        ) => elements == wanted,
        (
            Ty::List { capacity, element },
            FieldType::List {
                capacity: wanted_capacity,
                element: wanted,
            },
        ) => capacity == wanted_capacity && assignable(element, wanted),
        (Ty::Variant(cases), FieldType::Variant { cases: wanted, .. }) => {
            cases.len() == wanted.len()
                && cases.iter().zip(wanted).all(|((_, members), (_, wanted))| {
                    assignable(
                        &Ty::Record(members.clone()),
                        &FieldType::Record(wanted.clone()),
                    )
                })
        }
        (Ty::Enum(ids), FieldType::Variant { .. }) => {
            let Ty::Variant(cases) = Ty::of_kind(kind) else {
                return false;
            };
            bare_tags(&cases, ids)
        }
        (Ty::Nothing, FieldType::Optional(_)) => true,
        (Ty::Optional(value), FieldType::Optional(wanted)) => assignable(value, wanted),
        (value, FieldType::Optional(wanted)) => assignable(value, wanted),
        _ => false,
    }
}

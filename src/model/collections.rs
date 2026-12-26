//! Compiled operations on sets and lists.
use crate::ast::{BinaryOperator, Method};
use crate::model::Domain;
use crate::model::ir::{Ir, add, and, binary, choose, is_raw, not, or, parts, select, tuple};
use crate::model::types::{Ty, equal_as};

/// Whether a list of length `length` has an item at `position`.
pub(super) fn longer(length: &Ir, position: usize) -> Ir {
    let position = i64::try_from(position).unwrap_or(i64::MAX);
    match length {
        Ir::Const(length) => Ir::Const(i64::from(*length > position)),
        length => binary(BinaryOperator::Greater, length.clone(), Ir::Const(position)),
    }
}

/// `s.size()`: how many members the set holds.
pub(super) fn set_size(set: Ir) -> Ir {
    parts(set).into_iter().reduce(add).unwrap_or(Ir::Const(0))
}

/// `size()`, `first()`, `last()` or `rest()` of a list. `what` names the list
/// in faults.
pub(super) fn list_property(
    method: Method,
    list: Ir,
    capacity: usize,
    element: &Ty,
    what: &str,
) -> (Ir, Ty) {
    let (length, items) = split_list(list, element.width());
    let empty = format!("{what} is empty");
    let guarded = |part: Ir| choose(longer(&length, 0), part, Ir::Absent(empty.clone()));
    match method {
        Method::First => (
            tuple(
                items
                    .first()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(guarded)
                    .collect(),
            ),
            element.clone(),
        ),
        Method::Last => {
            let at = positions(capacity);
            let last = binary(BinaryOperator::Subtract, length.clone(), Ir::Const(1));
            let item = (0..element.width())
                .map(|part| {
                    guarded(select(
                        last.clone(),
                        &at,
                        items.iter().map(|item| item[part].clone()).collect(),
                        format!("a position in {what}"),
                    ))
                })
                .collect();
            (tuple(item), element.clone())
        }
        Method::Rest => {
            let mut out = vec![guarded(binary(
                BinaryOperator::Subtract,
                length.clone(),
                Ir::Const(1),
            ))];
            for item in items.iter().skip(1) {
                out.extend(item.iter().cloned());
            }
            out.extend(std::iter::repeat_with(|| Ir::Const(0)).take(element.width()));
            (
                tuple(out),
                Ty::List {
                    capacity,
                    element: Box::new(element.clone()),
                },
            )
        }
        _ => (length, Ty::Int),
    }
}

/// `l.append(x)`: `value` in the first free position. Appending to a full
/// list is a fault; `what` names the list in it.
pub(super) fn list_append(
    list: Ir,
    capacity: usize,
    element: &Ty,
    value: Vec<Ir>,
    what: &str,
) -> Ir {
    let (length, items) = split_list(list, element.width());
    let room = binary(
        BinaryOperator::Less,
        length.clone(),
        Ir::Const(i64::try_from(capacity).unwrap_or(i64::MAX)),
    );
    let grown = add(length.clone(), Ir::Const(1));
    let full = Ir::Fail(format!("{what} is full"));
    let mut out = vec![choose(room, grown, full)];
    for (position, item) in items.into_iter().enumerate() {
        let here = is_raw(&length, i64::try_from(position).unwrap_or(i64::MAX));
        out.extend(item.into_iter().zip(&value).map(|(old, new)| match &here {
            Ir::Const(0) => old,
            Ir::Const(_) => new.clone(),
            here => choose(here.clone(), new.clone(), old),
        }));
    }
    tuple(out)
}

/// `l.remove_all(x)` when `every`, else `l.remove(x)`: the list without the
/// items equal to `value`, or without the first of them, the rest moved up
/// in order.
pub(super) fn list_remove(
    list: Ir,
    capacity: usize,
    element: &Ty,
    value: &[Ir],
    every: bool,
) -> Ir {
    let (length, items) = split_list(list, element.width());
    let mut earlier = Ir::Const(0);
    let kept: Vec<Ir> = items
        .iter()
        .enumerate()
        .map(|(position, item)| {
            let same = and(
                longer(&length, position),
                equal_as(item.clone(), value.to_vec(), element),
            );
            let dropped = if every {
                same
            } else {
                let first = and(same.clone(), not(earlier.clone()));
                earlier = or(std::mem::replace(&mut earlier, Ir::Const(0)), same);
                first
            };
            and(longer(&length, position), not(dropped))
        })
        .collect();
    let before: Vec<Ir> = (0..capacity)
        .map(|position| {
            kept.iter()
                .take(position)
                .cloned()
                .reduce(add)
                .unwrap_or(Ir::Const(0))
        })
        .collect();
    let mut out = vec![kept.iter().cloned().reduce(add).unwrap_or(Ir::Const(0))];
    for target in 0..capacity {
        let target_raw = i64::try_from(target).unwrap_or(i64::MAX);
        let mut chosen = vec![Ir::Const(0); element.width()];
        for source in (target..capacity).rev() {
            let lands = and(kept[source].clone(), is_raw(&before[source], target_raw));
            for (slot, part) in chosen.iter_mut().zip(&items[source]) {
                *slot = choose(
                    lands.clone(),
                    part.clone(),
                    std::mem::replace(slot, Ir::Const(0)),
                );
            }
        }
        out.extend(chosen);
    }
    tuple(out)
}

/// The positions of a list: 0 up to `capacity - 1`.
pub(super) fn positions(capacity: usize) -> Domain {
    Domain::Integer {
        min: 0,
        max: i64::try_from(capacity).unwrap_or(i64::MAX) - 1,
    }
}

/// A list value's length and the parts of each item.
pub(super) fn split_list(ir: Ir, width: usize) -> (Ir, Vec<Vec<Ir>>) {
    let mut parts = parts(ir).into_iter();
    let length = parts.next().unwrap_or(Ir::Const(0));
    let rest: Vec<Ir> = parts.collect();
    (
        length,
        rest.chunks(width.max(1)).map(<[Ir]>::to_vec).collect(),
    )
}

//! Compiled expressions, and the constructors that build them.
use crate::ast::{BinaryOperator, Quantifier};
use crate::model::Domain;

/// One dynamic map key on the way to a slot: the key's position in `keys`,
/// times `stride`, is added to the slot.
#[derive(Debug, Clone)]
pub(crate) struct KeyStep {
    pub key: Ir,
    pub keys: Domain,
    pub stride: usize,
    pub field: String,
}

#[derive(Debug, Clone)]
pub(crate) enum Ir {
    Const(i64),
    Slot(usize),
    Local(usize),
    Index {
        offset: usize,
        steps: Box<[KeyStep]>,
    },
    /// A compound value, one expression per slot. Compiled code takes it
    /// apart; it is never evaluated as a whole.
    Tuple(Vec<Ir>),
    /// A model fault with this message, such as appending to a full list.
    Fail(String),
    /// A model fault because a value is absent: the value of nothing, a
    /// member of a case that does not have it, or an item of an empty list.
    Absent(String),
    /// `value`, or `default` when evaluating `probe` and then `value` finds
    /// an absent value. `probe` holds the other slots of a compound read, so
    /// every slot of the value falls back together.
    Recover {
        probe: Vec<Ir>,
        value: Box<Ir>,
        default: Box<Ir>,
    },
    /// The option at `key`'s position in `keys`; `what` names the keys in
    /// the fault when `key` is not one of them.
    Select {
        key: Box<Ir>,
        keys: Domain,
        options: Vec<Ir>,
        what: String,
    },
    Not(Box<Ir>),
    Negate(Box<Ir>),
    Binary(BinaryOperator, Box<Ir>, Box<Ir>),
    If(Box<Ir>, Box<Ir>, Box<Ir>),
    Quantified {
        quantifier: Quantifier,
        local: usize,
        values: Vec<i64>,
        body: Box<Ir>,
    },
}

/// `ir` reading the state `by` slots further on: the state before a step,
/// placed after the state the step reaches.
pub(super) fn shifted(ir: Ir, by: usize) -> Ir {
    let boxed = |ir: Box<Ir>| Box::new(shifted(*ir, by));
    let all = |parts: Vec<Ir>| parts.into_iter().map(|ir| shifted(ir, by)).collect();
    match ir {
        Ir::Const(_) | Ir::Local(_) | Ir::Fail(_) | Ir::Absent(_) => ir,
        Ir::Slot(slot) => Ir::Slot(slot + by),
        Ir::Index { offset, steps } => Ir::Index {
            offset: offset + by,
            steps: steps
                .into_vec()
                .into_iter()
                .map(|step| KeyStep {
                    key: shifted(step.key, by),
                    ..step
                })
                .collect(),
        },
        Ir::Tuple(parts) => Ir::Tuple(all(parts)),
        Ir::Recover {
            probe,
            value,
            default,
        } => Ir::Recover {
            probe: all(probe),
            value: boxed(value),
            default: boxed(default),
        },
        Ir::Select {
            key,
            keys,
            options,
            what,
        } => Ir::Select {
            key: boxed(key),
            keys,
            options: all(options),
            what,
        },
        Ir::Not(value) => Ir::Not(boxed(value)),
        Ir::Negate(value) => Ir::Negate(boxed(value)),
        Ir::Binary(operator, left, right) => Ir::Binary(operator, boxed(left), boxed(right)),
        Ir::If(condition, then, otherwise) => {
            Ir::If(boxed(condition), boxed(then), boxed(otherwise))
        }
        Ir::Quantified {
            quantifier,
            local,
            values,
            body,
        } => Ir::Quantified {
            quantifier,
            local,
            values,
            body: boxed(body),
        },
    }
}

/// Whether evaluating `ir` can find an absent value.
pub(super) fn can_be_absent(ir: &Ir) -> bool {
    match ir {
        Ir::Absent(_) => true,
        Ir::Const(_) | Ir::Slot(_) | Ir::Local(_) | Ir::Fail(_) => false,
        Ir::Index { steps, .. } => steps.iter().any(|step| can_be_absent(&step.key)),
        Ir::Tuple(parts) => parts.iter().any(can_be_absent),
        Ir::Select { key, options, .. } => can_be_absent(key) || options.iter().any(can_be_absent),
        Ir::Not(value) | Ir::Negate(value) => can_be_absent(value),
        Ir::Binary(_, left, right) => can_be_absent(left) || can_be_absent(right),
        Ir::If(condition, then, otherwise) => {
            can_be_absent(condition) || can_be_absent(then) || can_be_absent(otherwise)
        }
        Ir::Quantified { body, .. } => can_be_absent(body),
        Ir::Recover { default, .. } => can_be_absent(default),
    }
}

/// The per-slot expressions of a compiled value.
pub(super) fn parts(ir: Ir) -> Vec<Ir> {
    match ir {
        Ir::Tuple(parts) => parts,
        ir => vec![ir],
    }
}

pub(super) fn tuple(mut parts: Vec<Ir>) -> Ir {
    if parts.len() == 1 {
        parts.pop().unwrap_or(Ir::Const(0))
    } else {
        Ir::Tuple(parts)
    }
}

pub(super) fn binary(operator: BinaryOperator, left: Ir, right: Ir) -> Ir {
    Ir::Binary(operator, Box::new(left), Box::new(right))
}

pub(super) fn or(left: Ir, right: Ir) -> Ir {
    binary(BinaryOperator::Or, left, right)
}

pub(super) fn and(left: Ir, right: Ir) -> Ir {
    binary(BinaryOperator::And, left, right)
}

pub(super) fn implies(left: Ir, right: Ir) -> Ir {
    binary(BinaryOperator::Implies, left, right)
}

pub(super) fn equal(left: Ir, right: Ir) -> Ir {
    binary(BinaryOperator::Equal, left, right)
}

pub(super) fn add(left: Ir, right: Ir) -> Ir {
    binary(BinaryOperator::Add, left, right)
}

pub(super) fn not(value: Ir) -> Ir {
    Ir::Not(Box::new(value))
}

pub(super) fn choose(condition: Ir, then: Ir, otherwise: Ir) -> Ir {
    Ir::If(Box::new(condition), Box::new(then), Box::new(otherwise))
}

/// `part` where `present` holds, and `default`, the value an absent slot
/// has, elsewhere.
pub(super) fn or_default(present: &Ir, part: Ir, default: i64) -> Ir {
    match (present, part) {
        (Ir::Const(0), _) => Ir::Const(default),
        (Ir::Const(_), part) => part,
        (_, Ir::Const(raw)) if raw == default => Ir::Const(raw),
        (present, part) => choose(present.clone(), part, Ir::Const(default)),
    }
}

/// Whether `value` is `raw`, folded when `value` is a constant.
pub(super) fn is_raw(value: &Ir, raw: i64) -> Ir {
    match value {
        Ir::Const(constant) => Ir::Const(i64::from(*constant == raw)),
        value => equal(value.clone(), Ir::Const(raw)),
    }
}

/// The option for `key`, chosen while compiling when `key` is a constant.
pub(super) fn select(key: Ir, keys: &Domain, mut options: Vec<Ir>, what: String) -> Ir {
    if let Ir::Const(raw) = key
        && let Some(position) = keys.position(raw)
    {
        return options.swap_remove(position);
    }
    Ir::Select {
        key: Box::new(key),
        keys: keys.clone(),
        options,
        what,
    }
}

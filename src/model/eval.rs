//! Evaluating compiled expressions on a state.
use crate::ast::{BinaryOperator, Quantifier};
use crate::model::ir::{Ir, KeyStep};
use crate::model::{CompiledAssignment, Domain, Fault, Slot, Target};

pub(crate) struct Write {
    pub slot: usize,
    pub raw: i64,
    pub line: usize,
}

pub(super) fn key_slot(
    offset: usize,
    keys: &Domain,
    stride: usize,
    raw: i64,
    field: &str,
) -> std::result::Result<usize, String> {
    keys.position(raw)
        .map(|position| offset + position * stride)
        .ok_or_else(|| format!("{raw} is not a key of {field}"))
}

/// The slot `offset` plus each key step, evaluated in order.
pub(super) fn locate(
    offset: usize,
    steps: &[KeyStep],
    state: &[i64],
    locals: &mut [i64],
) -> std::result::Result<usize, String> {
    find(offset, steps, state, locals).map_err(Stop::message)
}

pub(super) fn find(
    offset: usize,
    steps: &[KeyStep],
    state: &[i64],
    locals: &mut [i64],
) -> std::result::Result<usize, Stop> {
    let mut slot = offset;
    for step in steps {
        let key = run(&step.key, state, locals)?;
        slot = key_slot(slot, &step.keys, step.stride, key, &step.field)?;
    }
    Ok(slot)
}

pub(crate) fn collect_writes(
    assignments: &[CompiledAssignment],
    state: &[i64],
    locals: &mut [i64],
    slots: &[Slot],
) -> std::result::Result<Vec<Write>, Fault> {
    let mut writes = Vec::new();
    for assignment in assignments {
        if let Target::Every {
            offset,
            count,
            stride,
        } = &assignment.target
        {
            let raw = eval(&assignment.value, state, locals).map_err(|message| Fault {
                line: assignment.line,
                message,
            })?;
            writes.extend((0..*count).map(|position| Write {
                slot: offset + position * stride,
                raw,
                line: assignment.line,
            }));
        }
    }
    let broad = writes.len();
    for assignment in assignments {
        let fault = |message: String| Fault {
            line: assignment.line,
            message,
        };
        let slot = match &assignment.target {
            Target::Every { .. } => continue,
            Target::Slot(slot) => *slot,
            Target::Indexed { offset, steps } => {
                locate(*offset, steps, state, locals).map_err(fault)?
            }
        };
        if writes.iter().skip(broad).any(|write| write.slot == slot) {
            let label = slots
                .get(slot)
                .map_or("a field", |slot| slot.label.as_str());
            return Err(fault(format!("{label} is assigned twice in one step")));
        }
        let raw = eval(&assignment.value, state, locals).map_err(fault)?;
        writes.push(Write {
            slot,
            raw,
            line: assignment.line,
        });
    }
    Ok(writes)
}

pub(super) fn fetch(values: &[i64], index: usize) -> std::result::Result<i64, String> {
    values
        .get(index)
        .copied()
        .ok_or_else(|| "internal error: value out of range".to_string())
}

/// Why evaluation stopped.
pub(super) enum Stop {
    Absent(String),
    Fault(String),
}

impl Stop {
    pub(super) fn message(self) -> String {
        match self {
            Self::Absent(message) | Self::Fault(message) => message,
        }
    }
}

impl From<String> for Stop {
    fn from(message: String) -> Self {
        Self::Fault(message)
    }
}

impl From<&str> for Stop {
    fn from(message: &str) -> Self {
        Self::Fault(message.to_string())
    }
}

pub(crate) fn eval(ir: &Ir, state: &[i64], locals: &mut [i64]) -> std::result::Result<i64, String> {
    run(ir, state, locals).map_err(Stop::message)
}

pub(super) fn run(ir: &Ir, state: &[i64], locals: &mut [i64]) -> std::result::Result<i64, Stop> {
    Ok(match ir {
        Ir::Const(raw) => *raw,
        Ir::Slot(slot) => fetch(state, *slot)?,
        Ir::Local(local) => fetch(locals, *local)?,
        Ir::Index { offset, steps } => fetch(state, find(*offset, steps, state, locals)?)?,
        Ir::Tuple(_) => return Err("internal error: a compound value was evaluated".into()),
        Ir::Fail(message) => return Err(Stop::Fault(message.clone())),
        Ir::Absent(message) => return Err(Stop::Absent(message.clone())),
        Ir::Recover {
            probe,
            value,
            default,
        } => {
            let found = probe
                .iter()
                .try_for_each(|part| run(part, state, locals).map(drop))
                .and_then(|()| run(value, state, locals));
            match found {
                Err(Stop::Absent(_)) => run(default, state, locals)?,
                other => other?,
            }
        }
        Ir::Select {
            key,
            keys,
            options,
            what,
        } => {
            let key = run(key, state, locals)?;
            let option = keys
                .position(key)
                .and_then(|position| options.get(position))
                .ok_or_else(|| format!("{key} is not {what}"))?;
            run(option, state, locals)?
        }
        Ir::Not(value) => i64::from(run(value, state, locals)? == 0),
        Ir::Negate(value) => run(value, state, locals)?
            .checked_neg()
            .ok_or("integer overflow")?,
        Ir::If(condition, then, otherwise) => {
            if run(condition, state, locals)? != 0 {
                run(then, state, locals)?
            } else {
                run(otherwise, state, locals)?
            }
        }
        Ir::Quantified {
            quantifier,
            local,
            values,
            body,
        } => {
            let mut count: i64 = 0;
            for value in values {
                if let Some(cell) = locals.get_mut(*local) {
                    *cell = *value;
                }
                if run(body, state, locals)? != 0 {
                    count += 1;
                    if *quantifier == Quantifier::Some {
                        return Ok(1);
                    }
                } else if *quantifier == Quantifier::Every {
                    return Ok(0);
                }
            }
            match quantifier {
                Quantifier::Every => 1,
                Quantifier::Some => 0,
                Quantifier::Count => count,
            }
        }
        Ir::Binary(operator, left, right) => {
            let left = run(left, state, locals)?;
            match operator {
                BinaryOperator::And if left == 0 => return Ok(0),
                BinaryOperator::Or if left != 0 => return Ok(1),
                BinaryOperator::Implies if left == 0 => return Ok(1),
                _ => {}
            }
            let right = run(right, state, locals)?;
            match operator {
                BinaryOperator::And | BinaryOperator::Or | BinaryOperator::Implies => right,
                BinaryOperator::Equal => i64::from(left == right),
                BinaryOperator::NotEqual => i64::from(left != right),
                BinaryOperator::Less => i64::from(left < right),
                BinaryOperator::LessEqual => i64::from(left <= right),
                BinaryOperator::Greater => i64::from(left > right),
                BinaryOperator::GreaterEqual => i64::from(left >= right),
                BinaryOperator::Add => left.checked_add(right).ok_or("integer overflow")?,
                BinaryOperator::Subtract => left.checked_sub(right).ok_or("integer overflow")?,
                BinaryOperator::Multiply => left.checked_mul(right).ok_or("integer overflow")?,
                BinaryOperator::Divide => {
                    if right == 0 {
                        return Err("division by zero".into());
                    }
                    left.checked_div(right).ok_or("integer overflow")?
                }
            }
        }
    })
}

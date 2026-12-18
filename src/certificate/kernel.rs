//! Check a supplied inductive cover. An untrusted producer chooses the set.
//! Only the specification determines the initial state, claims and calls.
use super::program::{Program, Term, limit};
use crate::ast::{BinaryOperator as B, TypeExpr, UnaryOperator as U};
use crate::{Error, ErrorKind, Result, Value};
use std::collections::BTreeSet;

pub(super) type Cover = BTreeSet<Vec<Value>>;

fn invalid(message: impl Into<String>) -> Error {
    Error::of(ErrorKind::Violation, None, message)
}

fn boolean(value: Value) -> Result<bool> {
    match value {
        Value::Boolean(b) => Ok(b),
        _ => Err(invalid("expected a Boolean in the proof")),
    }
}

fn integer(value: Value) -> Result<i64> {
    match value {
        Value::Integer(n) => Ok(n),
        _ => Err(invalid("expected an integer in the proof")),
    }
}

fn checked(value: Option<i64>) -> Result<Value> {
    value
        .map(Value::Integer)
        .ok_or_else(|| invalid("arithmetic fault in the proof"))
}

struct Eval {
    remaining: usize,
}

impl Eval {
    fn run(&mut self, term: &Term, fields: &[Value], args: &[Value]) -> Result<Value> {
        self.remaining = self
            .remaining
            .checked_sub(1)
            .ok_or_else(|| limit("expression budget exhausted"))?;
        let mut eval = |t| self.run(t, fields, args);
        Ok(match term {
            Term::Constant(v) => v.clone(),
            Term::Field(i) => fields
                .get(*i)
                .ok_or_else(|| invalid("unbound proof field"))?
                .clone(),
            Term::Param(i) => args
                .get(*i)
                .ok_or_else(|| invalid("unbound proof parameter"))?
                .clone(),
            Term::Unary(U::Not, v) => Value::Boolean(!boolean(eval(v)?)?),
            Term::Unary(U::Negate, v) => checked(integer(eval(v)?)?.checked_neg())?,
            Term::If(test, yes, no) => {
                if boolean(eval(test)?)? {
                    eval(yes)?
                } else {
                    eval(no)?
                }
            }
            Term::Binary(op, a, b) => {
                let left = eval(a)?;
                match op {
                    B::And => Value::Boolean(boolean(left)? && boolean(eval(b)?)?),
                    B::Or => Value::Boolean(boolean(left)? || boolean(eval(b)?)?),
                    B::Implies => Value::Boolean(!boolean(left)? || boolean(eval(b)?)?),
                    B::Equal => Value::Boolean(left == eval(b)?),
                    B::NotEqual => Value::Boolean(left != eval(b)?),
                    B::Less => Value::Boolean(integer(left)? < integer(eval(b)?)?),
                    B::Greater => Value::Boolean(integer(left)? > integer(eval(b)?)?),
                    B::LessEqual => Value::Boolean(integer(left)? <= integer(eval(b)?)?),
                    B::GreaterEqual => Value::Boolean(integer(left)? >= integer(eval(b)?)?),
                    B::Add => checked(integer(left)?.checked_add(integer(eval(b)?)?))?,
                    B::Subtract => checked(integer(left)?.checked_sub(integer(eval(b)?)?))?,
                    B::Multiply => checked(integer(left)?.checked_mul(integer(eval(b)?)?))?,
                    B::Divide => checked(integer(left)?.checked_div(integer(eval(b)?)?))?,
                }
            }
        })
    }
}

fn contains(ty: &TypeExpr, value: &Value) -> bool {
    match (ty, value) {
        (TypeExpr::Boolean, Value::Boolean(_)) => true,
        (TypeExpr::Integer { min, max }, Value::Integer(n)) => min <= n && n <= max,
        (TypeExpr::Enum { values }, Value::Symbol(name)) => values.contains(name),
        _ => false,
    }
}

fn width(ty: &TypeExpr) -> Result<usize> {
    let n = match ty {
        TypeExpr::Integer { min, max } => {
            usize::try_from(i128::from(*max) - i128::from(*min) + 1).ok()
        }
        TypeExpr::Enum { values } => Some(values.len()),
        TypeExpr::Boolean => Some(2),
        _ => None,
    };
    n.filter(|n| (1..=100_000).contains(n))
        .ok_or_else(|| limit("invalid parameter domain or more than 100000 values"))
}

fn argument(ty: &TypeExpr, index: usize) -> Result<Value> {
    match ty {
        TypeExpr::Boolean => Ok(Value::Boolean(index != 0)),
        TypeExpr::Integer { min, .. } => checked(min.checked_add(index as i64)),
        TypeExpr::Enum { values } => Ok(Value::Symbol(values[index].clone())),
        _ => Err(invalid("non-scalar parameter")),
    }
}

pub(super) fn check(p: &Program<'_>, states: &Cover) -> Result<usize> {
    let mut eval = Eval {
        remaining: 100_000_000,
    };
    let initial = p
        .initial
        .iter()
        .map(|t| eval.run(t, &[], &[]))
        .collect::<Result<Vec<_>>>()?;
    if !states.contains(&initial) {
        return Err(invalid("certificate omits the initial state"));
    }
    for (row, state) in states.iter().enumerate() {
        if state.len() != p.fields.len()
            || !p.fields.iter().zip(state).all(|(ty, v)| contains(ty, v))
        {
            return Err(invalid(format!(
                "certificate state {} is outside the declared domains",
                row + 1
            )));
        }
        for (i, claim) in p.claims.iter().enumerate() {
            if !boolean(eval.run(claim, state, &[])?)? {
                return Err(invalid(format!(
                    "certificate state {} violates invariant {}",
                    row + 1,
                    i + 1
                )));
            }
        }
    }

    let mut attempts = 0usize;
    for rule in &p.rules {
        let widths = rule
            .params
            .iter()
            .map(|t| width(t))
            .collect::<Result<Vec<_>>>()?;
        let count = widths
            .iter()
            .try_fold(1usize, |n, w| n.checked_mul(*w))
            .filter(|&n| n <= 100_000)
            .ok_or_else(|| limit("too many parameter combinations"))?;
        attempts = states
            .len()
            .checked_mul(count)
            .and_then(|n| attempts.checked_add(n))
            .filter(|&n| n <= 20_000_000)
            .ok_or_else(|| limit("more than 20000000 call attempts"))?;
        // Mixed-radix enumeration includes every argument tuple, including
        // the one empty tuple of a parameterless action.
        for mut index in 0..count {
            let mut args = Vec::new();
            for (ty, radix) in rule.params.iter().zip(&widths) {
                args.push(argument(ty, index % radix)?);
                index /= radix;
            }
            'state: for state in states {
                for guard in &rule.guards {
                    if !boolean(eval.run(guard, state, &args)?)? {
                        continue 'state;
                    }
                }
                let mut next = state.clone();
                for (i, rhs) in &rule.writes {
                    next[*i] = eval.run(rhs, state, &args)?;
                }
                if !states.contains(&next) {
                    return Err(invalid(format!(
                        "certificate is not closed under {}{args:?} from {state:?}",
                        rule.name
                    )));
                }
            }
        }
    }
    Ok(attempts)
}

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

#[derive(Debug, Clone)]
pub(super) struct Obligation {
    // Charge even reused work against the full verification limits so a
    // newly issued certificate will also pass a standalone verification.
    cost: usize,
    pub reused: bool,
}

#[derive(Debug, Default, Clone)]
pub(super) struct Report {
    pub checked_calls: usize,
    pub reused_calls: usize,
    pub claims: Vec<Obligation>,
    pub actions: Vec<Obligation>,
}

/// Only a successful, full check creates a baseline. No persisted cache or
/// caller-supplied skip mask can authorize reuse. The cover stays immutable.
#[derive(Debug)]
pub(super) struct Baseline<'a> {
    program: Program<'a>,
    states: Cover,
    report: Report,
}

impl<'a> Baseline<'a> {
    pub fn new(program: Program<'a>, states: Cover) -> Result<Self> {
        let report = check(&program, &states)?;
        Ok(Self {
            program,
            states,
            report,
        })
    }

    pub fn report(&self) -> &Report {
        &self.report
    }
    pub fn states(&self) -> &Cover {
        &self.states
    }

    pub fn compare(&self, candidate: &Program<'_>) -> Result<Report> {
        if self.program.fields != candidate.fields {
            return Err(Error::new(
                "state domains changed, issue a fresh certificate",
            ));
        }
        evaluate(candidate, &self.states, Some(self))
    }
}

impl Eval {
    fn reuse(&mut self, prior: &Obligation) -> Result<Obligation> {
        self.remaining = self
            .remaining
            .checked_sub(prior.cost)
            .ok_or_else(|| limit("expression budget exhausted"))?;
        Ok(Obligation {
            cost: prior.cost,
            reused: true,
        })
    }
}

pub(super) fn check(p: &Program<'_>, states: &Cover) -> Result<Report> {
    evaluate(p, states, None)
}

fn evaluate(p: &Program<'_>, states: &Cover, baseline: Option<&Baseline<'_>>) -> Result<Report> {
    let mut report = Report::default();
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
    }
    // A claim depends only on the cover, field schema and its expanded
    // expression. Closure is separately established for every candidate rule.
    for (i, claim) in p.claims.iter().enumerate() {
        if let Some(base) = baseline.filter(|b| b.program.claims.get(i) == Some(claim)) {
            report.claims.push(eval.reuse(&base.report.claims[i])?);
            continue;
        }
        let start = eval.remaining;
        for (row, state) in states.iter().enumerate() {
            if !boolean(eval.run(claim, state, &[])?)? {
                return Err(invalid(format!(
                    "certificate state {} violates invariant {}",
                    row + 1,
                    i + 1
                )));
            }
        }
        report.claims.push(Obligation {
            cost: start - eval.remaining,
            reused: false,
        });
    }

    let mut attempts = 0usize;
    for (i, rule) in p.rules.iter().enumerate() {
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
        let calls = states.len() * count;
        if let Some(base) = baseline.filter(|b| b.program.rules.get(i) == Some(rule)) {
            report.actions.push(eval.reuse(&base.report.actions[i])?);
            report.reused_calls += calls;
            continue;
        }
        report.checked_calls += calls;
        let start = eval.remaining;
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
        report.actions.push(Obligation {
            cost: start - eval.remaining,
            reused: false,
        });
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Model, parse};

    #[test]
    fn reuse_agrees_with_a_fresh_check_across_revisions() {
        // Keep one validated set of states and vary the initial state, a
        // definition, a guard, a parameter domain and a simultaneous update.
        let source = |initial, cap, guard, width, delta| {
            format!(
                "system \"Counter\"\nstate\n  n: 0..3 initially {initial}\ndefine valid as n <= {cap}\nalways valid\naction tick(k: 0..{width})\n  only when n < {guard}\n  n becomes n + k + {delta}\naction clear\n  n becomes 0\n"
            )
        };
        let base = parse(&source(0, 2, 2, 1, 0)).unwrap();
        Model::compile(&base).unwrap();
        let cover = (0..=2).map(|n| vec![Value::Integer(n)]).collect();
        let session = Baseline::new(Program::lower(&base).unwrap(), cover).unwrap();
        let mut passed = 0;
        for i in 0..1024 {
            let digit = |n: usize| (i >> (2 * n)) & 3;
            let source = source(digit(0), digit(1), digit(2), digit(3), digit(4));
            let spec = parse(&source).unwrap();
            Model::compile(&spec).unwrap();
            let candidate = Program::lower(&spec).unwrap();
            let fresh = check(&candidate, session.states());
            let incremental = session.compare(&candidate);
            assert_eq!(fresh.is_ok(), incremental.is_ok(), "{source}");
            if let Ok(work) = incremental {
                passed += 1;
                assert_eq!(
                    work.checked_calls + work.reused_calls,
                    fresh.unwrap().checked_calls
                );
                assert!(work.actions[1].reused);
                assert_eq!(work.claims[0].reused, digit(1) == 2);
                assert_eq!(
                    work.actions[0].reused,
                    (digit(2), digit(3), digit(4)) == (2, 1, 0)
                );
            }
        }
        assert!(passed > 0 && passed < 1024);
    }
}

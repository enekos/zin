//! Translate a restricted, explicitly unbounded interpretation of integer
//! invariants into Lean. No identifiers, comments or code come from the input.
use super::program::{Program, Term};
use crate::ast::{BinaryOperator as B, TypeExpr, UnaryOperator as U};
use crate::{Error, ErrorKind, Model, Result, Spec, Value};
use std::fmt::Write as _;

const MAX_SOURCE: usize = 256 * 1024;

fn unsupported() -> Error {
    Error::new(
        "the Lean backend supports integer fields and parameters, linear arithmetic, comparisons and logical connectives only",
    )
}

fn expr(t: &Term) -> Result<String> {
    Ok(match t {
        Term::Constant(Value::Integer(n)) => format!("({n} : Int)"),
        Term::Constant(Value::Boolean(true)) => "True".into(),
        Term::Constant(Value::Boolean(false)) => "False".into(),
        Term::Field(i) => format!("s.x{i}"),
        Term::Param(i) => format!("p{i}"),
        Term::Unary(U::Not, v) => format!("(¬ {})", expr(v)?),
        Term::Unary(U::Negate, v) => format!("(- {})", expr(v)?),
        Term::Binary(op, l, r) => {
            let symbol = match op {
                B::Or => "∨",
                B::And => "∧",
                B::Implies => "→",
                B::Equal => "=",
                B::NotEqual => "≠",
                B::Less => "<",
                B::LessEqual => "≤",
                B::Greater => ">",
                B::GreaterEqual => "≥",
                B::Add => "+",
                B::Subtract => "-",
                B::Multiply
                    if matches!(**l, Term::Constant(Value::Integer(_)))
                        || matches!(**r, Term::Constant(Value::Integer(_))) =>
                {
                    "*"
                }
                B::Multiply | B::Divide => return Err(unsupported()),
            };
            format!("({} {symbol} {})", expr(l)?, expr(r)?)
        }
        Term::Constant(_) | Term::If(..) => return Err(unsupported()),
    })
}

fn check_size(source: &str) -> Result<()> {
    if source.len() > MAX_SOURCE {
        return Err(Error::of(
            ErrorKind::Limit,
            None,
            "Lean proof source exceeds 256 KiB",
        ));
    }
    Ok(())
}

pub(crate) fn generate(spec: &Spec) -> Result<String> {
    Model::compile(spec)?;
    let p = Program::lower(spec).map_err(|e| spec.locate(e))?;
    if p.fields.is_empty()
        || !p
            .fields
            .iter()
            .chain(p.rules.iter().flat_map(|r| &r.params))
            .all(|ty| matches!(ty, TypeExpr::Integer { .. }))
    {
        return Err(unsupported());
    }
    let mut out = String::from(
        "import Std\n\n-- All fields and parameters range over Int. Only explicit guards constrain calls.\n-- Fields, steps and parameters are numbered in declaration order from zero.\nnamespace ZinProof\n\nstructure State where\n",
    );
    for i in 0..p.fields.len() {
        let _ = writeln!(out, "  x{i} : Int");
    }
    let initial = p
        .initial
        .iter()
        .map(expr)
        .collect::<Result<Vec<_>>>()?
        .join(", ");
    let invariant = p
        .claims
        .iter()
        .map(expr)
        .collect::<Result<Vec<_>>>()?
        .join(" ∧\n  ");
    let _ = writeln!(
        out,
        "\ndef initial : State := ⟨{initial}⟩\n\ndef Invariant (s : State) : Prop :=\n  {invariant}\n"
    );
    out.push_str("inductive Run : State → State → Prop where\n  | start (s : State) : Run s s\n");
    for (i, rule) in p.rules.iter().enumerate() {
        let _ = write!(out, "  | step{i} (o s : State)");
        for j in 0..rule.params.len() {
            let _ = write!(out, " (p{j} : Int)");
        }
        out.push_str(" : Run o s → ");
        for g in &rule.guards {
            let _ = write!(out, "{} → ", expr(g)?);
        }
        let mut next = (0..p.fields.len())
            .map(|i| format!("s.x{i}"))
            .collect::<Vec<_>>();
        for (index, t) in &rule.writes {
            next[*index] = expr(t)?;
        }
        let _ = writeln!(out, "Run o ⟨{}⟩", next.join(", "));
        check_size(&out)?;
    }
    out.push_str(
        r#"
theorem preserves (o s : State) (h : Run o s) : Invariant o → Invariant s := by
  induction h <;> simp only [Invariant] at * <;> omega

theorem safety (s : State) (h : Run initial s) : Invariant s := by
  apply preserves initial s h
  simp only [Invariant, initial] <;> omega

end ZinProof
#check ZinProof.safety
"#,
    );
    check_size(&out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    const TRANSFER: &str = include_str!("../../examples/proofs/transfer.zin");

    #[test]
    fn arithmetic_translation_matches_the_reviewed_theorems() {
        let expected = include_str!("../../tests/oracles/Transfer.lean");
        for text in [
            TRANSFER.to_owned(),
            TRANSFER.replace("1..4", "-3..30"),
            TRANSFER
                .replace("Conserved funds", "end ZinProof #eval IO.println")
                .replace("send(", "safety("),
        ] {
            assert_eq!(generate(&parse(&text).unwrap()).unwrap(), expected);
        }
        let no_guard = TRANSFER.replace("  only when amount > 0\n", "");
        assert_ne!(generate(&parse(&no_guard).unwrap()).unwrap(), expected);
    }

    #[test]
    fn unsupported_operators_do_not_disappear() {
        for expression in [
            "amount * amount",
            "amount / 2",
            "if left > 0 then amount else 0",
        ] {
            let text = TRANSFER.replace("left - amount", &format!("left - ({expression})"));
            let err = generate(&parse(&text).unwrap()).unwrap_err();
            assert!(err.message.contains("linear arithmetic"), "{err}");
        }
    }
}

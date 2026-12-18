//! A finite safety certificate is a closed set, not a trusted search log.
//! The header binds metadata. None of its fields authorize skipping a check.
mod kernel;
pub(crate) mod lean;
mod program;

use crate::ast::PropertyKind;
use crate::{Error, Json, Model, Result, Spec, Value, Verification, value_json};
use kernel::Cover;
use program::{Program, limit};
use std::fmt::Write as _;

pub(crate) const MAX_BYTES: u64 = 16 * 1024 * 1024;
const MAX_ROW: usize = 64 * 1024;

fn header(spec: &Spec, count: usize) -> String {
    let names = spec.state.iter().map(|f| Json::str(&f.name)).collect();
    let claims = spec
        .properties
        .iter()
        .filter(|p| !p.known && matches!(p.kind, PropertyKind::Always | PropertyKind::Never))
        .map(|p| Json::str(p.display()))
        .collect();
    Json::object([
        ("zin", Json::str("safety/1")),
        ("fingerprint", Json::str(&spec.fingerprint)),
        ("fields", Json::Array(names)),
        ("invariants", Json::Array(claims)),
        ("states", Json::count(count)),
    ])
    .to_compact()
}

fn check_size(spec: &Spec, count: usize) -> Result<()> {
    if count == 0 {
        return Err(Error::new("empty safety certificate"));
    }
    if count > spec.state_limit
        || count > 100_000
        || spec.state.len().saturating_mul(count) > 500_000
    {
        return Err(limit("state limit, 100000 rows or 500000 cells exceeded"));
    }
    Ok(())
}

pub(crate) fn issue(spec: &Spec, verified: &Verification) -> Result<String> {
    let program = Program::lower(spec).map_err(|e| spec.locate(e))?;
    let count = verified.graph.state_count();
    check_size(spec, count)?;
    if verified.reduced {
        return Err(Error::new("safety certificates require the full graph"));
    }
    let mut cover = Cover::new();
    let mut size = 0;
    for i in 0..count {
        let mut state = verified.state(i as u32);
        let mut row = Vec::new();
        for field in &spec.state {
            let value = state
                .remove(&field.name)
                .ok_or_else(|| Error::new("missing proof field"))?;
            if let Value::Symbol(text) = &value {
                size += text.len();
                if size > MAX_BYTES as usize {
                    return Err(limit("more than 16 MiB"));
                }
            }
            row.push(value);
        }
        if !cover.insert(row) {
            return Err(Error::new("duplicate decoded proof state"));
        }
    }
    kernel::check(&program, &cover)?;
    let mut text = header(spec, count);
    text.push('\n');
    for row in cover {
        let record = Json::Array(row.iter().map(value_json).collect()).to_compact();
        if record.len() > MAX_ROW || text.len() + record.len() + 1 > MAX_BYTES as usize {
            return Err(limit("more than 64 KiB per state or 16 MiB total"));
        }
        let _ = writeln!(text, "{record}");
    }
    Ok(text)
}

fn decode(spec: &Spec, text: &str) -> Result<Cover> {
    let text = text
        .strip_suffix('\n')
        .ok_or_else(|| Error::new("truncated safety certificate"))?;
    let mut lines = text.split('\n');
    let first = lines.next().unwrap_or_default();
    let count = lines.clone().count();
    check_size(spec, count)?;
    if first != header(spec, count) {
        return Err(Error::new(
            "expected a canonical safety/1 header for this specification and state count",
        ));
    }
    let mut cover = Cover::new();
    for line in lines {
        if line.len() > MAX_ROW {
            return Err(limit("state exceeds 64 KiB"));
        }
        let invalid =
            || Error::new("expected a canonical row of scalar values in the safety certificate");
        let record = Json::parse(line).map_err(|_| invalid())?;
        if record.to_compact() != line {
            return Err(invalid());
        }
        let Json::Array(values) = record else {
            return Err(invalid());
        };
        if values.len() != spec.state.len() {
            return Err(invalid());
        }
        let row = values
            .into_iter()
            .map(|v| match v {
                Json::Int(n) => Ok(Value::Integer(n)),
                Json::Bool(b) => Ok(Value::Boolean(b)),
                Json::Str(s) => Ok(Value::Symbol(s)),
                _ => Err(invalid()),
            })
            .collect::<Result<Vec<_>>>()?;
        if cover.last().is_some_and(|last| last >= &row) {
            return Err(Error::new("proof states must be distinct and sorted"));
        }
        cover.insert(row);
    }
    Ok(cover)
}

pub(crate) fn verify(spec: &Spec, text: &str) -> Result<String> {
    // Type-check the input. Discard compiled code before checking evidence.
    Model::compile(spec)?;
    let p = Program::lower(spec).map_err(|e| spec.locate(e))?;
    let cover = decode(spec, text)?;
    let attempts = kernel::check(&p, &cover)?;
    Ok(format!(
        "verified safety/1 for {}: {} ordinary always/never claims, {} cover states, {attempts} calls checked\nOnly state invariants are certified. Other properties and scenarios are outside this proof.\n",
        spec.name,
        p.claims.len(),
        cover.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ErrorKind, parse};

    #[test]
    fn every_three_state_cover_matches_the_definition() {
        // Every partial function on three states, eight safety predicates,
        // eight proposed covers. Count refusals as having no successor.
        for table in 0..64usize {
            let next = |s: usize| (table >> (2 * s)) & 3;
            let [a, b, c] = [0, 1, 2].map(next);
            for mask in 0..8usize {
                let source = format!(
                    "system \"Cover\"\nstate\n  q: 0..2 initially 0\naction tick\n  only when if q is 0 then {} else if q is 1 then {} else {}\n  q becomes if q is 0 then {} else if q is 1 then {} else {}\nalways if q is 0 then {} else if q is 1 then {} else {}\n",
                    a != 3,
                    b != 3,
                    c != 3,
                    a.min(2),
                    b.min(2),
                    c.min(2),
                    mask & 1 != 0,
                    mask & 2 != 0,
                    mask & 4 != 0
                );
                let spec = parse(&source).unwrap();
                Model::compile(&spec).unwrap();
                let p = Program::lower(&spec).unwrap();
                for set in 0..8usize {
                    let cover = (0..3)
                        .filter(|s| set & (1 << s) != 0)
                        .map(|s| vec![Value::Integer(s)])
                        .collect();
                    let expected = set & 1 != 0
                        && set & !mask == 0
                        && (0..3).all(|s| {
                            set & (1 << s) == 0 || next(s) == 3 || set & (1 << next(s)) != 0
                        });
                    assert_eq!(
                        kernel::check(&p, &cover).is_ok(),
                        expected,
                        "{table} {mask} {set}"
                    );
                }
            }
        }
    }

    #[test]
    fn matching_metadata_cannot_bless_false_evidence() {
        let source = "system \"Count\"\nstate\n  n: 0..3 initially 0\naction inc\n  only when n < 2\n  n becomes n + 1\nnever n is 3\n";
        let spec = parse(source).unwrap();
        for (rows, why) in [
            ("[1]\n[2]\n", "initial state"),
            ("[0]\n[1]\n", "not closed"),
            ("[0]\n[1]\n[2]\n[3]\n", "violates invariant"),
            ("[0]\n[4]\n", "outside"),
            ("[true]\n", "initial state"),
        ] {
            let text = format!("{}\n{rows}", header(&spec, rows.lines().count()));
            let err = verify(&spec, &text).unwrap_err();
            assert_eq!(err.kind, ErrorKind::Violation);
            assert!(err.message.contains(why), "{err}");
        }
    }

    #[test]
    fn forged_covers_cannot_hide_arithmetic_faults() {
        for expression in ["1 / x", "9223372036854775807 + x + 1"] {
            let spec = parse(&format!("system \"Fault\"\nstate\n  x: 0..1 initially 0\naction step\n  x becomes {expression}\nalways x >= 0\n")).unwrap();
            let text = format!("{}\n[0]\n", header(&spec, 1));
            assert!(verify(&spec, &text).is_err());
        }
    }
}

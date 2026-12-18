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

fn invariants(spec: &Spec) -> impl Iterator<Item = &crate::ast::Property> {
    spec.properties
        .iter()
        .filter(|p| !p.known && matches!(p.kind, PropertyKind::Always | PropertyKind::Never))
}

fn header(spec: &Spec, count: usize) -> String {
    let names = spec.state.iter().map(|f| Json::str(&f.name)).collect();
    let claims = invariants(spec).map(|p| Json::str(p.display())).collect();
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
    encode(spec, &cover)
}

fn encode(spec: &Spec, cover: &Cover) -> Result<String> {
    let mut text = header(spec, cover.len());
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

/// Say which part of a rejected header disagrees. The header is untrusted,
/// so quote only values short and plain enough to print.
fn mismatch(spec: &Spec, first: &str, count: usize) -> Error {
    let canonical = || {
        Error::new("expected a canonical safety/1 header for this specification and state count")
    };
    if first.len() > MAX_ROW {
        return canonical();
    }
    let Ok(found) = Json::parse(first) else {
        return canonical();
    };
    let plain = |key| {
        found.get(key).and_then(Json::as_str).filter(|text| {
            text.len() <= 32
                && text
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'/' || b == b'.')
        })
    };
    if found.get("zin").and_then(Json::as_str) != Some("safety/1") {
        return Error::new(match plain("zin") {
            Some(version) => {
                format!("unsupported certificate format {version}; this zin reads safety/1")
            }
            None => "expected a safety/1 certificate".to_owned(),
        });
    }
    if found.get("fingerprint").and_then(Json::as_str) != Some(&spec.fingerprint) {
        let issued = plain("fingerprint").map_or(String::new(), |f| format!(" {f}"));
        return Error::new(format!(
            "the certificate was issued for a different specification{issued}; this one is {}. \
             Verify it with its own source and pass a revision with --against",
            spec.fingerprint
        ));
    }
    if found.get("states") != Some(&Json::count(count)) {
        return Error::new(format!(
            "the certificate header and its {count} rows disagree on the state count; \
             the file is truncated or padded"
        ));
    }
    canonical()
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
        return Err(mismatch(spec, first, count));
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

#[derive(Debug)]
pub(crate) struct Session<'a> {
    spec: &'a Spec,
    baseline: kernel::Baseline<'a>,
}

fn program(spec: &Spec) -> Result<Program<'_>> {
    // Type-check the input. Discard compiled code before checking evidence.
    Model::compile(spec)?;
    Program::lower(spec).map_err(|e| spec.locate(e))
}

pub(crate) fn verify<'a>(spec: &'a Spec, text: &str) -> Result<Session<'a>> {
    let p = program(spec)?;
    let cover = decode(spec, text)?;
    Ok(Session {
        spec,
        baseline: kernel::Baseline::new(p, cover)?,
    })
}

pub(crate) struct Summary<'a> {
    spec: &'a Spec,
    states: usize,
    report: std::borrow::Cow<'a, kernel::Report>,
    revision: bool,
}

impl Session<'_> {
    pub fn summary(&self) -> Summary<'_> {
        Summary {
            spec: self.spec,
            states: self.baseline.states().len(),
            report: std::borrow::Cow::Borrowed(self.baseline.report()),
            revision: false,
        }
    }

    pub fn compare<'a>(
        &'a self,
        candidate: &'a Spec,
        issue: bool,
    ) -> Result<(Summary<'a>, Option<String>)> {
        let p = program(candidate)?;
        let cover = self.baseline.states();
        check_size(candidate, cover.len())?;
        if !self
            .spec
            .state
            .iter()
            .map(|f| &f.name)
            .eq(candidate.state.iter().map(|f| &f.name))
        {
            return Err(Error::new(
                "state fields changed, issue a fresh certificate",
            ));
        }
        let report = self.baseline.compare(&p)?;
        let data = issue.then(|| encode(candidate, cover)).transpose()?;
        Ok((
            Summary {
                spec: candidate,
                states: cover.len(),
                report: std::borrow::Cow::Owned(report),
                revision: true,
            },
            data,
        ))
    }
}

impl Summary<'_> {
    pub fn text(&self) -> String {
        let mut out = format!(
            "verified safety/1 for {}: {} ordinary always/never claims, {} cover states, {} calls checked\n",
            self.spec.name,
            self.report.claims.len(),
            self.states,
            self.report.checked_calls
        );
        if self.revision {
            let _ = writeln!(
                out,
                "  reused {} invariants and {} call checks from the baseline",
                self.report.claims.iter().filter(|o| o.reused).count(),
                self.report.reused_calls
            );
            for (claim, work) in invariants(self.spec).zip(&self.report.claims) {
                let _ = writeln!(
                    out,
                    "  {} {}",
                    if work.reused { "reused" } else { "checked" },
                    claim.display()
                );
            }
            for (action, work) in self.spec.actions.iter().zip(&self.report.actions) {
                let _ = writeln!(
                    out,
                    "  {} {}",
                    if work.reused { "reused" } else { "checked" },
                    action.name
                );
            }
        }
        out
    }

    pub fn json(&self, path: &str) -> Json {
        let claims = invariants(self.spec)
            .zip(&self.report.claims)
            .map(|(claim, work)| {
                Json::object([
                    ("property", Json::str(claim.display())),
                    ("reused", Json::Bool(work.reused)),
                ])
            })
            .collect();
        let actions = self
            .spec
            .actions
            .iter()
            .zip(&self.report.actions)
            .map(|(rule, work)| {
                Json::object([
                    ("action", Json::str(&rule.name)),
                    ("reused", Json::Bool(work.reused)),
                ])
            })
            .collect();
        Json::object([
            ("file", Json::str(path)),
            ("scope", Json::str("ordinary_state_invariants")),
            ("fingerprint", Json::str(&self.spec.fingerprint)),
            ("states", Json::count(self.states)),
            ("checked_calls", Json::count(self.report.checked_calls)),
            ("reused_calls", Json::count(self.report.reused_calls)),
            ("invariants", Json::Array(claims)),
            ("actions", Json::Array(actions)),
        ])
    }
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
    fn truncated_or_bit_flipped_account_proofs_cannot_seed_reuse() {
        let spec = parse(include_str!("../examples/account.zin")).unwrap();
        let data = issue(&spec, &crate::verify(&spec).unwrap()).unwrap();
        let mut bytes = data.as_bytes().to_vec();
        let p = program(&spec).unwrap();
        let accepted = |bytes: &[u8]| {
            std::str::from_utf8(bytes).is_ok_and(|text| {
                decode(&spec, text).is_ok_and(|cover| kernel::check(&p, &cover).is_ok())
            })
        };
        assert!(accepted(&bytes));
        // Here every state is reachable. Altering a row must either break
        // canonical encoding or lose a state needed for initiality/closure.
        for i in 0..bytes.len() {
            assert!(!accepted(&bytes[..i]));
            for bit in 0..8 {
                bytes[i] ^= 1 << bit;
                assert!(!accepted(&bytes), "byte {i} bit {bit}");
                bytes[i] ^= 1 << bit;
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

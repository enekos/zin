use super::{
    Arguments, Output, error_json, known_text, load_spec, span_json, trace_json, verification_json,
};
use crate::ast::Fairness;
use crate::properties::assumptions::{
    Catalog, Clause, Finding, MAX_TRACE_STEPS, Progress, Report, Scope, Stop, audit,
};
use crate::{Error, Json, Result, Spec, Verification};
use std::fmt::Write as _;

const SCHEMA: &str = "assumptions/1";
const DEFAULT_BUDGET: usize = 256;

pub(super) fn run(args: &[String]) -> Result<Output> {
    let args = Arguments::parse_with_flags(args, &["format", "max-subsets"], &["assumptions"])?;
    let path = args.one("specification file")?;
    let json = match args.option("format") {
        None | Some("text") => false,
        Some("json") => true,
        Some(other) => return Err(Error::usage(format!("unknown format '{other}'"))),
    };
    let budget = match args.option("max-subsets") {
        None => DEFAULT_BUDGET,
        Some(n) => n
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=4096).contains(n))
            .ok_or_else(|| Error::usage("--max-subsets needs an integer from 1 to 4096"))?,
    };
    let mut phase = "baseline";
    let result = load_spec(path).and_then(|spec| {
        let verified = crate::verify(&spec)?;
        phase = "audit";
        let report = audit(&spec, &verified, budget).map_err(|e| spec.locate(e))?;
        let stdout = if json {
            format!(
                "{}\n",
                report_json(path, &spec, &verified, &report, budget).to_compact()
            )
        } else {
            text(&spec, &verified, &report, budget)
        };
        Ok(Output {
            code: if report.complete() { 0 } else { 2 },
            stdout,
            stderr: String::new(),
        })
    });
    match result {
        Err(err) if json => Ok(Output {
            code: err.kind.exit_code(),
            stdout: format!(
                "{}\n",
                Json::object([
                    ("zin", Json::str(SCHEMA)),
                    ("file", Json::str(path)),
                    ("complete", Json::Bool(false)),
                    ("phase", Json::str(phase)),
                    ("error", error_json(&err)),
                ])
                .to_compact()
            ),
            stderr: String::new(),
        }),
        other => other,
    }
}

fn kind(clause: &Clause) -> &'static str {
    match clause.kind {
        Fairness::Weak => "weak",
        Fairness::Strong => "strong",
        Fairness::Unfair => "unfair",
    }
}

fn scope(clause: &Clause) -> &'static str {
    match clause.scope {
        Scope::Action(_) => "each call",
        Scope::Actor(_) => "actor",
    }
}

fn location(spec: &Spec, line: usize) -> String {
    match spec.statement_span(line) {
        Some(s) if !s.file.is_empty() => format!("{}:{}", s.file, s.line),
        _ => format!("line {line}"),
    }
}

fn classification(finding: &Finding) -> &'static str {
    match finding {
        Finding::Safety => "safety",
        Finding::Reachability => "reachability",
        Finding::Vacuous => "vacuous",
        Finding::Progress(_) => "progress",
    }
}

fn stop(result: &Progress) -> Option<&'static str> {
    result.stopped.map(|stop| match stop {
        Stop::Trials => "max-subsets",
        Stop::SearchSpace => "search-space",
        Stop::TraceSteps => "trace-steps",
    })
}

fn text(spec: &Spec, verified: &Verification, report: &Report, budget: usize) -> String {
    let mut out = format!(
        "baseline ok {}\n{}",
        verified.summary(),
        known_text(verified)
    );
    let catalog = &report.catalog;
    let names = |mask, separator: &str| {
        let names = catalog
            .indices(mask)
            .map(|i| format!("#{} {}", i + 1, catalog.explicit[i].name))
            .collect::<Vec<_>>();
        if names.is_empty() {
            "none".to_string()
        } else {
            names.join(separator)
        }
    };
    for (i, c) in catalog.explicit.iter().enumerate() {
        let _ = writeln!(
            out,
            "  #{} {} ({} fairness, {}, {})",
            i + 1,
            c.name,
            kind(c),
            scope(c),
            location(spec, c.line)
        );
    }
    for c in &catalog.implicit {
        let _ = writeln!(
            out,
            "  fixed {} (implicit weak delivery, {})",
            c.name,
            location(spec, c.line)
        );
    }
    for (p, finding) in verified.properties.iter().zip(&report.findings) {
        let _ = writeln!(
            out,
            "{}  {} '{}'",
            location(spec, p.line),
            classification(finding),
            p.text
        );
        match finding {
            Finding::Safety | Finding::Reachability => out.push_str("  unaffected by fairness\n"),
            Finding::Vacuous => out.push_str("  trigger never reached, comparison skipped\n"),
            Finding::Progress(result) => {
                if result.minimal == [0] {
                    out.push_str("  holds without explicit fairness\n");
                } else if result.complete() {
                    let sets = result
                        .minimal
                        .iter()
                        .map(|&m| names(m, " + "))
                        .collect::<Vec<_>>()
                        .join(" or ");
                    let _ = writeln!(out, "  minimal sufficient sets: {sets}");
                } else {
                    let reason = match result.stopped {
                        Some(Stop::SearchSpace) => {
                            "too many alternative sets to enumerate".to_string()
                        }
                        Some(Stop::TraceSteps) => {
                            format!("the report's {MAX_TRACE_STEPS} trace steps are used up")
                        }
                        Some(Stop::Trials) | None => format!("--max-subsets {budget} reached"),
                    };
                    let _ = writeln!(
                        out,
                        "  inconclusive: {reason} after {}",
                        crate::counted(result.trials.len(), "trial", "trials")
                    );
                }
                if result.untested_omissions != 0 {
                    let _ = writeln!(
                        out,
                        "  single omissions not checked: {}",
                        names(result.untested_omissions, ", ")
                    );
                }
                if result.required != 0 {
                    let _ = writeln!(out, "  required: {}", names(result.required, ", "));
                }
                // A larger removal that contains one of these fails for the
                // same reason. Its trace stays in the JSON report.
                for trial in result.smallest_regressions() {
                    if let Some(trace) = &trial.regression {
                        let _ = writeln!(
                            out,
                            "  fails without {}\n{trace}",
                            names(catalog.full() ^ trial.kept, " + ")
                        );
                    }
                }
            }
        }
    }
    out
}

fn clause_json(spec: &Spec, verified: &Verification, c: &Clause, id: Option<usize>) -> Json {
    let model = &verified.model;
    let calls = model
        .calls
        .iter()
        .enumerate()
        .filter(|(_, call)| match c.scope {
            Scope::Action(i) => call.action == i,
            Scope::Actor(i) => model.actor_fairness[i].1[call.action],
        })
        .map(|(i, _)| Json::str(verified.call_text(crate::model::index32(i))))
        .collect();
    Json::object([
        ("id", id.map_or(Json::Null, Json::count)),
        ("name", Json::str(&c.name)),
        ("scope", Json::str(scope(c))),
        ("fairness", Json::str(kind(c))),
        (
            "span",
            spec.statement_span(c.line)
                .as_ref()
                .map_or(Json::Null, span_json),
        ),
        ("calls", Json::Array(calls)),
    ])
}

fn comparison(catalog: &Catalog, finding: &Finding) -> Json {
    let Finding::Progress(result) = finding else {
        return Json::Null;
    };
    let ids = |mask| Json::Array(catalog.indices(mask).map(|i| Json::count(i + 1)).collect());
    let trials = result
        .trials
        .iter()
        .map(|trial| {
            Json::object([
                ("kept", ids(trial.kept)),
                ("removed", ids(catalog.full() ^ trial.kept)),
                ("holds", Json::Bool(trial.regression.is_none())),
                (
                    "trace",
                    trial.regression.as_ref().map_or(Json::Null, trace_json),
                ),
            ])
        })
        .collect();
    Json::object([
        ("complete", Json::Bool(result.complete())),
        ("stopped", stop(result).map_or(Json::Null, Json::str)),
        ("required", ids(result.required)),
        ("untested_omissions", ids(result.untested_omissions)),
        (
            "minimal_sets",
            if result.complete() {
                Json::Array(result.minimal.iter().copied().map(ids).collect())
            } else {
                Json::Null
            },
        ),
        ("trials", Json::Array(trials)),
    ])
}

fn report_json(
    path: &str,
    spec: &Spec,
    verified: &Verification,
    report: &Report,
    budget: usize,
) -> Json {
    let catalog = &report.catalog;
    let clauses = |list: &[Clause], explicit: bool| {
        Json::Array(
            list.iter()
                .enumerate()
                .map(|(i, c)| clause_json(spec, verified, c, explicit.then_some(i + 1)))
                .collect(),
        )
    };
    let properties = verified
        .properties
        .iter()
        .zip(&report.findings)
        .map(|(p, f)| {
            Json::object([
                ("property", Json::str(&p.text)),
                (
                    "span",
                    spec.statement_span(p.line)
                        .as_ref()
                        .map_or(Json::Null, span_json),
                ),
                ("kind", Json::str(classification(f))),
                ("comparison", comparison(catalog, f)),
            ])
        })
        .collect();
    Json::object([
        ("zin", Json::str(SCHEMA)),
        ("version", Json::str(env!("CARGO_PKG_VERSION"))),
        ("complete", Json::Bool(report.complete())),
        ("fingerprint", Json::str(&spec.fingerprint)),
        ("max_subsets", Json::count(budget)),
        ("state_limit", Json::count(spec.state_limit)),
        ("baseline", verification_json(path, Some(spec), verified)),
        ("clauses", clauses(&catalog.explicit, true)),
        ("fixed", clauses(&catalog.implicit, false)),
        ("properties", Json::Array(properties)),
    ])
}

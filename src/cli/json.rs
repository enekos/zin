//! The JSON documents the commands print.
use super::text::statement_line;
use crate::induction::{Broken, Induction};
use crate::plan::state_json;
use crate::{Error, Json, Result, SourceSpan, Spec, Verification};

pub(super) fn span_json(span: &SourceSpan) -> Json {
    Json::object([
        ("file", Json::str(&span.file)),
        ("line", Json::count(span.line)),
        ("column", Json::count(span.column)),
        ("end_column", Json::count(span.end_column)),
    ])
}

pub(super) fn trace_json(trace: &crate::Trace) -> Json {
    Json::object([
        ("initial", state_json(&trace.initial)),
        (
            "steps",
            Json::Array(
                trace
                    .steps
                    .iter()
                    .map(|step| {
                        Json::object([
                            ("call", Json::str(step.call.clone())),
                            ("state", state_json(&step.state)),
                        ])
                    })
                    .collect(),
            ),
        ),
        ("loop_from", trace.loop_from.map_or(Json::Null, Json::count)),
    ])
}

pub(super) fn error_json(error: &Error) -> Json {
    let trace = error.trace.as_ref().map_or(Json::Null, trace_json);
    Json::object([
        ("kind", Json::str(error.kind.label())),
        ("code", Json::str(error.code())),
        ("line", error.line.map_or(Json::Null, Json::count)),
        ("span", error.source_span().map_or(Json::Null, span_json)),
        (
            "related",
            error.related_span().map_or(Json::Null, span_json),
        ),
        ("message", Json::str(error.message.clone())),
        ("trace", trace),
        (
            "fixes",
            Json::Array(
                error
                    .fixes()
                    .map(|fix| {
                        Json::object([
                            ("span", span_json(&fix.span)),
                            ("replacement", Json::str(fix.replacement.clone())),
                            ("label", Json::str(fix.label.clone())),
                        ])
                    })
                    .collect(),
            ),
        ),
    ])
}

pub(super) fn check_json(
    path: &str,
    spec: Option<&Spec>,
    result: &Result<Verification>,
    induction: Option<&Induction>,
) -> Json {
    let mut json = match result {
        Ok(verification) => verification_json(path, spec, verification),
        Err(error) => Json::object([
            ("file", Json::str(path)),
            ("ok", Json::Bool(false)),
            ("error", error_json(error)),
        ]),
    };
    if let (Json::Object(entries), Some(induction)) = (&mut json, induction) {
        entries.push(("inductive".to_string(), induction_json(spec, induction)));
    }
    json
}

pub(super) fn verification_json(
    path: &str,
    spec: Option<&Spec>,
    verification: &Verification,
) -> Json {
    Json::object([
        ("file", Json::str(path)),
        ("ok", Json::Bool(true)),
        ("system", Json::str(verification.model.name.clone())),
        ("states", Json::count(verification.graph.state_count())),
        ("calls", Json::count(verification.model.call_count())),
        (
            "attempted_calls",
            Json::count(
                verification
                    .graph
                    .state_count()
                    .saturating_mul(verification.model.call_count()),
            ),
        ),
        ("relabelings", Json::count(verification.graph.relabelings())),
        (
            "transitions",
            Json::count(verification.graph.transition_count()),
        ),
        ("up_to_symmetry", Json::Bool(verification.reduced)),
        ("terminal_states", Json::count(verification.terminal_states)),
        (
            "properties",
            Json::Array(
                verification
                    .properties
                    .iter()
                    .map(|property| {
                        let span = spec.and_then(|spec| spec.statement_span(property.line));
                        Json::object([
                            ("property", Json::str(property.text.clone())),
                            (
                                "line",
                                Json::count(span.as_ref().map_or(property.line, |s| s.line)),
                            ),
                            ("span", span.as_ref().map_or(Json::Null, span_json)),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "known_violations",
            Json::Array(
                verification
                    .known
                    .iter()
                    .map(|known| {
                        let span = spec.and_then(|spec| spec.statement_span(known.line));
                        Json::object([
                            ("property", Json::str(known.text.clone())),
                            ("reason", Json::str(known.reason.clone())),
                            (
                                "line",
                                Json::count(span.as_ref().map_or(known.line, |s| s.line)),
                            ),
                            ("span", span.as_ref().map_or(Json::Null, span_json)),
                            (
                                "run",
                                known.trace.as_ref().map_or(Json::Null, |trace| {
                                    Json::Array(
                                        trace
                                            .steps
                                            .iter()
                                            .map(|step| Json::str(step.call.clone()))
                                            .collect(),
                                    )
                                }),
                            ),
                            (
                                "loop_from",
                                known
                                    .trace
                                    .as_ref()
                                    .and_then(|trace| trace.loop_from)
                                    .map_or(Json::Null, Json::count),
                            ),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "scenarios",
            Json::Array(
                verification
                    .scenarios
                    .iter()
                    .map(|scenario| Json::str(scenario.name.clone()))
                    .collect(),
            ),
        ),
        (
            "notes",
            Json::Array(verification.notes.iter().map(Json::str).collect()),
        ),
        (
            "unguarded_reads",
            Json::Array(
                verification
                    .unguarded
                    .iter()
                    .map(|read| {
                        Json::object([
                            ("code", Json::str("read.unguarded")),
                            ("read", Json::str(read.read.clone())),
                            ("subject", Json::str(read.subject.clone())),
                            ("span", read.span.as_ref().map_or(Json::Null, span_json)),
                            ("message", Json::str(read.message.clone())),
                        ])
                    })
                    .collect(),
            ),
        ),
    ])
}

pub(super) fn induction_json(spec: Option<&Spec>, induction: &Induction) -> Json {
    let counterexample = induction
        .counterexample
        .as_ref()
        .map_or(Json::Null, |found| {
            let (property, message, line) = match &found.broken {
                Broken::Property { text, line } => (Json::str(text.clone()), Json::Null, *line),
                Broken::Fault { message, line } => (Json::Null, Json::str(message.clone()), *line),
            };
            let (file, line) = statement_line(spec, line);
            Json::object([
                ("state", state_json(&found.state)),
                ("call", Json::str(found.call.clone())),
                ("next", found.next.as_ref().map_or(Json::Null, state_json)),
                ("property", property),
                ("fault", message),
                ("file", Json::str(file)),
                ("line", Json::count(line)),
            ])
        });
    Json::object([
        ("holds", Json::Bool(induction.holds())),
        ("properties", Json::count(induction.properties)),
        (
            "well_typed_states",
            Json::count(induction.well_typed_states),
        ),
        (
            "satisfying_states",
            Json::count(induction.satisfying_states),
        ),
        ("counterexample", counterexample),
    ])
}

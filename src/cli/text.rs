//! The parts of a report that more than one command words the same way.
use crate::induction::{Broken, Induction};
use crate::{Spec, Verification};
use std::fmt::Write as _;

/// Each known violation, how it fails, and the run that shows it.
pub(super) fn known_text(verification: &Verification) -> String {
    let mut text = String::new();
    for known in &verification.known {
        let _ = writeln!(text, "  {} fails: {}", known.text, known.reason);
        if let Some(trace) = &known.trace {
            let _ = writeln!(text, "    run: {}", run_text(trace));
        }
    }
    text
}

pub(super) fn run_text(trace: &crate::Trace) -> String {
    if trace.steps.is_empty() {
        return "the initial state".to_string();
    }
    let calls: Vec<&str> = trace.steps.iter().map(|step| step.call.as_str()).collect();
    match trace.loop_from {
        Some(from) => format!(
            "{}, then forever {}",
            calls.get(..from).unwrap_or_default().join(", "),
            calls.get(from..).unwrap_or_default().join(", ")
        ),
        None => calls.join(", "),
    }
}

pub(super) fn induction_text(spec: Option<&Spec>, induction: &Induction) -> String {
    if induction.properties == 0 {
        return "  note: there are no always or never properties to check for induction\n"
            .to_string();
    }
    let (properties, hold) = if induction.properties == 1 {
        ("the always/never property".to_string(), "holds")
    } else {
        (
            format!("the {} always/never properties", induction.properties),
            "hold",
        )
    };
    let Some(found) = &induction.counterexample else {
        return format!(
            "  inductive: {properties} still {hold} after every call from any of the {} of {} well-typed states where {} {hold}\n",
            induction.satisfying_states,
            induction.well_typed_states,
            if induction.properties == 1 {
                "it"
            } else {
                "they"
            },
        );
    };
    let place = |line: usize| match statement_line(spec, line) {
        (file, line) if !file.is_empty() => format!("{file}:{line}"),
        (_, line) => format!("line {line}"),
    };
    let mut text = match &found.broken {
        Broken::Property { text, line } => format!(
            "  not inductive: {} breaks '{text}' ({}) from a state where {properties} {hold}\n",
            found.call,
            place(*line)
        ),
        Broken::Fault { message, line } => format!(
            "  not inductive: {} faults ({}) from a state where {properties} {hold}: {message}\n",
            found.call,
            place(*line)
        ),
    };
    let _ = writeln!(text, "    state: {}", crate::display_state(&found.state));
    let _ = writeln!(
        text,
        "    {}  ->  {}",
        found.call,
        found.next.as_ref().map_or_else(
            || "fault".to_string(),
            |next| crate::display_changes(&found.state, next)
        )
    );
    text.push_str(match found.broken {
        Broken::Property { .. } => {
            "  no reachable state looks like this one, but the properties do not rule it out; add an 'always' that does, so that each call preserves them on its own\n"
        }
        Broken::Fault { .. } => {
            "  no reachable state looks like this one, but the properties do not rule it out; add an 'always' that does, or an 'only when' guard that refuses the call there\n"
        }
    });
    text
}

/// The file and line of a statement, or `line N` for standard input.
pub(super) fn statement_line(spec: Option<&Spec>, line: usize) -> (String, usize) {
    spec.and_then(|spec| spec.statement_span(line))
        .map_or((String::new(), line), |span| (span.file, span.line))
}

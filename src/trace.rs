use crate::ast::ActionCall;
use crate::json::Json;
use crate::model::Model;
use crate::monitor::{Monitor, arguments_from_json};
use crate::{Error, ErrorKind, Result};
use std::io::BufRead;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TraceReport {
    pub events: usize,
    pub runs: usize,
}

fn malformed(line: usize, message: impl AsRef<str>) -> Error {
    Error::usage(format!("trace line {line}: {}", message.as_ref()))
}

/// A monitor's error, placed on a line of the log.
fn on_line(line: usize, error: Error) -> Error {
    Error::of(
        error.kind,
        None,
        format!("trace line {line}: {}", error.message),
    )
}

/// Checks a recorded execution, one JSON event per line, against the model.
pub fn check_trace(model: &Model, events: &str) -> Result<TraceReport> {
    check_trace_reader(model, events.as_bytes(), u64::MAX)
}

/// Replays JSONL incrementally. The byte limit applies to the entire input,
/// including blank lines. One extra byte distinguishes EOF from a truncated last event.
pub fn check_trace_reader(model: &Model, reader: impl BufRead, limit: u64) -> Result<TraceReport> {
    let mut reader = reader.take(limit.saturating_add(1));
    let mut consumed = 0u64;
    let mut line = 0;
    let mut text = String::new();
    let mut monitor = Monitor::new(model.clone());
    let mut report = TraceReport { events: 0, runs: 1 };
    loop {
        line += 1;
        text.clear();
        let bytes = reader
            .read_line(&mut text)
            .map_err(|e| malformed(line, e.to_string()))?;
        if bytes == 0 {
            break;
        }
        consumed += bytes as u64;
        if consumed > limit {
            return Err(Error::usage(format!("trace is larger than {limit} bytes")));
        }
        if text.trim().is_empty() {
            continue;
        }
        let event = Json::parse(&text).map_err(|message| malformed(line, message))?;
        if !matches!(event, Json::Object(_)) {
            return Err(malformed(line, "each line must be a JSON object"));
        }
        if event.get("reset") == Some(&Json::Bool(true)) {
            monitor.reset();
            if report.events > 0 {
                report.runs += 1;
            }
            continue;
        }
        let name = event
            .get("action")
            .and_then(Json::as_str)
            .ok_or_else(|| malformed(line, "missing \"action\""))?;
        let accepted = match event.get("outcome").map(Json::as_str) {
            None | Some(Some("accepted")) => true,
            Some(Some("rejected")) => false,
            Some(_) => {
                return Err(malformed(
                    line,
                    "\"outcome\" must be \"accepted\" or \"rejected\"",
                ));
            }
        };
        let arguments =
            arguments_from_json(event.get("args")).map_err(|message| malformed(line, message))?;
        let call = ActionCall::new(name, arguments);
        check_actor(&monitor, &event, name).map_err(|message| malformed(line, message))?;
        monitor
            .record(&call, accepted)
            .map_err(|error| on_line(line, error))?;
        report.events += 1;
        if let Some(observed) = event.get("state") {
            let Json::Object(entries) = observed else {
                return Err(malformed(line, "\"state\" must be an object"));
            };
            monitor.confirm(entries).map_err(|error| {
                if error.kind == ErrorKind::Violation {
                    let call = monitor.describe(&call).unwrap_or_else(|_| name.to_string());
                    on_line(
                        line,
                        Error::of(error.kind, None, format!("after {call}, {}", error.message)),
                    )
                } else {
                    on_line(line, error)
                }
            })?;
        }
    }
    Ok(report)
}

/// An event may say who took the action; it must be the specification's actor.
fn check_actor(monitor: &Monitor, event: &Json, name: &str) -> std::result::Result<(), String> {
    let Some(claimed) = event.get("actor") else {
        return Ok(());
    };
    let declared = monitor
        .model()
        .actions
        .iter()
        .find(|action| action.name == name)
        .and_then(|action| action.actor.as_deref());
    match (claimed.as_str(), declared) {
        (Some(claimed), Some(declared)) if claimed == declared => Ok(()),
        (Some(claimed), Some(declared)) => Err(format!(
            "{claimed} took {name}, but the specification says only {declared} does"
        )),
        (Some(_), None) => Ok(()),
        (None, _) => Err("\"actor\" must be a string".to_string()),
    }
}

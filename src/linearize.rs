//! Concurrent histories, checked for linearizability against the model.
//!
//! `zin trace` needs the order in which calls took effect. A concurrent run
//! only records when each call started and when it returned; calls that
//! overlap in time may have taken effect in either order. [`check_history`]
//! searches for one order that respects real time (a call that returned
//! before another started comes first) and that the specification accepts
//! with the outcomes the implementation reported. It is the Wing–Gong
//! search with Lowe's memoisation: a state of the search is the set of calls
//! not yet placed together with the model state, and each is visited once.
//!
//! A call that never returned (the process crashed, the request timed out)
//! or whose outcome is unknown may have taken effect or not; the search tries
//! both.

use crate::ast::ActionCall;
use crate::json::Json;
use crate::model::{Model, resolve_call};
use crate::monitor::{Monitor, arguments_from_json};
use crate::{Error, ErrorKind, Result, display_state};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::BufRead;

/// The default number of search states visited before giving up.
pub const DEFAULT_SEARCH_LIMIT: usize = 1_000_000;

/// The most calls one history may hold.
const MAX_CALLS: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryReport {
    /// Calls in the history.
    pub calls: usize,
    /// Pairs of calls whose time spans overlap.
    pub overlapping: usize,
    /// Calls that may or may not have taken effect.
    pub uncertain: usize,
    /// For each key (the empty key for calls without one), in order of first
    /// appearance: one order that explains its calls, as `zin` prints them.
    /// A call the search decided never took effect is left out.
    pub orders: Vec<(String, Vec<String>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Accepted,
    Rejected,
    /// Returned, but the caller could not tell whether it took effect.
    Unknown,
}

#[derive(Debug)]
struct Operation {
    id: String,
    line: usize,
    call: u32,
    /// Position of the invocation among all events.
    start: usize,
    /// Position of the response, or `None` when the call never returned.
    end: Option<usize>,
    outcome: Outcome,
}

impl Operation {
    fn certain(&self) -> bool {
        self.end.is_some() && self.outcome != Outcome::Unknown
    }
}

/// The calls of one key: an independent instance of the system.
struct History {
    key: String,
    operations: Vec<Operation>,
    final_state: Option<Vec<(String, Json)>>,
}

fn malformed(line: usize, message: impl AsRef<str>) -> Error {
    Error::usage(format!("history line {line}: {}", message.as_ref()))
}

fn identifier(json: &Json) -> Option<String> {
    match json {
        Json::Int(raw) => Some(raw.to_string()),
        Json::Str(text) => Some(text.clone()),
        _ => None,
    }
}

/// Reads a history and splits it by key, in order of first appearance.
fn read_histories(model: &Model, reader: impl BufRead, limit: u64) -> Result<Vec<History>> {
    let mut reader = reader.take(limit.saturating_add(1));
    let mut consumed = 0u64;
    let mut line = 0;
    let mut text = String::new();
    let mut operations: Vec<Operation> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    let mut open: HashMap<String, usize> = HashMap::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut finals: Vec<(String, Vec<(String, Json)>)> = Vec::new();
    let mut position = 0;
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
            return Err(Error::usage(format!(
                "history is larger than {limit} bytes"
            )));
        }
        if text.trim().is_empty() {
            continue;
        }
        let event = Json::parse(&text).map_err(|message| malformed(line, message))?;
        if !matches!(event, Json::Object(_)) {
            return Err(malformed(line, "each line must be a JSON object"));
        }
        let key = match event.get("key") {
            None => String::new(),
            Some(raw) => identifier(raw)
                .ok_or_else(|| malformed(line, "\"key\" must be a number or a string"))?,
        };
        if !finals.is_empty() && event.get("final").is_none() {
            return Err(malformed(line, "\"final\" lines must come last"));
        }
        if let Some(id) = event.get("call") {
            let id = identifier(id)
                .ok_or_else(|| malformed(line, "\"call\" must be a number or a string"))?;
            if !seen_ids.insert(id.clone()) {
                return Err(malformed(line, format!("call {id} starts twice")));
            }
            if operations.len() == MAX_CALLS {
                return Err(malformed(
                    line,
                    format!("a history holds at most {MAX_CALLS} calls"),
                ));
            }
            let name = event
                .get("action")
                .and_then(Json::as_str)
                .ok_or_else(|| malformed(line, "missing \"action\""))?;
            let arguments = arguments_from_json(event.get("args"))
                .map_err(|message| malformed(line, message))?;
            let call = resolve_call(model, &ActionCall::new(name, arguments))
                .map_err(|error| malformed(line, error.message))?;
            open.insert(id.clone(), operations.len());
            keys.push(key);
            operations.push(Operation {
                id,
                line,
                call,
                start: position,
                end: None,
                outcome: Outcome::Unknown,
            });
        } else if let Some(id) = event.get("return") {
            let id = identifier(id)
                .ok_or_else(|| malformed(line, "\"return\" must be a number or a string"))?;
            let index = open
                .remove(&id)
                .ok_or_else(|| malformed(line, format!("call {id} returns before it starts")))?;
            let outcome = match event.get("outcome").map(Json::as_str) {
                None | Some(Some("unknown")) => Outcome::Unknown,
                Some(Some("accepted")) => Outcome::Accepted,
                Some(Some("rejected")) => Outcome::Rejected,
                Some(_) => {
                    return Err(malformed(
                        line,
                        "\"outcome\" must be \"accepted\", \"rejected\" or \"unknown\"",
                    ));
                }
            };
            if let Some(operation) = operations.get_mut(index) {
                operation.end = Some(position);
                operation.outcome = outcome;
            }
        } else if let Some(state) = event.get("final") {
            let Json::Object(entries) = state else {
                return Err(malformed(line, "\"final\" must be an object"));
            };
            if finals.iter().any(|(other, _)| *other == key) {
                return Err(malformed(line, "one \"final\" line per key"));
            }
            finals.push((key, entries.clone()));
        } else {
            return Err(malformed(
                line,
                "each line needs \"call\", \"return\" or \"final\"",
            ));
        }
        position += 1;
    }
    let mut histories: Vec<History> = Vec::new();
    for (operation, key) in operations.into_iter().zip(keys) {
        match histories.iter_mut().find(|history| history.key == key) {
            Some(history) => history.operations.push(operation),
            None => histories.push(History {
                key,
                operations: vec![operation],
                final_state: None,
            }),
        }
    }
    for (key, state) in finals {
        match histories.iter_mut().find(|history| history.key == key) {
            Some(history) => history.final_state = Some(state),
            None => histories.push(History {
                key,
                operations: Vec::new(),
                final_state: Some(state),
            }),
        }
    }
    Ok(histories)
}

/// A set of calls as a bit vector.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Calls(Vec<u64>);

impl Calls {
    fn all(count: usize) -> Self {
        let mut words = vec![u64::MAX; count.div_ceil(64)];
        if let Some(last) = words.last_mut() {
            let used = count % 64;
            if used != 0 {
                *last = (1u64 << used) - 1;
            }
        }
        Self(words)
    }

    fn contains(&self, index: usize) -> bool {
        self.0
            .get(index / 64)
            .is_some_and(|word| word & (1u64 << (index % 64)) != 0)
    }

    fn without(&self, index: usize) -> Self {
        let mut next = self.clone();
        if let Some(word) = next.0.get_mut(index / 64) {
            *word &= !(1u64 << (index % 64));
        }
        next
    }

    fn is_empty(&self) -> bool {
        self.0.iter().all(|word| *word == 0)
    }

    fn members(&self, count: usize) -> impl Iterator<Item = usize> + '_ {
        (0..count).filter(|index| self.contains(*index))
    }
}

/// How one search node moves on.
enum Move {
    /// The call takes effect here, moving the model to `next` (or leaving it,
    /// when the specification refuses it).
    Place { index: usize, next: Box<[i64]> },
    /// The call never took effect.
    Drop(usize),
}

/// A search node: the calls still to place, the model state, and the calls
/// placed so far with whether each took effect.
type Node = (Calls, Box<[i64]>, Vec<(usize, bool)>);

/// The deepest point the search reached, for the report.
#[derive(Default)]
struct Deepest {
    placed: Vec<(usize, bool)>,
    state: Option<Box<[i64]>>,
    blocked: Vec<String>,
    final_mismatch: Option<String>,
}

struct Search<'a> {
    model: &'a Model,
    history: &'a History,
    locals: Vec<i64>,
    seen: HashSet<(Calls, Box<[i64]>)>,
    limit: usize,
    deepest: Deepest,
}

impl Search<'_> {
    /// The earliest response among calls still to place whose response
    /// bounds the order: every call placed next must have started before it.
    fn horizon(&self, remaining: &Calls) -> usize {
        remaining
            .members(self.history.operations.len())
            .filter_map(|index| self.history.operations.get(index).and_then(|op| op.end))
            .min()
            .unwrap_or(usize::MAX)
    }

    fn step(&mut self, call: u32, state: &[i64]) -> Result<Option<Box<[i64]>>> {
        self.model
            .step(call, state, &mut self.locals)
            .map_err(|fault| {
                Error::of(
                    ErrorKind::Violation,
                    None,
                    format!(
                        "the specification cannot take {} in state {}: {}",
                        self.model.call_text(call),
                        display_state(&self.model.decode(state)),
                        fault.message
                    ),
                )
            })
    }

    fn moves(&mut self, remaining: &Calls, state: &[i64]) -> Result<(Vec<Move>, Vec<String>)> {
        let horizon = self.horizon(remaining);
        let mut moves = Vec::new();
        let mut blocked = Vec::new();
        let count = self.history.operations.len();
        for index in remaining.members(count).collect::<Vec<_>>() {
            let Some(op) = self.history.operations.get(index) else {
                continue;
            };
            let (start, outcome, certain, call) = (op.start, op.outcome, op.certain(), op.call);
            if !certain {
                moves.push(Move::Drop(index));
            }
            if start > horizon {
                continue;
            }
            let next = self.step(call, state)?;
            match (next, outcome) {
                (Some(next), Outcome::Accepted | Outcome::Unknown) => {
                    moves.push(Move::Place { index, next });
                }
                (None, Outcome::Rejected) => moves.push(Move::Place {
                    index,
                    next: state.into(),
                }),
                // Refused and uncertain: the same as never taking effect.
                (None, Outcome::Unknown) => {}
                (Some(_), Outcome::Rejected) => blocked.push(format!(
                    "{} [call {}]: the implementation rejected it, but the specification allows it",
                    self.model.call_text(call),
                    op_id(self.history, index)
                )),
                (None, Outcome::Accepted) => blocked.push(format!(
                    "{} [call {}]: the implementation accepted it, but the specification rejects it",
                    self.model.call_text(call),
                    op_id(self.history, index)
                )),
            }
        }
        Ok((moves, blocked))
    }

    fn final_holds(&mut self, state: &[i64]) -> Result<bool> {
        let Some(observed) = &self.history.final_state else {
            return Ok(true);
        };
        let monitor = Monitor::at(self.model.clone(), state.into());
        match monitor.confirm(observed) {
            Ok(()) => Ok(true),
            Err(error) if error.kind == ErrorKind::Violation => {
                if self.deepest.final_mismatch.is_none() {
                    self.deepest.final_mismatch = Some(error.message);
                }
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    /// Depth-first search; `path` holds the calls placed so far and whether
    /// each took effect.
    fn run(&mut self) -> Result<Option<Vec<(usize, bool)>>> {
        let count = self.history.operations.len();
        let mut stack: Vec<Node> =
            vec![(Calls::all(count), self.model.initial.clone(), Vec::new())];
        while let Some((remaining, state, path)) = stack.pop() {
            if !self.seen.insert((remaining.clone(), state.clone())) {
                continue;
            }
            if self.seen.len() > self.limit {
                return Err(Error::of(
                    ErrorKind::Limit,
                    None,
                    format!(
                        "the search visited {} states without an answer; raise --search-limit",
                        self.limit
                    ),
                ));
            }
            if remaining.is_empty() {
                if self.final_holds(&state)? {
                    return Ok(Some(path));
                }
                continue;
            }
            let (moves, blocked) = self.moves(&remaining, &state)?;
            let effective = path.iter().filter(|(_, placed)| *placed).count();
            if effective >= self.deepest.placed.iter().filter(|(_, p)| *p).count()
                && !blocked.is_empty()
            {
                self.deepest.placed.clone_from(&path);
                self.deepest.state = Some(state.clone());
                self.deepest.blocked = blocked;
            }
            for movement in moves.into_iter().rev() {
                let (index, next, placed) = match movement {
                    Move::Place { index, next } => (index, next, true),
                    Move::Drop(index) => (index, state.clone(), false),
                };
                let mut longer = path.clone();
                longer.push((index, placed));
                stack.push((remaining.without(index), next, longer));
            }
        }
        Ok(None)
    }
}

fn op_id(history: &History, index: usize) -> &str {
    history
        .operations
        .get(index)
        .map_or("?", |op| op.id.as_str())
}

/// Checks a concurrent history, read from JSON lines, against the model.
/// Calls with different `key`s are independent instances of the system and
/// are checked separately.
///
/// # Errors
///
/// A usage error for a malformed history; a violation when no order of one
/// key's calls agrees with the specification; a limit error when the search
/// for one key gives up after `search_limit` states.
pub fn check_history_reader(
    model: &Model,
    reader: impl BufRead,
    byte_limit: u64,
    search_limit: usize,
) -> Result<HistoryReport> {
    let histories = read_histories(model, reader, byte_limit)?;
    let mut report = HistoryReport {
        calls: 0,
        overlapping: 0,
        uncertain: 0,
        orders: Vec::new(),
    };
    for history in &histories {
        let order = check_one(model, history, search_limit).map_err(|error| {
            if history.key.is_empty() {
                error
            } else {
                Error::of(
                    error.kind,
                    None,
                    format!("key {}: {}", history.key, error.message),
                )
            }
        })?;
        let operations = &history.operations;
        report.calls += operations.len();
        report.uncertain += operations.iter().filter(|op| !op.certain()).count();
        for (i, a) in operations.iter().enumerate() {
            for b in operations.iter().skip(i + 1) {
                let a_end = a.end.unwrap_or(usize::MAX);
                let b_end = b.end.unwrap_or(usize::MAX);
                if a.start < b_end && b.start < a_end {
                    report.overlapping += 1;
                }
            }
        }
        report.orders.push((history.key.clone(), order));
    }
    Ok(report)
}

/// One key's calls: an order that explains them, or why none does.
fn check_one(model: &Model, history: &History, search_limit: usize) -> Result<Vec<String>> {
    let mut search = Search {
        model,
        history,
        locals: model.new_locals(),
        seen: HashSet::new(),
        limit: search_limit,
        deepest: Deepest::default(),
    };
    let found = search.run()?;
    let operations = &history.operations;
    let text = |index: usize| {
        operations
            .get(index)
            .map_or_else(String::new, |op| model.call_text(op.call))
    };
    if let Some(path) = found {
        return Ok(path
            .iter()
            .filter(|(_, placed)| *placed)
            .map(|(index, _)| text(*index))
            .collect());
    }
    let deepest = search.deepest;
    let mut message = format!(
        "no order of the {} agrees with the specification",
        crate::counted(operations.len(), "call", "calls")
    );
    if deepest.blocked.is_empty() {
        if let Some(mismatch) = deepest.final_mismatch {
            let _ = write!(
                message,
                "; every order explains each outcome, but the final state never matches: {mismatch}"
            );
        }
        return Err(Error::of(ErrorKind::Violation, None, message));
    }
    let placed: Vec<&(usize, bool)> = deepest.placed.iter().filter(|(_, p)| *p).collect();
    let _ = write!(
        message,
        "\nlongest order that agrees ({} of {} calls):",
        placed.len(),
        operations.len()
    );
    for (step, (index, _)) in placed.iter().enumerate() {
        let line = operations.get(*index).map_or(0, |op| op.line);
        let _ = write!(
            message,
            "\n  {}. {} [call {}, line {line}]",
            step + 1,
            text(*index),
            op_id(history, *index)
        );
    }
    if let Some(state) = &deepest.state {
        let _ = write!(
            message,
            "\nin state {}, no remaining call can come next:",
            display_state(&model.decode(state))
        );
    }
    for reason in &deepest.blocked {
        let _ = write!(message, "\n  {reason}");
    }
    Err(Error::of(ErrorKind::Violation, None, message))
}

/// Checks a concurrent history held in a string.
///
/// # Errors
///
/// As [`check_history_reader`].
pub fn check_history(model: &Model, events: &str) -> Result<HistoryReport> {
    check_history_reader(model, events.as_bytes(), u64::MAX, DEFAULT_SEARCH_LIMIT)
}

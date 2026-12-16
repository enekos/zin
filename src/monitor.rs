//! A specification run beside an implementation, one call at a time.
//!
//! [`Monitor`] holds the model's current state. Before a call it says whether
//! the specification allows it, and which calls it allows at all; after a call
//! it records the outcome and reports a divergence. `zin trace` replays a log
//! through it, and the WebAssembly guard runs it inside a live process, where
//! it can refuse a call before it happens.

use crate::ast::{ActionCall, CallArguments, Value};
use crate::json::Json;
use crate::model::{
    FieldType, Mismatch, Model, first_mismatch, index32, observation_matches, resolve_call,
};
use crate::plan::value_json;
use crate::{Error, ErrorKind, Result, State, display_state};
use std::collections::BTreeMap;

/// A call the specification allows in the monitor's current state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allowed {
    pub action: String,
    pub actor: Option<String>,
    pub args: Vec<Value>,
    /// The call as `zin` prints it, such as `deposit(5)`.
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct Monitor {
    model: Model,
    state: Box<[i64]>,
    locals: Vec<i64>,
}

impl Monitor {
    #[must_use]
    pub fn new(model: Model) -> Self {
        Self {
            state: model.initial.clone(),
            locals: model.new_locals(),
            model,
        }
    }

    #[must_use]
    pub fn model(&self) -> &Model {
        &self.model
    }

    /// A monitor already in `state`, a raw state of `model`.
    pub(crate) fn at(model: Model, state: Box<[i64]>) -> Self {
        Self {
            state,
            locals: model.new_locals(),
            model,
        }
    }

    /// The specification's current state.
    #[must_use]
    pub fn state(&self) -> State {
        self.model.decode(&self.state)
    }

    /// Starts a new run from the initial state.
    pub fn reset(&mut self) {
        self.state = self.model.initial.clone();
    }

    /// Whether the specification accepts `call` now. The state does not change.
    ///
    /// # Errors
    ///
    /// A usage error when the call names no action or its arguments do not
    /// fit; a violation when the specification faults on it.
    pub fn allows(&mut self, call: &ActionCall) -> Result<bool> {
        let call = self.resolve(call)?;
        Ok(self.next(call)?.is_some())
    }

    /// Records that the implementation accepted or refused `call`, and moves
    /// to the specification's next state when it was accepted.
    ///
    /// # Errors
    ///
    /// A violation when the outcome differs from the specification's, which
    /// then keeps its state; otherwise as [`Monitor::allows`].
    pub fn record(&mut self, call: &ActionCall, accepted: bool) -> Result<()> {
        let call = self.resolve(call)?;
        let (verb, spec) = match self.next(call)? {
            Some(next) if accepted => {
                self.state = next;
                return Ok(());
            }
            None if !accepted => return Ok(()),
            Some(_) => ("rejected", "allows it"),
            None => ("accepted", "rejects it"),
        };
        Err(Error::of(
            ErrorKind::Violation,
            None,
            format!(
                "the implementation {verb} {}, but the specification {spec} in state {}",
                self.model.call_text(call),
                display_state(&self.state())
            ),
        ))
    }

    /// Every call the specification accepts now, by actor when `actor` is
    /// given: what an agent may do next.
    ///
    /// # Errors
    ///
    /// A violation when the specification faults on one of the calls.
    pub fn allowed(&mut self, actor: Option<&str>) -> Result<Vec<Allowed>> {
        let mut allowed = Vec::new();
        for index in 0..self.model.calls.len() {
            let action = &self.model.actions[self.model.calls[index].action];
            if actor.is_some_and(|actor| action.actor.as_deref() != Some(actor)) {
                continue;
            }
            let (name, by) = (action.name.clone(), action.actor.clone());
            let id = index32(index);
            if self.next(id)?.is_some() {
                allowed.push(Allowed {
                    action: name,
                    actor: by,
                    args: self.model.call_values(id),
                    text: self.model.call_text(id),
                });
            }
        }
        Ok(allowed)
    }

    /// Compares fields an implementation reports with the specification's
    /// state. Maps and records list every key; sets match in any order.
    ///
    /// # Errors
    ///
    /// A usage error for a field the specification does not have; a
    /// violation naming the first field that differs.
    pub fn confirm(&self, observed: &[(String, Json)]) -> Result<()> {
        let expected = self.state();
        let mismatch = first_mismatch(
            &self.model,
            &expected,
            observed.iter().map(|(field, actual)| (field, actual)),
            |kind, wanted, actual| {
                observed_value(kind, actual)
                    .is_some_and(|actual| observation_matches(kind, wanted, &actual))
            },
        );
        match mismatch {
            None => Ok(()),
            Some(Mismatch::NotAField(field)) => {
                Err(Error::usage(format!("'{field}' is not a state field")))
            }
            Some(Mismatch::Differs { field, actual }) => {
                let wanted = expected.get(field).map_or(Json::Null, value_json);
                Err(Error::of(
                    ErrorKind::Violation,
                    None,
                    format!(
                        "{field} is {}, but the specification says {}",
                        actual.to_compact(),
                        wanted.to_compact()
                    ),
                ))
            }
        }
    }

    /// The call as `zin` prints it, such as `propose(high, true)`.
    ///
    /// # Errors
    ///
    /// As [`Monitor::allows`] for a call that names no action or does not fit.
    pub fn describe(&self, call: &ActionCall) -> Result<String> {
        Ok(self.model.call_text(self.resolve(call)?))
    }

    fn resolve(&self, call: &ActionCall) -> Result<u32> {
        resolve_call(&self.model, call).map_err(|error| Error::usage(error.message))
    }

    fn next(&mut self, call: u32) -> Result<Option<Box<[i64]>>> {
        self.model
            .step(call, &self.state, &mut self.locals)
            .map_err(|fault| {
                Error::of(
                    ErrorKind::Violation,
                    None,
                    format!(
                        "the specification cannot take {} in state {}: {}",
                        self.model.call_text(call),
                        display_state(&self.model.decode(&self.state)),
                        fault.message
                    ),
                )
            })
    }
}

impl ActionCall {
    /// A call made at run time rather than written in a specification.
    #[must_use]
    pub fn new(name: impl Into<String>, arguments: CallArguments) -> Self {
        Self {
            name: name.into(),
            arguments,
            line: 0,
            span: crate::ast::Span::default(),
        }
    }
}

/// Call arguments from JSON: an array by position, an object by name, or
/// `null` for none.
///
/// # Errors
///
/// A message when the arguments are another JSON value, or an argument is not
/// an integer, a boolean or a string.
pub fn arguments_from_json(args: Option<&Json>) -> std::result::Result<CallArguments, String> {
    let argument = |json: &Json| match json {
        Json::Int(raw) => Ok(Value::Integer(*raw)),
        Json::Bool(flag) => Ok(Value::Boolean(*flag)),
        Json::Str(name) => Ok(Value::Symbol(name.clone())),
        _ => Err("arguments must be integers, booleans, or strings".to_string()),
    };
    match args {
        None | Some(Json::Null) => Ok(CallArguments::Positional(Vec::new())),
        Some(Json::Array(items)) => items
            .iter()
            .map(argument)
            .collect::<std::result::Result<_, _>>()
            .map(CallArguments::Positional),
        Some(Json::Object(entries)) => entries
            .iter()
            .map(|(name, item)| Ok((name.clone(), argument(item)?)))
            .collect::<std::result::Result<_, String>>()
            .map(CallArguments::Named),
        Some(_) => Err("'args' must be an array or an object".to_string()),
    }
}

/// An observed JSON value as a value of type `kind`, or `None` when it
/// cannot be one: a wrong shape, an unknown member, a key given twice, or a
/// number with a fraction. The specification's matcher then compares it.
fn observed_value(kind: &FieldType, observed: &Json) -> Option<Value> {
    let members = |kinds: &[(String, FieldType)], entries: &[(String, Json)]| {
        let mut members = BTreeMap::new();
        for (key, item) in entries {
            let (_, kind) = kinds.iter().find(|(member, _)| member == key)?;
            if members
                .insert(key.clone(), observed_value(kind, item)?)
                .is_some()
            {
                return None;
            }
        }
        Some(members)
    };
    match (kind, observed) {
        (FieldType::Optional(_), Json::Null) => Some(Value::Nothing),
        (FieldType::Optional(value), observed) => observed_value(value, observed),
        (FieldType::Map { value, .. }, Json::Object(entries)) => {
            let mut map = BTreeMap::new();
            for (key, item) in entries {
                if map
                    .insert(key.clone(), observed_value(value, item)?)
                    .is_some()
                {
                    return None;
                }
            }
            Some(Value::Map(map))
        }
        (FieldType::Record(kinds), Json::Object(entries)) => {
            members(kinds, entries).map(Value::Map)
        }
        (FieldType::Variant { cases, .. }, Json::Object(entries)) => match entries.as_slice() {
            [(tag, Json::Object(entries))] => {
                let (_, kinds) = cases.iter().find(|(name, _)| name == tag)?;
                Some(Value::Tagged {
                    tag: tag.clone(),
                    members: members(kinds, entries)?,
                })
            }
            _ => None,
        },
        (FieldType::List { element, .. }, Json::Array(items)) => items
            .iter()
            .map(|item| observed_value(element, item))
            .collect::<Option<_>>()
            .map(Value::List),
        (FieldType::Set { .. }, Json::Array(items)) => items
            .iter()
            .map(scalar)
            .collect::<Option<_>>()
            .map(Value::List),
        (_, observed) => scalar(observed),
    }
}

fn scalar(observed: &Json) -> Option<Value> {
    match observed {
        Json::Int(raw) => Some(Value::Integer(*raw)),
        Json::Bool(flag) => Some(Value::Boolean(*flag)),
        Json::Str(name) => Some(Value::Symbol(name.clone())),
        Json::Null => Some(Value::Nothing),
        _ => None,
    }
}

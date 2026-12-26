use crate::ast::{
    ActionCall, CallArguments, Fairness, PropertyKind, Span, Spec, Value, display_call,
};
use crate::explain::Code;
use crate::model::compiler::Compiler;
use crate::{Error, Result, State};
use std::collections::{BTreeMap, HashMap};

mod collections;
mod compiler;
mod eval;
mod ir;
mod types;

pub(crate) use compiler::names::describe_expr;
pub(crate) use eval::{collect_writes, eval};
pub(crate) use ir::{Ir, KeyStep};

pub(crate) const MAX_ARGUMENT_COMBINATIONS: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Domain {
    Integer { min: i64, max: i64 },
    Boolean,
    Enum(Vec<u32>),
}

impl Domain {
    #[must_use]
    pub fn size(&self) -> usize {
        match self {
            Self::Integer { min, max } => {
                usize::try_from(i128::from(*max) - i128::from(*min) + 1).unwrap_or(usize::MAX)
            }
            Self::Boolean => 2,
            Self::Enum(ids) => ids.len(),
        }
    }

    pub(crate) fn position(&self, raw: i64) -> Option<usize> {
        match self {
            Self::Integer { min, max } => {
                if raw < *min || raw > *max {
                    None
                } else {
                    usize::try_from(i128::from(raw) - i128::from(*min)).ok()
                }
            }
            Self::Boolean => usize::try_from(raw).ok().filter(|position| *position < 2),
            Self::Enum(ids) => ids.iter().position(|id| i64::from(*id) == raw),
        }
    }

    pub(crate) fn raw_at(&self, position: usize) -> Option<i64> {
        match self {
            Self::Integer { min, max } => i64::try_from(position)
                .ok()
                .and_then(|offset| min.checked_add(offset))
                .filter(|raw| raw <= max),
            Self::Boolean => i64::try_from(position).ok().filter(|raw| *raw < 2),
            Self::Enum(ids) => ids.get(position).map(|id| i64::from(*id)),
        }
    }

    pub(crate) fn raws(&self) -> Vec<i64> {
        (0..self.size())
            .filter_map(|position| self.raw_at(position))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldType {
    Scalar(Domain),
    Map {
        key_type: String,
        keys: Domain,
        value: Box<FieldType>,
    },
    /// Named members, laid out one after another in declaration order.
    Record(Vec<(String, FieldType)>),
    /// A presence slot (0 for nothing, 1 for a value), then the value's
    /// slots. When the value is nothing they hold each slot's first value.
    Optional(Box<FieldType>),
    /// One boolean slot per value of the element type: whether the set holds it.
    Set {
        element_type: String,
        elements: Domain,
    },
    /// A length slot from 0 to `capacity`, then `capacity` items. Items at
    /// or past the length hold their first values.
    List {
        capacity: usize,
        element: Box<FieldType>,
    },
    /// A tag slot holding the case, then each case's members in turn. The
    /// members of the cases not taken hold their first values.
    Variant {
        tags: Domain,
        cases: Vec<(String, Vec<(String, FieldType)>)>,
    },
}

impl FieldType {
    /// How many state slots a value of this type occupies.
    #[must_use]
    pub fn width(&self) -> usize {
        match self {
            Self::Scalar(_) => 1,
            Self::Map { keys, value, .. } => keys.size().saturating_mul(value.width()),
            Self::Record(members) => members
                .iter()
                .fold(0, |width, (_, kind)| width.saturating_add(kind.width())),
            Self::Optional(value) => value.width().saturating_add(1),
            Self::Set { elements, .. } => elements.size(),
            Self::List { capacity, element } => {
                capacity.saturating_mul(element.width()).saturating_add(1)
            }
            Self::Variant { cases, .. } => cases
                .iter()
                .flat_map(|(_, members)| members)
                .fold(1, |width, (_, kind)| width.saturating_add(kind.width())),
        }
    }

    /// How many types deep this one nests, itself included.
    fn depth(&self) -> usize {
        let deepest = |members: &[(String, Self)]| {
            members
                .iter()
                .map(|(_, kind)| kind.depth())
                .max()
                .unwrap_or(0)
        };
        1 + match self {
            Self::Scalar(_) | Self::Set { .. } => 0,
            Self::Map { value, .. } | Self::Optional(value) => value.depth(),
            Self::List { element, .. } => element.depth(),
            Self::Record(members) => deepest(members),
            Self::Variant { cases, .. } => cases
                .iter()
                .map(|(_, members)| deepest(members))
                .max()
                .unwrap_or(0),
        }
    }

    /// The slot values of a value of this type that nothing has set: the
    /// first value of every slot. A value that is nothing holds these.
    pub(crate) fn defaults(&self) -> Vec<i64> {
        match self {
            Self::Scalar(domain) => vec![domain.raw_at(0).unwrap_or(0)],
            Self::Map { keys, value, .. } => value.defaults().repeat(keys.size()),
            Self::Record(members) => members
                .iter()
                .flat_map(|(_, kind)| kind.defaults())
                .collect(),
            Self::Optional(value) => {
                let mut out = vec![0];
                out.extend(value.defaults());
                out
            }
            Self::Set { elements, .. } => vec![0; elements.size()],
            Self::List { capacity, element } => {
                let mut out = vec![0];
                out.extend(element.defaults().repeat(*capacity));
                out
            }
            Self::Variant { tags, cases } => {
                let mut out = vec![tags.raw_at(0).unwrap_or(0)];
                for (_, members) in cases {
                    out.extend(members.iter().flat_map(|(_, kind)| kind.defaults()));
                }
                out
            }
        }
    }

    /// The member `name` of a record: its first slot, counted from the
    /// record's, and its type.
    pub(crate) fn member(&self, name: &str) -> Option<(usize, &FieldType)> {
        let Self::Record(members) = self else {
            return None;
        };
        let mut offset = 0;
        for (member, kind) in members {
            if member == name {
                return Some((offset, kind));
            }
            offset += kind.width();
        }
        None
    }
}

#[derive(Debug, Clone)]
pub struct FieldInfo {
    pub name: String,
    pub kind: FieldType,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub domain: Domain,
}

#[derive(Debug, Clone)]
pub struct ActionInfo {
    pub name: String,
    /// Who takes the action; see [`crate::ast::Action::actor`].
    pub actor: Option<String>,
    pub fairness: Fairness,
    pub params: Vec<Param>,
    pub line: usize,
    pub(crate) requires: Vec<CompiledCondition>,
    pub(crate) assignments: Vec<CompiledAssignment>,
}

#[derive(Debug, Clone)]
pub(crate) struct CompiledCondition {
    pub ir: Ir,
    pub source: String,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct CompiledProperty {
    pub kind: PropertyKind,
    pub premise: Option<CompiledCondition>,
    pub condition: CompiledCondition,
    pub text: String,
    pub line: usize,
    /// Which actions (by index) the property's scope covers, or `None` for
    /// every action.
    pub restriction: Option<Box<[bool]>>,
    /// Expected to fail: `known violation:`.
    pub known: bool,
}

impl CompiledProperty {
    /// For a proven `always` or `never`, the value every reachable state
    /// gives the condition.
    pub(crate) fn invariant(&self) -> Option<bool> {
        match self.kind {
            _ if self.known => None,
            PropertyKind::Always => Some(true),
            PropertyKind::Never => Some(false),
            _ => None,
        }
    }

    /// Whether the property considers a step by `action`.
    pub(crate) fn admits(&self, action: usize) -> bool {
        self.restriction
            .as_ref()
            .is_none_or(|allowed| allowed[action])
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Target {
    Slot(usize),
    Indexed {
        offset: usize,
        steps: Box<[KeyStep]>,
    },
    Every {
        offset: usize,
        count: usize,
        stride: usize,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct CompiledAssignment {
    pub target: Target,
    pub value: Ir,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub(crate) enum CompiledStep {
    Call { call: u32, line: usize },
    Reject { call: u32, line: usize },
    Expect(CompiledCondition),
}

#[derive(Debug, Clone)]
pub(crate) struct CompiledScenario {
    pub name: String,
    pub steps: Vec<CompiledStep>,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Call {
    pub action: usize,
    pub args: Vec<i64>,
}

#[derive(Debug, Clone)]
pub(crate) struct Slot {
    pub domain: Domain,
    pub label: String,
}

#[derive(Debug, Clone)]
pub(crate) struct Fault {
    pub line: usize,
    pub message: String,
}

/// Why a read can find no value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Absence {
    /// The optional can be nothing.
    Nothing,
    /// The enumeration can hold one of `others`; only `holders` have the member.
    Case {
        holders: Vec<String>,
        others: Vec<String>,
    },
    /// The list can be empty.
    Empty,
}

/// A read that faults when `subject` is absent, recorded at the name that
/// starts it.
#[derive(Debug, Clone)]
pub(crate) struct PartialRead {
    pub span: Span,
    pub subject: String,
    pub absence: Absence,
}

#[derive(Debug, Clone)]
pub struct Model {
    pub name: String,
    pub fingerprint: String,
    /// Included files and their fingerprints; see [`Spec::sources`].
    pub sources: BTreeMap<String, String>,
    /// The component a model was isolated to by [`crate::verify_component`].
    pub component: Option<String>,
    pub state_limit: usize,
    pub fields: Vec<FieldInfo>,
    pub actions: Vec<ActionInfo>,
    pub(crate) symbols: Vec<String>,
    pub(crate) slots: Vec<Slot>,
    pub(crate) initial: Box<[i64]>,
    pub(crate) properties: Vec<CompiledProperty>,
    pub(crate) terminal: Option<CompiledCondition>,
    pub(crate) scenarios: Vec<CompiledScenario>,
    pub(crate) calls: Vec<Call>,
    /// `assume <actor> eventually acts`: the promise and the actor's actions.
    pub(crate) actor_fairness: Vec<(Fairness, Box<[bool]>)>,
    pub(crate) call_ids: HashMap<Call, u32>,
    pub(crate) locals: usize,
    /// Raw values of each `interchangeable` type; empty when there are none.
    pub(crate) interchangeable: Vec<Vec<i64>>,
    /// Reads in actions, properties and terminal conditions that fault when a value is absent.
    pub(crate) partial_reads: Vec<PartialRead>,
}

/// The number of a state, a call or a symbol, all counted in `u32`.
pub(crate) fn index32(value: usize) -> u32 {
    u32::try_from(value).expect("states, calls and symbols are limited far below 2^32")
}

pub(crate) fn at(value: u32) -> usize {
    usize::try_from(value).expect("a u32 fits in the address space")
}

impl Model {
    /// Compiles a parsed specification. Errors locate their source file.
    pub fn compile(spec: &Spec) -> Result<Self> {
        Self::compile_unlocated(spec).map_err(|e| spec.locate(e))
    }

    /// As [`Model::compile`], with errors still in the parser's coordinates.
    pub(crate) fn compile_unlocated(spec: &Spec) -> Result<Self> {
        Compiler::new(spec).compile()
    }

    #[must_use]
    pub fn symbol(&self, raw: i64) -> &str {
        usize::try_from(raw)
            .ok()
            .and_then(|index| self.symbols.get(index))
            .map_or("?", String::as_str)
    }

    #[must_use]
    pub fn value(&self, domain: &Domain, raw: i64) -> Value {
        match domain {
            Domain::Integer { .. } => Value::Integer(raw),
            Domain::Boolean => Value::Boolean(raw != 0),
            Domain::Enum(_) => Value::Symbol(self.symbol(raw).to_string()),
        }
    }

    #[must_use]
    pub fn encode(&self, domain: &Domain, value: &Value) -> Option<i64> {
        let raw = match (domain, value) {
            (Domain::Integer { .. }, Value::Integer(raw)) => *raw,
            (Domain::Boolean, Value::Boolean(flag)) => i64::from(*flag),
            (Domain::Enum(ids), Value::Symbol(name)) => ids
                .iter()
                .find(|id| self.symbol(i64::from(**id)) == name)
                .map(|id| i64::from(*id))?,
            _ => return None,
        };
        domain.position(raw).map(|_| raw)
    }

    #[must_use]
    pub fn describe(&self, domain: &Domain) -> String {
        match domain {
            Domain::Integer { min, max } => format!("an integer from {min} to {max}"),
            Domain::Boolean => "a boolean".to_string(),
            Domain::Enum(ids) => format!(
                "one of {}",
                ids.iter()
                    .map(|id| Value::Symbol(self.symbol(i64::from(*id)).to_string()).source())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    pub(crate) fn decode(&self, state: &[i64]) -> State {
        self.fields
            .iter()
            .map(|field| (field.name.clone(), self.decode_field(field, state)))
            .collect()
    }

    pub(crate) fn decode_field(&self, field: &FieldInfo, state: &[i64]) -> Value {
        let slots = state
            .get(field.offset..field.offset + field.kind.width())
            .unwrap_or_default();
        self.decode_value(&field.kind, slots)
    }

    /// The value held in `slots`, laid out as `kind` lays it out.
    pub(crate) fn decode_value(&self, kind: &FieldType, slots: &[i64]) -> Value {
        match kind {
            FieldType::Scalar(domain) => self.value(domain, slots.first().copied().unwrap_or(0)),
            FieldType::Set { elements, .. } => Value::List(
                elements
                    .raws()
                    .into_iter()
                    .zip(slots)
                    .filter(|(_, held)| **held != 0)
                    .map(|(raw, _)| self.value(elements, raw))
                    .collect(),
            ),
            FieldType::Variant { tags, cases } => {
                let (tag, mut rest) = slots.split_first().unwrap_or((&0, &[]));
                let taken = tags.position(*tag).unwrap_or(0);
                for (_, members) in cases.iter().take(taken) {
                    let width: usize = members.iter().map(|(_, kind)| kind.width()).sum();
                    rest = rest.get(width..).unwrap_or_default();
                }
                let Some((name, members)) = cases.get(taken) else {
                    return Value::Nothing;
                };
                if members.is_empty() {
                    return Value::Symbol(name.clone());
                }
                let record = FieldType::Record(members.clone());
                let Value::Map(members) = self.decode_value(&record, rest) else {
                    return Value::Nothing;
                };
                Value::Tagged {
                    tag: name.clone(),
                    members,
                }
            }
            FieldType::List { element, .. } => {
                let width = element.width();
                let (length, items) = slots.split_first().unwrap_or((&0, &[]));
                Value::List(
                    items
                        .chunks(width.max(1))
                        .take(usize::try_from(*length).unwrap_or(0))
                        .map(|item| self.decode_value(element, item))
                        .collect(),
                )
            }
            FieldType::Optional(value) => match slots.split_first() {
                Some((1, rest)) => self.decode_value(value, rest),
                _ => Value::Nothing,
            },
            FieldType::Record(members) => {
                let mut offset = 0;
                Value::Map(
                    members
                        .iter()
                        .map(|(name, kind)| {
                            let width = kind.width();
                            let entry = slots.get(offset..offset + width).unwrap_or_default();
                            offset += width;
                            (name.clone(), self.decode_value(kind, entry))
                        })
                        .collect(),
                )
            }
            FieldType::Map { keys, value, .. } => {
                let width = value.width();
                Value::Map(
                    keys.raws()
                        .into_iter()
                        .enumerate()
                        .map(|(position, key)| {
                            let start = position * width;
                            let entry = slots.get(start..start + width).unwrap_or_default();
                            (
                                self.value(keys, key).to_string(),
                                self.decode_value(value, entry),
                            )
                        })
                        .collect(),
                )
            }
        }
    }

    #[must_use]
    pub fn action_index(&self, name: &str) -> Option<usize> {
        self.actions.iter().position(|action| action.name == name)
    }

    /// How many distinct calls (an action with concrete arguments) exist.
    #[must_use]
    pub fn call_count(&self) -> usize {
        self.calls.len()
    }

    pub(crate) fn call_values(&self, call: u32) -> Vec<Value> {
        let Some(call) = self.calls.get(at(call)) else {
            return Vec::new();
        };
        let Some(action) = self.actions.get(call.action) else {
            return Vec::new();
        };
        action
            .params
            .iter()
            .zip(&call.args)
            .map(|(param, raw)| self.value(&param.domain, *raw))
            .collect()
    }

    pub(crate) fn call_action(&self, call: u32) -> &str {
        self.calls
            .get(at(call))
            .and_then(|call| self.actions.get(call.action))
            .map_or("?", |action| action.name.as_str())
    }

    pub(crate) fn call_text(&self, call: u32) -> String {
        display_call(self.call_action(call), &self.call_values(call))
    }

    pub(crate) fn new_locals(&self) -> Vec<i64> {
        vec![0; self.locals]
    }

    pub(crate) fn holds(
        &self,
        condition: &CompiledCondition,
        state: &[i64],
        locals: &mut [i64],
    ) -> std::result::Result<bool, Fault> {
        eval(&condition.ir, state, locals)
            .map(|raw| raw != 0)
            .map_err(|message| Fault {
                line: condition.line,
                message: format!("{message} while evaluating '{}'", condition.source),
            })
    }

    pub(crate) fn step(
        &self,
        call: u32,
        state: &[i64],
        locals: &mut [i64],
    ) -> std::result::Result<Option<Box<[i64]>>, Fault> {
        let missing = || Fault {
            line: 0,
            message: "internal error: unknown call".to_string(),
        };
        let call = self.calls.get(at(call)).ok_or_else(missing)?;
        let action = self.actions.get(call.action).ok_or_else(missing)?;
        for (local, raw) in locals.iter_mut().zip(&call.args) {
            *local = *raw;
        }
        for condition in &action.requires {
            if !self.holds(condition, state, locals)? {
                return Ok(None);
            }
        }
        let mut next: Box<[i64]> = state.into();
        for write in collect_writes(&action.assignments, state, locals, &self.slots)? {
            let slot = self.slots.get(write.slot).ok_or_else(missing)?;
            if slot.domain.position(write.raw).is_none() {
                return Err(Fault {
                    line: write.line,
                    message: format!(
                        "{} would become {}, but it is {}; add an 'only when' guard that rules this out",
                        slot.label,
                        self.value(&slot.domain, write.raw),
                        self.describe(&slot.domain)
                    ),
                });
            }
            if let Some(cell) = next.get_mut(write.slot) {
                *cell = write.raw;
            }
        }
        Ok(Some(next))
    }
}

/// Whether an observed value agrees with the specification's value of type
/// `kind`. An observed map or record lists every key, and a set matches in
/// any order with each member once.
pub(crate) fn observation_matches(kind: &FieldType, expected: &Value, actual: &Value) -> bool {
    match (kind, expected, actual) {
        (FieldType::Map { value, .. }, Value::Map(wanted), Value::Map(observed)) => {
            observed.len() == wanted.len()
                && observed.iter().all(|(key, item)| {
                    wanted
                        .get(key)
                        .is_some_and(|wanted| observation_matches(value, wanted, item))
                })
        }
        (FieldType::Record(members), Value::Map(wanted), Value::Map(observed)) => {
            observed.len() == wanted.len()
                && observed.iter().all(|(key, item)| {
                    members
                        .iter()
                        .find(|(member, _)| member == key)
                        .zip(wanted.get(key))
                        .is_some_and(|((_, kind), wanted)| observation_matches(kind, wanted, item))
                })
        }
        (FieldType::Optional(value), wanted, observed) if *wanted != Value::Nothing => {
            observation_matches(value, wanted, observed)
        }
        (
            FieldType::Variant { cases, .. },
            Value::Tagged {
                tag: wanted_tag,
                members: wanted,
            },
            Value::Tagged { tag, members },
        ) => {
            wanted_tag == tag
                && cases
                    .iter()
                    .find(|(name, _)| name == tag)
                    .is_some_and(|(_, kinds)| {
                        observation_matches(
                            &FieldType::Record(kinds.clone()),
                            &Value::Map(wanted.clone()),
                            &Value::Map(members.clone()),
                        )
                    })
        }
        (FieldType::Set { .. }, Value::List(wanted), Value::List(observed)) => {
            same_members(wanted, observed)
        }
        (FieldType::List { element, .. }, Value::List(wanted), Value::List(observed)) => {
            observed.len() == wanted.len()
                && wanted
                    .iter()
                    .zip(observed)
                    .all(|(wanted, item)| observation_matches(element, wanted, item))
        }
        _ => expected == actual,
    }
}

/// The first observed field that is not a state field, or whose value
/// `matches` says differs from the specification's.
pub(crate) enum Mismatch<'a, T> {
    NotAField(&'a str),
    Differs { field: &'a str, actual: &'a T },
}

/// Compares reported fields with the specification's `expected` state, in
/// the order they were reported. Shared by conformance replay and the
/// monitor; each words its own error.
pub(crate) fn first_mismatch<'a, T: 'a>(
    model: &Model,
    expected: &crate::State,
    observed: impl IntoIterator<Item = (&'a String, &'a T)>,
    matches: impl Fn(&FieldType, &Value, &T) -> bool,
) -> Option<Mismatch<'a, T>> {
    observed.into_iter().find_map(|(field, actual)| {
        let Some(wanted) = expected.get(field) else {
            return Some(Mismatch::NotAField(field));
        };
        let kind = model
            .fields
            .iter()
            .find(|info| info.name == *field)
            .map(|info| &info.kind);
        (!kind.is_some_and(|kind| matches(kind, wanted, actual)))
            .then_some(Mismatch::Differs { field, actual })
    })
}

/// Whether `observed` holds the members of `wanted` in some order, each once.
pub(crate) fn same_members<T: PartialEq>(wanted: &[T], observed: &[T]) -> bool {
    let mut used = vec![false; wanted.len()];
    observed.len() == wanted.len()
        && observed.iter().all(|item| {
            let unused = wanted
                .iter()
                .zip(&used)
                .position(|(member, used)| !used && member == item);
            unused.and_then(|at| used.get_mut(at)).is_some_and(|slot| {
                *slot = true;
                true
            })
        })
}

pub(crate) fn resolve_call(model: &Model, call: &ActionCall) -> Result<u32> {
    let line = call.line;
    let index = model.action_index(&call.name).ok_or_else(|| {
        Error::at(line, format!("unknown action {}", call.name))
            .coded(Code::NameUnknown)
            .suggest_closest(
                &call.name,
                model.actions.iter().map(|action| action.name.as_str()),
            )
    })?;
    let action = model
        .actions
        .get(index)
        .ok_or_else(|| Error::at(line, "unknown action"))?;
    let values: Vec<&Value> = match &call.arguments {
        CallArguments::Positional(values) => {
            if values.len() != action.params.len() {
                return Err(Error::at(
                    line,
                    format!(
                        "{} takes {} argument(s), but {} were given",
                        action.name,
                        action.params.len(),
                        values.len()
                    ),
                ));
            }
            values.iter().collect()
        }
        CallArguments::Named(named) => {
            if let Some(unknown) = named
                .keys()
                .find(|name| !action.params.iter().any(|param| &param.name == *name))
            {
                return Err(
                    Error::at(line, format!("{} has no parameter {unknown}", action.name))
                        .coded(Code::NameUnknown)
                        .suggest_closest(unknown, action.params.iter().map(|p| p.name.as_str())),
                );
            }
            let mut values = Vec::new();
            for param in &action.params {
                values.push(named.get(&param.name).ok_or_else(|| {
                    Error::at(
                        line,
                        format!("{} is missing argument {}", action.name, param.name),
                    )
                })?);
            }
            values
        }
    };
    let mut args = Vec::new();
    for (param, value) in action.params.iter().zip(values) {
        args.push(model.encode(&param.domain, value).ok_or_else(|| {
            Error::at(
                line,
                format!(
                    "argument {} of {} must be {}, but {} was given",
                    param.name,
                    action.name,
                    model.describe(&param.domain),
                    value.source()
                ),
            )
        })?);
    }
    model
        .call_ids
        .get(&Call {
            action: index,
            args,
        })
        .copied()
        .ok_or_else(|| Error::at(line, "internal error: call is not enumerated"))
}

pub(crate) fn named_values(model: &Model, call: u32) -> BTreeMap<String, Value> {
    let values = model.call_values(call);
    model
        .calls
        .get(at(call))
        .and_then(|call| model.actions.get(call.action))
        .map(|action| {
            action
                .params
                .iter()
                .map(|param| param.name.clone())
                .zip(values)
                .collect()
        })
        .unwrap_or_default()
}

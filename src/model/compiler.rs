//! Compiles a parsed specification into a [`Model`].
use crate::ast::{
    Action, Assignment, Condition, Expr, Property, PropertyKind, PropertyScope, ScenarioStep, Span,
    Spec, Value,
};
use crate::explain::Code;
use crate::model::ir::{Ir, KeyStep, parts, shifted};
use crate::model::types::{Ty, assignable, canonical, coerce};
use crate::model::{
    ActionInfo, Call, CompiledAssignment, CompiledCondition, CompiledProperty, CompiledScenario,
    CompiledStep, Domain, FieldInfo, FieldType, MAX_ARGUMENT_COMBINATIONS, Model, Param,
    PartialRead, Slot, Target, at, index32, resolve_call,
};
use crate::{Error, Result};
use std::collections::{BTreeSet, HashMap};

mod declarations;
mod expressions;
pub(super) mod names;
mod quantifiers;

pub(super) const MAX_CALLS: usize = 100_000;

/// A state location: a first slot, the dynamic keys that move it, and the
/// type found there.
#[derive(Debug, Clone)]
pub(super) struct Place {
    pub(super) offset: usize,
    pub(super) steps: Vec<KeyStep>,
    /// Set by `[each]`: the number of entries and the slots between them.
    pub(super) every: Option<(usize, usize)>,
    pub(super) kind: FieldType,
    pub(super) label: String,
    /// A given constant: `offset` counts into the given values, not the
    /// state, so the place can be read but never assigned.
    pub(super) given: bool,
}

impl Place {
    pub(super) fn targets(&self) -> Vec<Target> {
        (0..self.kind.width())
            .map(|position| {
                let offset = self.offset + position;
                match self.every {
                    Some((count, stride)) => Target::Every {
                        offset,
                        count,
                        stride,
                    },
                    None if self.steps.is_empty() => Target::Slot(offset),
                    None => Target::Indexed {
                        offset,
                        steps: self.steps.clone().into(),
                    },
                }
            })
            .collect()
    }

    pub(super) fn member(&self, name: &str) -> Option<Self> {
        let (offset, kind) = self.kind.member(name)?;
        Some(Self {
            offset: self.offset + offset,
            steps: self.steps.clone(),
            every: self.every,
            kind: kind.clone(),
            label: format!("{}.{name}", self.label),
            given: self.given,
        })
    }
}

/// A compiled expression: a state location, which can still be indexed,
/// assigned or read, or a value.
pub(super) enum Operand {
    Place(Place),
    Value(Ir, Ty),
}

pub(super) struct Compiler<'a> {
    pub(super) spec: &'a Spec,
    pub(super) symbols: Vec<String>,
    pub(super) symbol_ids: HashMap<String, u32>,
    pub(super) types: HashMap<String, FieldType>,
    pub(super) fields: Vec<FieldInfo>,
    pub(super) field_ids: HashMap<String, usize>,
    /// Each given constant: its type and where its value starts in
    /// `given_values`.
    pub(super) givens: HashMap<String, (FieldType, usize)>,
    /// The values of the given constants, one per slot of their types.
    pub(super) given_values: Vec<i64>,
    pub(super) slots: Vec<Slot>,
    pub(super) scope: Vec<(String, Ty)>,
    pub(super) expanding: Vec<String>,
    pub(super) definition_budget: usize,
    pub(super) operand_depth: usize,
    /// The product of the domains of the quantifiers around this point.
    pub(super) quantified: usize,
    /// Every enumeration with members, for building one from a case name.
    pub(super) variants: Vec<Ty>,
    /// Quantifier variables that stand for a list item: the local holding
    /// the position, and the item read at it.
    pub(super) views: Vec<(usize, Ir, Ty)>,
    pub(super) locals: usize,
    pub(super) constant_only: bool,
    /// What `constant_only` is protecting, for the error a state read gets.
    pub(super) constants: &'static str,
    /// Interchangeable values, which the specification may not name, and their type.
    pub(super) unnamed: HashMap<u32, String>,
    /// Every enumeration written in the specification, with its line.
    pub(super) enums: Vec<(Vec<u32>, usize)>,
    /// The name that starts the read being compiled.
    pub(super) reading: Option<Span>,
    pub(super) partial_reads: Vec<PartialRead>,
    /// Which state a read refers to while compiling a condition.
    pub(super) step: StepReads,
}

/// Which state a read refers to. Only an `each step ensures` condition sees
/// two: it is evaluated on the state a step reaches followed by the state it
/// leaves from, and `previous` shifts its reads into the second half.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StepReads {
    /// One state: `previous` is an error.
    One,
    /// The state a step reaches.
    After,
    /// The state a step leaves from, inside `previous`. List items that a
    /// quantifier outside `previous` stands for were read from the other
    /// state, so the first `views` this many cannot be named.
    Before { outer_views: usize },
}

impl<'a> Compiler<'a> {
    pub(super) fn new(spec: &'a Spec) -> Self {
        Self {
            spec,
            symbols: Vec::new(),
            symbol_ids: HashMap::new(),
            types: HashMap::new(),
            fields: Vec::new(),
            field_ids: HashMap::new(),
            givens: HashMap::new(),
            given_values: Vec::new(),
            slots: Vec::new(),
            scope: Vec::new(),
            expanding: Vec::new(),
            definition_budget: 100_000,
            operand_depth: 0,
            quantified: 1,
            views: Vec::new(),
            variants: Vec::new(),
            locals: 0,
            constant_only: false,
            constants: "initial values must be constants",
            step: StepReads::One,
            unnamed: HashMap::new(),
            enums: Vec::new(),
            reading: None,
            partial_reads: Vec::new(),
        }
    }

    pub(super) fn compile(mut self) -> Result<Model> {
        let spec = self.spec;
        for declaration in &spec.types {
            self.declare_type(declaration)
                .map_err(|e| e.within(declaration.span))?;
        }
        let groups = self.interchangeable()?;
        for field in &spec.state {
            self.declare_field(&field.name, &field.kind, field.line)
                .map_err(|e| e.within(field.span))?;
        }
        for field in &spec.state {
            if self.symbol_ids.contains_key(&field.name) {
                return Err(Error::at(
                    field.line,
                    format!(
                        "state {} conflicts with the enum case of the same name",
                        field.name
                    ),
                )
                .spanned(field.span));
            }
        }
        self.declare_givens()?;
        for (name, condition) in &spec.definitions {
            if self.field_ids.contains_key(name) || self.symbol_ids.contains_key(name) {
                return Err(Error::at(
                    condition.line,
                    format!("definition {name} conflicts with a field or enum case"),
                ));
            }
            self.condition(condition)?;
        }
        let mut signatures = Vec::new();
        for action in &spec.actions {
            signatures.push(self.signature(action).map_err(|e| e.within(action.span))?);
        }
        self.check_partial_groups(&groups)?;
        let initial = self.initial_state()?;

        let mut properties = Vec::new();
        for property in &spec.properties {
            let premise = match &property.premise {
                Some(premise) => Some(self.condition(premise)?),
                None => None,
            };
            if property.kind == PropertyKind::Step {
                self.step = StepReads::After;
            }
            let condition = self.condition(&property.condition);
            self.step = StepReads::One;
            properties.push(CompiledProperty {
                kind: property.kind,
                premise,
                condition: condition?,
                text: property.display(),
                line: property.line,
                restriction: None,
                known: property.known,
            });
        }
        let terminal = match &spec.terminal {
            Some(condition) => Some(self.condition(condition)?),
            None => None,
        };

        let mut actions = Vec::new();
        for (action, params) in spec.actions.iter().zip(signatures) {
            actions.push(self.action(action, params)?);
        }
        for (compiled, property) in properties.iter_mut().zip(&spec.properties) {
            compiled.restriction = restriction(property, &actions)?;
        }
        let actor_fairness = spec
            .actor_fairness
            .iter()
            .map(|promise| {
                let actors = std::slice::from_ref(&promise.actor);
                Ok((
                    promise.fairness,
                    actions_of(actors, promise.line, &actions)?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let (calls, call_ids) = enumerate_calls(&actions)?;

        let mut model = Model {
            name: spec.name.clone(),
            fingerprint: spec.fingerprint.clone(),
            sources: spec.sources.clone(),
            component: None,
            state_limit: spec.state_limit,
            fields: self.fields,
            actions,
            symbols: self.symbols,
            slots: self.slots,
            initial,
            properties,
            terminal,
            scenarios: Vec::new(),
            calls,
            call_ids,
            actor_fairness,
            locals: self.locals.max(1),
            interchangeable: groups
                .into_iter()
                .map(|(_, ids, _)| ids.into_iter().map(i64::from).collect())
                .collect(),
            partial_reads: self.partial_reads,
        };
        crate::symmetry::validate(&model)?;
        let mut scenarios = Compiler {
            symbols: model.symbols.clone(),
            symbol_ids: self.symbol_ids,
            types: self.types,
            fields: model.fields.clone(),
            field_ids: self.field_ids,
            givens: self.givens,
            given_values: self.given_values,
            variants: self.variants,
            locals: model.locals,
            ..Compiler::new(spec)
        };
        for scenario in &spec.scenarios {
            let mut steps = Vec::new();
            for step in &scenario.steps {
                steps.push(match step {
                    ScenarioStep::Call(call) => CompiledStep::Call {
                        call: resolve_call(&model, call).map_err(|e| e.within(call.span))?,
                        line: call.line,
                    },
                    ScenarioStep::Reject(call) => CompiledStep::Reject {
                        call: resolve_call(&model, call).map_err(|e| e.within(call.span))?,
                        line: call.line,
                    },
                    ScenarioStep::Expect(condition) => {
                        CompiledStep::Expect(scenarios.condition(condition)?)
                    }
                });
            }
            model.scenarios.push(CompiledScenario {
                name: scenario.name.clone(),
                steps,
                line: scenario.line,
            });
        }
        model.locals = model.locals.max(scenarios.locals);
        Ok(model)
    }

    pub(super) fn symbol(&self, id: u32, line: usize) -> Result<(Ir, Ty)> {
        if let Some(kind) = self.unnamed.get(&id) {
            let name = self.symbols.get(at(id)).map_or("?", String::as_str);
            return Err(Error::at(
                line,
                format!(
                    "{name} is an interchangeable {kind}, so the specification cannot single it \
                     out; refer to it through a parameter or a quantifier"
                ),
            ));
        }
        Ok((Ir::Const(i64::from(id)), Ty::Enum(BTreeSet::from([id]))))
    }

    pub(super) fn describe(&self, domain: &Domain) -> String {
        match domain {
            Domain::Integer { min, max } => format!("an integer from {min} to {max}"),
            Domain::Boolean => "a boolean".to_string(),
            Domain::Enum(ids) => format!(
                "one of {}",
                ids.iter()
                    .map(|id| self.raw_value(domain, i64::from(*id)).source())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    pub(super) fn action(&mut self, action: &Action, params: Vec<Param>) -> Result<ActionInfo> {
        self.locals = self.locals.max(params.len());
        let mut requires = Vec::new();
        for condition in &action.requires {
            self.enter_action(&params, condition.params.as_deref());
            requires.push(self.condition(condition)?);
        }
        let mut assignments = Vec::new();
        for assignment in &action.assignments {
            self.enter_action(&params, assignment.params.as_deref());
            assignments.extend(self.assignment(assignment)?);
        }
        check_duplicate_targets(&assignments)?;
        self.scope.clear();
        Ok(ActionInfo {
            name: action.name.clone(),
            actor: action.actor.clone(),
            fairness: action.fairness,
            params,
            line: action.line,
            requires,
            assignments,
        })
    }

    /// Puts the action's parameters in scope at their call positions. A
    /// parameter outside `visible` keeps its slot but cannot be named.
    pub(super) fn enter_action(&mut self, params: &[Param], visible: Option<&[String]>) {
        self.scope = params
            .iter()
            .map(|param| {
                let name = match visible {
                    Some(visible) if !visible.contains(&param.name) => String::new(),
                    _ => param.name.clone(),
                };
                (name, Ty::of(&param.domain))
            })
            .collect();
    }

    /// `previous value`: `value` read in the state a step leaves from. A
    /// place stays a place, so `(previous m)[k]` reads the map before the
    /// step at the key `k` has after it.
    pub(super) fn previous(
        &mut self,
        value: &Expr,
        want: Option<&Ty>,
        line: usize,
    ) -> Result<Operand> {
        match self.step {
            StepReads::One => Err(Error::at(
                line,
                "'previous' reads the state a step leaves from, so it can only appear in 'each step ensures'",
            )),
            StepReads::Before { .. } => Err(Error::at(
                line,
                "'previous' is already reading the state before the step",
            )),
            StepReads::After => {
                self.step = StepReads::Before {
                    outer_views: self.views.len(),
                };
                let result = self.operand(value, want, line);
                self.step = StepReads::After;
                let by = self.slots.len();
                Ok(match result? {
                    Operand::Place(place) => Operand::Place(Place {
                        offset: if place.given {
                            place.offset
                        } else {
                            place.offset + by
                        },
                        steps: place
                            .steps
                            .into_iter()
                            .map(|step| KeyStep {
                                key: shifted(step.key, by),
                                ..step
                            })
                            .collect(),
                        label: format!("previous {}", place.label),
                        ..place
                    }),
                    Operand::Value(ir, ty) => Operand::Value(shifted(ir, by), ty),
                })
            }
        }
    }

    pub(super) fn condition(&mut self, condition: &Condition) -> Result<CompiledCondition> {
        let (ir, ty) = self
            .expr(&condition.expr, condition.line)
            .map_err(|e| e.within(condition.span))?;
        if ty != Ty::Bool {
            return Err(Error::at(
                condition.line,
                format!(
                    "'{}' must be true or false, but it is {}",
                    condition.source,
                    ty.noun()
                ),
            )
            .coded(Code::TypeMismatch)
            .spanned(condition.span));
        }
        Ok(CompiledCondition {
            ir,
            source: condition.source.clone(),
            line: condition.line,
        })
    }

    pub(super) fn assignment(
        &mut self,
        assignment: &Assignment,
    ) -> Result<Vec<CompiledAssignment>> {
        self.assignment_at(assignment)
            .map_err(|e| e.within(assignment.target))
    }

    pub(super) fn assignment_at(
        &mut self,
        assignment: &Assignment,
    ) -> Result<Vec<CompiledAssignment>> {
        let line = assignment.line;
        if let Some((Ir::Slot(slot), Ty::Int | Ty::Bool | Ty::Enum(_))) =
            self.scalar_field_at(&assignment.place)
        {
            let (value, ty) = self.expr_as(&assignment.value, None, line)?;
            if ty.is_scalar() && assignable(&ty, &self.slot_kind(slot)) {
                return Ok(vec![CompiledAssignment {
                    target: Target::Slot(slot),
                    value,
                    line,
                }]);
            }
        }
        let place = self.target(&assignment.place, line)?;
        let want = Ty::of_kind(&place.kind);
        let (value, ty) = self.expr_as(&assignment.value, Some(&want), line)?;
        if !assignable(&ty, &place.kind) {
            if let (Ty::Enum(ids), Ty::Variant(cases)) = (&ty, &want)
                && let Some((tag, members)) = cases
                    .iter()
                    .find(|(tag, members)| ids.contains(tag) && !members.is_empty())
            {
                let name = self.symbols.get(at(*tag)).cloned().unwrap_or_default();
                let example = members
                    .iter()
                    .map(|(member, _)| format!("{member}: ..."))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(Error::at(
                    line,
                    format!("{name} carries members; write '{name}({example})'"),
                )
                .coded(Code::TypeMismatch));
            }
            if let (FieldType::Map { key_type, .. }, true) = (&place.kind, ty.is_scalar()) {
                return Err(Error::at(
                    line,
                    format!(
                        "{name} is a map; assign '{name}[<{key_type}>]' or '{name}[each]'",
                        name = place.label
                    ),
                ));
            }
            return Err(Error::at(
                line,
                format!(
                    "{} is {}, but '{}' assigns {}",
                    place.label,
                    self.describe_kind(&place.kind),
                    assignment.source,
                    self.describe_ty(&ty)
                ),
            )
            .coded(Code::TypeMismatch));
        }
        let value = canonical(coerce(parts(value), &ty, &want), &place.kind);
        Ok(place
            .targets()
            .into_iter()
            .zip(value)
            .map(|(target, value)| CompiledAssignment {
                target,
                value,
                line,
            })
            .collect())
    }

    /// The place an assignment writes.
    pub(super) fn target(&mut self, expr: &Expr, line: usize) -> Result<Place> {
        match self.operand(expr, None, line)? {
            Operand::Place(place) if place.given => Err(Error::at(
                line,
                format!(
                    "{} is given, so no step can change it; keep what changes in a state field",
                    place.label
                ),
            )),
            Operand::Place(place) => Ok(place),
            Operand::Value(..) => Err(Error::at(
                line,
                "only a state field, or an entry or member of one, can be assigned",
            )),
        }
    }

    pub(super) fn describe_kind(&self, kind: &FieldType) -> String {
        match kind {
            FieldType::Scalar(domain) => self.describe(domain),
            FieldType::Map {
                key_type, value, ..
            } => format!("a map from {key_type} to {}", self.describe_kind(value)),
            FieldType::Record(members) => format!(
                "a record with ({})",
                members
                    .iter()
                    .map(|(name, kind)| format!("{name} is {}", self.describe_kind(kind)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            FieldType::Optional(value) => format!("{} or nothing", self.describe_kind(value)),
            FieldType::Set { element_type, .. } => format!("a set of {element_type}"),
            FieldType::List { capacity, element } => {
                format!(
                    "a list of at most {capacity} {}",
                    self.describe_kind(element)
                )
            }
            FieldType::Variant { cases, .. } => format!(
                "one of {}",
                cases
                    .iter()
                    .map(|(name, members)| if members.is_empty() {
                        name.clone()
                    } else {
                        format!(
                            "{name} with ({})",
                            members
                                .iter()
                                .map(|(member, kind)| format!(
                                    "{member} is {}",
                                    self.describe_kind(kind)
                                ))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    pub(super) fn describe_ty(&self, ty: &Ty) -> String {
        match ty {
            Ty::Enum(ids) => ids
                .iter()
                .map(|id| {
                    self.symbols
                        .get(at(*id))
                        .map_or_else(String::new, |name| Value::Symbol(name.clone()).source())
                })
                .collect::<Vec<_>>()
                .join(" or "),
            Ty::Record(members) => format!(
                "{{{}}}",
                members
                    .iter()
                    .map(|(name, ty)| format!("{name}: {}", self.describe_ty(ty)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Ty::Optional(value) => format!("{} or nothing", self.describe_ty(value)),
            Ty::Set(elements) => format!("a set of {}", self.describe(elements)),
            Ty::List { capacity, element } => {
                format!("a list of at most {capacity} {}", self.describe_ty(element))
            }
            Ty::Variant(cases) => cases
                .iter()
                .map(|(tag, _)| self.symbols.get(at(*tag)).cloned().unwrap_or_default())
                .collect::<Vec<_>>()
                .join(" or "),
            other => other.noun().to_string(),
        }
    }
}

pub(super) fn check_duplicate_targets(assignments: &[CompiledAssignment]) -> Result<()> {
    let mut slots = BTreeSet::new();
    let mut broad = BTreeSet::new();
    for assignment in assignments {
        let fresh = match &assignment.target {
            Target::Slot(slot) => slots.insert(*slot),
            Target::Every { offset, .. } => broad.insert(*offset),
            Target::Indexed { .. } => true,
        };
        if !fresh {
            return Err(Error::at(
                assignment.line,
                "this value is already assigned in the same block",
            ));
        }
    }
    Ok(())
}

pub(super) type Calls = (Vec<Call>, HashMap<Call, u32>);

pub(super) fn enumerate_calls(actions: &[ActionInfo]) -> Result<Calls> {
    let mut calls = Vec::new();
    for (index, action) in actions.iter().enumerate() {
        let mut combinations: usize = 1;
        for param in &action.params {
            combinations = combinations.saturating_mul(param.domain.size());
        }
        if combinations > MAX_ARGUMENT_COMBINATIONS {
            return Err(Error::of(
                crate::ErrorKind::Limit,
                Some(action.line),
                format!(
                    "action {} has {combinations} argument combinations; the limit is {MAX_ARGUMENT_COMBINATIONS}",
                    action.name
                ),
            ));
        }
        let mut pending = vec![Vec::new()];
        for param in &action.params {
            let values = param.domain.raws();
            pending = pending
                .into_iter()
                .flat_map(|prefix: Vec<i64>| {
                    values.iter().map(move |value| {
                        let mut args = prefix.clone();
                        args.push(*value);
                        args
                    })
                })
                .collect();
        }
        calls.extend(pending.into_iter().map(|args| Call {
            action: index,
            args,
        }));
        if calls.len() > MAX_CALLS {
            return Err(Error::of(
                crate::ErrorKind::Limit,
                Some(action.line),
                format!("the specification has more than {MAX_CALLS} distinct action calls"),
            ));
        }
    }
    let ids = calls
        .iter()
        .enumerate()
        .map(|(index, call)| (call.clone(), index32(index)))
        .collect();
    Ok((calls, ids))
}

/// The actions a property considers, or `None` for every action.
pub(super) fn restriction(
    property: &Property,
    actions: &[ActionInfo],
) -> Result<Option<Box<[bool]>>> {
    let (named, wanted) = match &property.scope {
        PropertyScope::All => return Ok(None),
        PropertyScope::Actors(actors) => {
            return actions_of(actors, property.line, actions).map(Some);
        }
        PropertyScope::Only(names) => (names, true),
        PropertyScope::Except(names) => (names, false),
    };
    let names: Vec<&str> = actions.iter().map(|action| action.name.as_str()).collect();
    if let Some(unknown) = named.iter().find(|name| !names.contains(&name.as_str())) {
        return Err(
            Error::at(property.line, format!("unknown action {unknown}"))
                .suggest_closest(unknown, names.iter().copied()),
        );
    }
    Ok(Some(
        actions
            .iter()
            .map(|action| named.contains(&action.name) == wanted)
            .collect(),
    ))
}

/// Which actions (by index) the actors take; an actor that takes none is an
/// error, as it is most likely misspelled.
pub(super) fn actions_of(
    actors: &[String],
    line: usize,
    actions: &[ActionInfo],
) -> Result<Box<[bool]>> {
    let declared: Vec<&str> = actions.iter().filter_map(|a| a.actor.as_deref()).collect();
    if let Some(unknown) = actors
        .iter()
        .find(|actor| !declared.contains(&actor.as_str()))
    {
        return Err(Error::at(
            line,
            format!("no action is taken by {unknown}; mark actions with 'by {unknown}'"),
        )
        .coded(Code::ActorUnknown)
        .suggest_closest(unknown, declared.iter().copied()));
    }
    Ok(actions
        .iter()
        .map(|action| {
            action
                .actor
                .as_ref()
                .is_some_and(|actor| actors.contains(actor))
        })
        .collect())
}

//! Finite deterministic observational refinement over two verified models.
use crate::ast::{ActionCall, CallArguments, Condition, PropertyKind, Value};
use crate::model::{
    Derived, Domain, FieldType, at, eval, index32, named_values, observation_matches, resolve_call,
};
use crate::{Error, ErrorKind, FieldInfo, Model, Result, Spec, Verification, verify};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write as _;

/// What the concrete model may do with a call the abstract model accepts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RefinementMode {
    /// Accept exactly the calls the abstract model accepts.
    #[default]
    Equivalence,
    /// Accept only calls the abstract model accepts, perhaps fewer.
    Inclusion,
}

/// Overrides for comparing an abstract contract with a concrete model.
#[derive(Debug, Clone)]
pub struct RefinementOptions {
    /// Abstract field to a concrete field, or to an expression over the
    /// concrete state that computes its value. Unlisted names match by identity.
    pub fields: BTreeMap<String, String>,
    /// Abstract action to concrete action. Unlisted names match by identity.
    pub actions: BTreeMap<String, String>,
    /// Maximum distinct pairs, including the initial pair. Defaults to one million.
    pub max_pairs: usize,
    pub mode: RefinementMode,
}

impl Default for RefinementOptions {
    fn default() -> Self {
        Self {
            fields: BTreeMap::new(),
            actions: BTreeMap::new(),
            max_pairs: 1_000_000,
            mode: RefinementMode::Equivalence,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refinement {
    /// Number of distinct reachable pairs checked in the completed comparison.
    pub state_pairs: usize,
    /// Abstract `must reach` and `whenever` rules, and a `may stop only when`
    /// rule, that were checked on the concrete model.
    pub carried_rules: usize,
}

/// Match each abstract declaration once, in declaration order. An explicit
/// rename must not capture the implicit target of another declaration.
fn correspondence<'a, T>(
    kind: &str,
    contract: &'a [T],
    concrete: &'a [T],
    name: fn(&T) -> &str,
    mapping: &BTreeMap<String, String>,
) -> Result<Vec<(&'a T, &'a T)>> {
    let available: BTreeMap<_, _> = concrete.iter().map(|item| (name(item), item)).collect();
    let mut unused: BTreeSet<_> = mapping.keys().map(String::as_str).collect();
    let mut used = HashSet::new();
    let mut pairs = Vec::with_capacity(contract.len());
    for item in contract {
        let from = name(item);
        unused.remove(from);
        let target = mapping.get(from).map_or(from, String::as_str);
        let Some(&other) = available.get(target) else {
            return Err(Error::new(format!(
                "abstract {kind} {from} has no matching concrete {kind} {target}"
            )));
        };
        if !used.insert(name(other)) {
            return Err(Error::new(format!(
                "several abstract {kind}s map to {target}"
            )));
        }
        pairs.push((item, other));
    }
    if let Some(key) = unused.first() {
        return Err(Error::new(format!(
            "unknown abstract {kind} in mapping: {key}"
        )));
    }
    Ok(pairs)
}

struct Calls {
    forward: Vec<u32>,
    // None marks an action private to the concrete model.
    reverse: Vec<Option<u32>>,
}

fn match_calls(contract: &Model, concrete: &Model, options: &RefinementOptions) -> Result<Calls> {
    let actions = correspondence(
        "action",
        &contract.actions,
        &concrete.actions,
        |a| &a.name,
        &options.actions,
    )?;
    let mut visible = HashSet::new();
    for (action, other) in &actions {
        if action.actor != other.actor {
            return Err(Error::new(format!(
                "actor differs for mapped actions {} and {}",
                action.name, other.name
            )));
        }
        visible.insert(other.name.as_str());
    }

    // Match the entire call alphabet, including calls refused in every state.
    let mut forward = Vec::with_capacity(contract.call_count());
    let mut reverse = vec![None; concrete.call_count()];
    for (i, call) in contract.calls.iter().enumerate() {
        let i = index32(i);
        let name = &actions[call.action].1.name;
        let args = CallArguments::Named(named_values(contract, i));
        let target = resolve_call(concrete, &ActionCall::new(name, args)).map_err(|error| {
            Error::new(format!(
                "{} has no matching call in concrete action {name}: {}",
                contract.call_text(i),
                error.message
            ))
        })?;
        forward.push(target);
        reverse[at(target)] = Some(i);
    }
    for (i, mapped) in reverse.iter().enumerate() {
        if mapped.is_none() && visible.contains(concrete.call_action(index32(i))) {
            return Err(Error::new(format!(
                "concrete call {} is outside the abstract action signature",
                concrete.call_text(index32(i))
            )));
        }
    }
    Ok(Calls { forward, reverse })
}

struct Visit {
    state: (u32, u32),
    parent: Option<(usize, u32)>,
}

/// Where the concrete model keeps an abstract field's value.
enum Source<'a> {
    Field(&'a FieldInfo),
    Computed {
        text: String,
        derived: Derived,
        domain: &'a Domain,
    },
}

struct View<'a> {
    field: &'a FieldInfo,
    source: Source<'a>,
}

struct Comparison<'a> {
    contract: &'a Verification,
    concrete: &'a Verification,
    /// The concrete model compiled again with the computed fields.
    derived: Option<Model>,
    fields: Vec<View<'a>>,
    calls: Calls,
    mode: RefinementMode,
}

impl Comparison<'_> {
    fn computed(
        &self,
        view: &View<'_>,
        text: &str,
        derived: &Derived,
        domain: &Domain,
        state: &[i64],
    ) -> Result<Value> {
        let Some(model) = &self.derived else {
            return Err(Error::new("computed fields need their compiled model"));
        };
        let at_state = || crate::display_state(&model.decode(state));
        let raw = eval(&derived.ir, state, &mut model.new_locals()).map_err(|fault| {
            Error::new(format!(
                "computing abstract {} as {text} faults in concrete state {}: {fault}",
                view.field.name,
                at_state()
            ))
        })?;
        let value = model.value(&derived.domain, raw);
        if self.contract.model.encode(domain, &value).is_none() {
            return Err(Error::new(format!(
                "abstract {} computed as {text} is {} in concrete state {}, which is not {}",
                view.field.name,
                value.source(),
                at_state(),
                self.contract.model.describe(domain)
            )));
        }
        Ok(value)
    }

    fn observation_difference(&self, (a, b): (u32, u32)) -> Result<Option<String>> {
        let left = self.contract.graph.state(a);
        let right = self.concrete.graph.state(b);
        for view in &self.fields {
            // The two models intern symbols independently. Decode only visible
            // fields, then compare them as observations of the abstract type.
            let field = view.field;
            let expected = self.contract.model.decode_field(field, left);
            let (name, actual) = match &view.source {
                Source::Field(other) => (
                    other.name.clone(),
                    self.concrete.model.decode_field(other, right),
                ),
                Source::Computed {
                    text,
                    derived,
                    domain,
                } => (
                    text.clone(),
                    self.computed(view, text, derived, domain, right)?,
                ),
            };
            if !observation_matches(&field.kind, &expected, &actual) {
                return Ok(Some(format!(
                    "concrete {name} is {}, but abstract {} is {}",
                    actual.source(),
                    field.name,
                    expected.source()
                )));
            }
        }
        Ok(None)
    }

    fn mismatch(&self, seen: &[Visit], mut here: usize, message: String) -> Error {
        let mut path = Vec::new();
        while let Some((parent, call)) = seen[here].parent {
            path.push((here, call));
            here = parent;
        }
        let mut left = self.contract.state(0);
        let mut right = self.concrete.state(0);
        let mut detail = format!(
            "{message}\npaired witness (abstract | concrete):\n  initially {} | {}",
            crate::display_state(&left),
            crate::display_state(&right)
        );
        for (index, call) in path.into_iter().rev() {
            let (a, b) = seen[index].state;
            let abstract_call = self.calls.reverse[at(call)]
                .map_or_else(|| "(stutter)".to_owned(), |id| self.contract.call_text(id));
            let next_left = self.contract.state(a);
            let next_right = self.concrete.state(b);
            let _ = write!(
                detail,
                "\n  {abstract_call} | {}  ->  {} | {}",
                self.concrete.call_text(call),
                crate::display_changes(&left, &next_left),
                crate::display_changes(&right, &next_right)
            );
            left = next_left;
            right = next_right;
        }
        Error::of(ErrorKind::Violation, None, detail)
    }

    /// The reachable pairs, in breadth-first order.
    fn search(&self, limit: usize) -> Result<Vec<(u32, u32)>> {
        let mut seen = vec![Visit {
            state: (0, 0),
            parent: None,
        }];
        let mut visited = HashSet::from([(0, 0)]);
        let mut layer = 0..1;
        let mut exhausted = false;
        loop {
            // Compare all observations at depth d before asking a call at
            // depth d+1. Otherwise a longer refusal can hide a shorter witness.
            for here in layer.clone() {
                if let Some(message) = self.observation_difference(seen[here].state)? {
                    return Err(self.mismatch(&seen, here, message));
                }
            }

            // Even a partial layer can contain a counterexample. Never
            // expand it or claim success if any of its pairs were omitted.
            if exhausted {
                return Err(Error::of(
                    ErrorKind::Limit,
                    None,
                    format!(
                        "refinement exceeds {} (raise --max-pairs to compare more)",
                        crate::counted(limit, "state pair", "state pairs")
                    ),
                ));
            }
            if layer.is_empty() {
                return Ok(seen.into_iter().map(|visit| visit.state).collect());
            }
            let next = layer.end;
            for here in layer {
                let (a, b) = seen[here].state;
                let required = match self.mode {
                    RefinementMode::Equivalence => self.contract.graph.out(a),
                    RefinementMode::Inclusion => &[],
                };
                for edge in required {
                    let call = self.calls.forward[at(edge.call)];
                    if self.concrete.graph.target(b, call).is_none() {
                        return Err(self.mismatch(
                            &seen,
                            here,
                            format!(
                                "concrete rejects {}, but abstract accepts {}",
                                self.concrete.call_text(call),
                                self.contract.call_text(edge.call)
                            ),
                        ));
                    }
                }
                for edge in self.concrete.graph.out(b) {
                    let next_a = match self.calls.reverse[at(edge.call)] {
                        None => a,
                        Some(call) => self.contract.graph.target(a, call).ok_or_else(|| {
                            self.mismatch(
                                &seen,
                                here,
                                format!(
                                    "concrete accepts {}, but abstract rejects {}",
                                    self.concrete.call_text(edge.call),
                                    self.contract.call_text(call)
                                ),
                            )
                        })?,
                    };
                    let pair = (next_a, edge.to);
                    // A refusal is already decidable at this pair. Finish
                    // checking the layer even if another pair won't fit.
                    if seen.len() == limit {
                        exhausted |= !visited.contains(&pair);
                    } else if visited.insert(pair) {
                        seen.push(Visit {
                            state: pair,
                            parent: Some((here, edge.call)),
                        });
                    }
                }
            }
            layer = next..seen.len();
        }
    }

    /// Each concrete state's abstract partner. Every abstract field is
    /// compared at every pair, and a state is its fields' values, so a
    /// concrete state has exactly one partner.
    fn partners(&self, pairs: &[(u32, u32)]) -> Result<Vec<u32>> {
        let mut partner = vec![u32::MAX; self.concrete.graph.state_count()];
        for &(a, b) in pairs {
            let Some(slot) = partner.get_mut(at(b)) else {
                return Err(Error::new("a refinement pair names no concrete state"));
            };
            if *slot != u32::MAX && *slot != a {
                return Err(Error::new(format!(
                    "concrete state {} matches two abstract states",
                    crate::display_state(&self.concrete.state(b))
                )));
            }
            *slot = a;
        }
        if partner.contains(&u32::MAX) {
            return Err(Error::new(
                "a reachable concrete state has no abstract partner",
            ));
        }
        Ok(partner)
    }

    /// Check the abstract model's progress rules on the concrete model: each
    /// `must reach` and `whenever` rule under the concrete model's fairness
    /// assumptions, and `may stop only when` at every concrete state where
    /// nothing is enabled. Without this, a concrete model that refuses every
    /// call, or that loops on private calls, refines any contract.
    fn carry_progress(&self, pairs: &[(u32, u32)]) -> Result<usize> {
        let contract = self.contract;
        let concrete = self.concrete;
        let partner = self.partners(pairs)?;
        let on_concrete = |flags: Vec<bool>| -> Vec<bool> {
            partner
                .iter()
                .map(|a| flags.get(at(*a)).copied().unwrap_or(false))
                .collect()
        };
        let mut carried = 0;
        if let Some(terminal) = &contract.model.terminal {
            carried += 1;
            // Like check_terminal, read the condition only at stops. It
            // may legitimately be undefined while the system can move.
            let mut locals = contract.model.new_locals();
            for (state, &partner) in partner.iter().enumerate() {
                let state = index32(state);
                if !concrete.graph.out(state).is_empty() {
                    continue;
                }
                let allowed = contract
                    .model
                    .holds(terminal, contract.graph.state(partner), &mut locals)
                    .map_err(|fault| {
                        Error::of(ErrorKind::Model, Some(fault.line), fault.message)
                            .with_counterexample(concrete.graph.trace_to(&concrete.model, state))
                    })?;
                if !allowed {
                    return Err(Error::of(
                        ErrorKind::Violation,
                        None,
                        format!(
                            "the concrete model stops where abstract 'may stop only when {}' does not hold",
                            terminal.source
                        ),
                    )
                    .with_counterexample(concrete.graph.trace_to(&concrete.model, state)));
                }
            }
        }
        for property in &contract.model.properties {
            if property.known
                || !matches!(
                    property.kind,
                    PropertyKind::Eventually | PropertyKind::LeadsTo
                )
            {
                continue;
            }
            let evaluate = |condition| {
                crate::properties::evaluate(&contract.model, &contract.graph, condition)
            };
            let goal = on_concrete(evaluate(&property.condition)?);
            let starts = match &property.premise {
                Some(premise) => on_concrete(evaluate(premise)?),
                None => (0..partner.len()).map(|state| state == 0).collect(),
            };
            carried += 1;
            let Some(run) =
                crate::properties::fair_miss(&concrete.model, &concrete.graph, starts, &goal)
            else {
                continue;
            };
            let reason = if run.loop_from.is_some() {
                "the concrete system can run forever without it happening, under its own fairness assumptions"
            } else {
                "the concrete system can stop before it happens"
            };
            return Err(Error::of(
                ErrorKind::Violation,
                None,
                format!("concrete breaks abstract '{}': {reason}", property.text),
            )
            .with_counterexample(concrete.graph.trace(
                &concrete.model,
                &run.path,
                run.loop_from,
            )));
        }
        Ok(carried)
    }
}

struct FieldMappings {
    renames: BTreeMap<String, String>,
    computed: Vec<(String, Condition)>,
}

/// Read each `--field` value that names a concrete field or nothing at all
/// as a rename, and anything else as an expression over the concrete state.
fn split_fields(options: &RefinementOptions, concrete: &Spec) -> Result<FieldMappings> {
    let mut renames = BTreeMap::new();
    let mut computed = Vec::new();
    for (field, target) in &options.fields {
        let name = target.trim();
        let plain = name.starts_with(|c: char| c.is_alphabetic() || c == '_')
            && !matches!(name, "true" | "false")
            && name.chars().all(|c| c.is_alphanumeric() || c == '_')
            && !concrete.definitions.contains_key(name);
        if plain || concrete.state.iter().any(|other| other.name == name) {
            renames.insert(field.clone(), name.to_owned());
        } else {
            let condition = crate::parser::parse_standalone_expression(target)
                .map_err(|e| Error::usage(format!("--field {field}: {}", e.message)))?;
            computed.push((field.clone(), condition));
        }
    }
    Ok(FieldMappings { renames, computed })
}

fn same_layout(left: &Model, right: &Model) -> bool {
    left.fields.len() == right.fields.len()
        && left
            .fields
            .iter()
            .zip(&right.fields)
            .all(|(a, b)| a.name == b.name && a.offset == b.offset && a.kind == b.kind)
}

/// Verify both specs on their full graphs, then compare reachable pairs.
/// Private concrete calls must preserve all abstract observations. In
/// [`RefinementMode::Equivalence`] each visible call must agree on acceptance
/// and refusal, including future call outcomes after private calls. In
/// [`RefinementMode::Inclusion`] the concrete model may refuse a call the
/// abstract model accepts, but every call it accepts must be accepted by the
/// abstract model with the same observations. In both modes the abstract
/// model's `must reach` and `whenever` rules must also hold on the concrete
/// model under the concrete model's fairness assumptions, and the concrete
/// model may stop only where the abstract `may stop only when` allows.
///
/// Both models are deterministic: a state and a call determine the next state.
/// So the abstract run matching a concrete run is unique, and exploring the
/// reachable pairs decides inclusion of the observed call sequences exactly.
///
/// # Errors
///
/// Returns the first verification or mapping error, a shortest mismatch
/// (counting private calls too), or a limit error if the search is incomplete.
pub fn refine(
    abstract_spec: &Spec,
    concrete_spec: &Spec,
    options: &RefinementOptions,
) -> Result<Refinement> {
    if options.max_pairs == 0 {
        return Err(Error::usage("refinement requires a positive pair limit"));
    }
    let contract = verify(abstract_spec)?;
    let concrete = verify(concrete_spec)?;
    let FieldMappings { renames, computed } = split_fields(options, concrete_spec)?;
    for (name, _) in &computed {
        if !contract
            .model
            .fields
            .iter()
            .any(|field| field.name == *name)
        {
            return Err(Error::new(format!(
                "unknown abstract field in mapping: {name}"
            )));
        }
    }
    let renamed: Vec<FieldInfo> = contract
        .model
        .fields
        .iter()
        .filter(|field| !computed.iter().any(|(name, _)| *name == field.name))
        .cloned()
        .collect();
    let pairs = correspondence(
        "field",
        &renamed,
        &concrete.model.fields,
        |f| &f.name,
        &renames,
    )?;
    let derived = if computed.is_empty() {
        None
    } else {
        let conditions: Vec<Condition> = computed.iter().map(|(_, c)| c.clone()).collect();
        let (model, derived) = Model::compile_derived(concrete_spec, &conditions)
            .map_err(|e| Error::usage(format!("--field: {}", e.message)))?;
        if !same_layout(&model, &concrete.model) {
            return Err(Error::new(
                "the concrete model compiled differently for computed fields",
            ));
        }
        Some((model, derived))
    };
    let mut fields = Vec::with_capacity(contract.model.fields.len());
    for field in &contract.model.fields {
        let position = computed.iter().position(|(name, _)| *name == field.name);
        let source = match (position, &derived) {
            (Some(index), Some((model, derived))) => {
                let FieldType::Scalar(domain) = &field.kind else {
                    return Err(Error::usage(format!(
                        "--field {}: only a number, true/false or enum field can be computed",
                        field.name
                    )));
                };
                let found = &derived[index];
                let agrees = matches!(
                    (domain, &found.domain),
                    (Domain::Integer { .. }, Domain::Integer { .. })
                        | (Domain::Boolean, Domain::Boolean)
                        | (Domain::Enum(_), Domain::Enum(_))
                );
                let text = computed[index].1.source.clone();
                if !agrees {
                    let noun = match &found.domain {
                        Domain::Integer { .. } => "a number".to_owned(),
                        other => model.describe(other),
                    };
                    return Err(Error::usage(format!(
                        "--field {}: {text} is {noun}, but abstract {} is {}",
                        field.name,
                        field.name,
                        contract.model.describe(domain)
                    )));
                }
                Source::Computed {
                    text,
                    derived: found.clone(),
                    domain,
                }
            }
            _ => {
                let Some(&(_, other)) = pairs.iter().find(|(from, _)| from.name == field.name)
                else {
                    return Err(Error::new(format!(
                        "abstract field {} has no source",
                        field.name
                    )));
                };
                Source::Field(other)
            }
        };
        fields.push(View { field, source });
    }
    let comparison = Comparison {
        contract: &contract,
        concrete: &concrete,
        derived: derived.map(|(model, _)| model),
        fields,
        calls: match_calls(&contract.model, &concrete.model, options)?,
        mode: options.mode,
    };
    let pairs = comparison.search(options.max_pairs)?;
    let carried_rules = comparison.carry_progress(&pairs)?;
    Ok(Refinement {
        state_pairs: pairs.len(),
        carried_rules,
    })
}

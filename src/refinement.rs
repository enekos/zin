//! Finite deterministic observational refinement over two verified models.
use crate::ast::{ActionCall, CallArguments};
use crate::model::{at, index32, named_values, observation_matches, resolve_call};
use crate::{Error, ErrorKind, FieldInfo, Model, Result, Spec, Verification, verify};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write as _;

/// Overrides for comparing an abstract contract with a concrete model.
#[derive(Debug, Clone)]
pub struct RefinementOptions {
    /// Abstract field to concrete field. Unlisted names match by identity.
    pub fields: BTreeMap<String, String>,
    /// Abstract action to concrete action. Unlisted names match by identity.
    pub actions: BTreeMap<String, String>,
    /// Maximum distinct pairs, including the initial pair. Defaults to one million.
    pub max_pairs: usize,
}

impl Default for RefinementOptions {
    fn default() -> Self {
        Self {
            fields: BTreeMap::new(),
            actions: BTreeMap::new(),
            max_pairs: 1_000_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refinement {
    /// Number of distinct reachable pairs checked in the completed comparison.
    pub state_pairs: usize,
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

struct Comparison<'a> {
    contract: &'a Verification,
    concrete: &'a Verification,
    fields: Vec<(&'a FieldInfo, &'a FieldInfo)>,
    calls: Calls,
}

impl Comparison<'_> {
    fn observation_difference(&self, (a, b): (u32, u32)) -> Option<String> {
        let left = self.contract.graph.state(a);
        let right = self.concrete.graph.state(b);
        for &(field, other) in &self.fields {
            // The two models intern symbols independently. Decode only visible
            // fields, then compare them as observations of the abstract type.
            let expected = self.contract.model.decode_field(field, left);
            let actual = self.concrete.model.decode_field(other, right);
            if !observation_matches(&field.kind, &expected, &actual) {
                return Some(format!(
                    "concrete {} is {}, but abstract {} is {}",
                    other.name,
                    actual.source(),
                    field.name,
                    expected.source()
                ));
            }
        }
        None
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

    fn search(&self, limit: usize) -> Result<Refinement> {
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
                if let Some(message) = self.observation_difference(seen[here].state) {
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
                return Ok(Refinement {
                    state_pairs: seen.len(),
                });
            }
            let next = layer.end;
            for here in layer {
                let (a, b) = seen[here].state;
                for edge in self.contract.graph.out(a) {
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
}

/// Verify both specs on their full graphs, then compare reachable pairs.
/// Each visible call must agree on acceptance and refusal. Private concrete
/// calls must preserve all abstract observations, including future call
/// outcomes. Each spec's liveness properties are checked independently.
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
    Comparison {
        contract: &contract,
        concrete: &concrete,
        fields: correspondence(
            "field",
            &contract.model.fields,
            &concrete.model.fields,
            |f| &f.name,
            &options.fields,
        )?,
        calls: match_calls(&contract.model, &concrete.model, options)?,
    }
    .search(options.max_pairs)
}

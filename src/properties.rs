use crate::ast::{Fairness, PropertyKind};
use crate::check::{KnownViolation, PropertyResult};
use crate::explore::{Counterexample, Edge, Graph};
use crate::model::{CompiledCondition, CompiledProperty, Model, at, index32};
use crate::{Error, ErrorKind, Result};
use std::collections::{HashMap, VecDeque};

pub(crate) mod assumptions;

const UNVISITED: u32 = u32::MAX;

pub(crate) struct Checked {
    pub results: Vec<PropertyResult>,
    pub known: Vec<KnownViolation>,
    pub notes: Vec<String>,
}

pub(crate) fn evaluate(
    model: &Model,
    graph: &Graph,
    condition: &CompiledCondition,
) -> Result<Vec<bool>> {
    let mut locals = model.new_locals();
    let mut result = Vec::with_capacity(graph.states.len());
    for (index, state) in graph.states.iter().enumerate() {
        let holds = model
            .holds(condition, state, &mut locals)
            .map_err(|fault| {
                Error::of(ErrorKind::Model, Some(fault.line), fault.message)
                    .with_counterexample(graph.trace_to(model, index32(index)))
            })?;
        result.push(holds);
    }
    Ok(result)
}

/// Checks every property the exploration has not. A `known violation:`
/// property must fail: its failure is recorded, and its holding is an error.
pub(crate) fn check_properties(model: &Model, graph: &Graph) -> Result<Checked> {
    let mut checked = Checked {
        results: Vec::new(),
        known: Vec::new(),
        notes: Vec::new(),
    };
    let mut predecessors = None;
    for property in &model.properties {
        match (
            check_property(model, graph, property, &mut predecessors)?,
            property.known,
        ) {
            (Verdict::Holds { witness, note }, false) => {
                checked.notes.extend(note);
                checked.results.push(PropertyResult {
                    text: property.text.clone(),
                    kind: property.kind,
                    line: property.line,
                    witness,
                });
            }
            (Verdict::Holds { .. }, true) => {
                return Err(Error::of(
                    ErrorKind::Violation,
                    Some(property.line),
                    format!(
                        "'{}' holds now: drop 'known violation:' to keep it proven",
                        property.text
                    ),
                ));
            }
            (Verdict::Fails(failure), false) => return Err(failure.into_error(property)),
            // A run on symmetry representatives that does not replay as a
            // real one is reported as an error, so the check is repeated on
            // the full state space, as for any other counterexample.
            (Verdict::Fails(failure), true)
                if failure
                    .counterexample
                    .as_ref()
                    .is_some_and(|run| !run.lifted) =>
            {
                return Err(failure.into_error(property));
            }
            (Verdict::Fails(failure), true) => checked.known.push(KnownViolation {
                text: property.text.clone(),
                line: property.line,
                reason: failure.reason,
                trace: failure.counterexample.map(|run| run.trace),
            }),
        }
    }
    Ok(checked)
}

enum Verdict {
    /// The witness state of a `can reach`, and a note to print.
    Holds {
        witness: Option<u32>,
        note: Option<String>,
    },
    Fails(Failure),
}

/// Why a property fails, and the run that shows it when there is one.
struct Failure {
    reason: String,
    counterexample: Option<Counterexample>,
}

impl Failure {
    fn verdict(reason: impl Into<String>, counterexample: Option<Counterexample>) -> Verdict {
        Verdict::Fails(Self {
            reason: reason.into(),
            counterexample,
        })
    }

    fn into_error(self, property: &CompiledProperty) -> Error {
        let error = Error::of(
            ErrorKind::Violation,
            Some(property.line),
            format!("'{}' fails: {}", property.text, self.reason),
        );
        match self.counterexample {
            Some(run) => error.with_counterexample(run),
            None => error,
        }
    }
}

const HOLDS: Verdict = Verdict::Holds {
    witness: None,
    note: None,
};

/// Whether the property holds; an error only for a fault while checking.
fn check_property(
    model: &Model,
    graph: &Graph,
    property: &CompiledProperty,
    predecessors: &mut Option<Vec<Vec<u32>>>,
) -> Result<Verdict> {
    match property.kind {
        PropertyKind::Always | PropertyKind::Never if property.invariant().is_some() => Ok(HOLDS),
        PropertyKind::Always | PropertyKind::Never => {
            let wanted = property.kind == PropertyKind::Always;
            let holds = evaluate(model, graph, &property.condition)?;
            Ok(match holds.iter().position(|holds| *holds != wanted) {
                Some(state) => Failure::verdict(
                    "a reachable state breaks it",
                    Some(graph.trace_to(model, index32(state))),
                ),
                None => HOLDS,
            })
        }
        PropertyKind::Sometimes => {
            let holds = evaluate(model, graph, &property.condition)?;
            let reachable = forward(graph, |call| admits(model, property, call));
            let by = if property.restriction.is_some() {
                " along their steps alone"
            } else {
                ""
            };
            Ok(
                match (0..holds.len()).find(|&state| holds[state] && reachable[state]) {
                    Some(first) => Verdict::Holds {
                        witness: Some(index32(first)),
                        note: None,
                    },
                    None => Failure::verdict(format!("no reachable state satisfies it{by}"), None),
                },
            )
        }
        PropertyKind::Eventually | PropertyKind::LeadsTo => {
            let predecessors = predecessors.get_or_insert_with(|| graph.predecessors());
            liveness(model, graph, property, predecessors)
        }
        PropertyKind::AlwaysPossible => {
            let goal = evaluate(model, graph, &property.condition)?;
            let can_reach = if property.restriction.is_some() {
                let through = graph.predecessors_through(|call| admits(model, property, call));
                backward(&goal, &through, |_| true)
            } else {
                let predecessors = predecessors.get_or_insert_with(|| graph.predecessors());
                backward(&goal, predecessors, |_| true)
            };
            Ok(match can_reach.iter().position(|reachable| !reachable) {
                Some(stuck) => Failure::verdict(
                    "after this execution it can never happen again",
                    Some(graph.trace_to(model, index32(stuck))),
                ),
                None => HOLDS,
            })
        }
        PropertyKind::Cause => {
            let holds = evaluate(model, graph, &property.condition)?;
            Ok(match caused(model, graph, property, &holds) {
                Some(path) => Failure::verdict(
                    "the last step causes it with no one else acting since it last held",
                    Some(graph.trace(model, &path, None)),
                ),
                None => HOLDS,
            })
        }
        PropertyKind::Step => Ok(match broken_step(model, graph, property)? {
            Some(path) => Failure::verdict(
                "the last step breaks it",
                Some(graph.trace(model, &path, None)),
            ),
            None => HOLDS,
        }),
        PropertyKind::Take => {
            let holds = evaluate(model, graph, &property.condition)?;
            Ok(match taken(model, graph, property, &holds) {
                Some(path) => Failure::verdict(
                    "the last step is one it rules out",
                    Some(graph.trace(model, &path, None)),
                ),
                None => HOLDS,
            })
        }
    }
}

/// The shortest run whose last step breaks an `each step ensures` property.
/// The condition is evaluated on the state the step reaches followed by the
/// state it leaves from, where `previous` reads. With symmetry reduction an
/// edge leads to a representative, a renaming of the state the step actually
/// reaches, so the step is taken again rather than read off the edge.
fn broken_step(
    model: &Model,
    graph: &Graph,
    property: &CompiledProperty,
) -> Result<Option<Vec<Edge>>> {
    let mut locals = model.new_locals();
    let mut pair = Vec::new();
    for (index, before) in graph.states.iter().enumerate() {
        let state = index32(index);
        for edge in graph.out(state) {
            if !admits(model, property, edge.call) {
                continue;
            }
            let fault = |fault: crate::model::Fault| {
                let mut path = graph.path_to(state);
                path.push(*edge);
                Error::of(ErrorKind::Model, Some(fault.line), fault.message)
                    .with_counterexample(graph.trace(model, &path, None))
            };
            pair.clear();
            if graph.reduced() {
                let Some(after) = model.step(edge.call, before, &mut locals).map_err(fault)? else {
                    continue;
                };
                pair.extend_from_slice(&after);
            } else {
                pair.extend_from_slice(graph.state(edge.to));
            }
            pair.extend_from_slice(before);
            if !model
                .holds(&property.condition, &pair, &mut locals)
                .map_err(fault)?
            {
                let mut path = graph.path_to(state);
                path.push(*edge);
                return Ok(Some(path));
            }
        }
    }
    Ok(None)
}

/// The shortest run whose last step is one the property forbids: an admitted
/// call from a state where the condition holds. States are numbered in
/// breadth-first order, so the first such state has the shortest path.
fn taken(
    model: &Model,
    graph: &Graph,
    property: &CompiledProperty,
    holds: &[bool],
) -> Option<Vec<Edge>> {
    (0..graph.states.len()).find_map(|state| {
        let state = index32(state);
        let edge = graph
            .out(state)
            .iter()
            .find(|edge| flag(holds, state) && admits(model, property, edge.call))?;
        let mut path = graph.path_to(state);
        path.push(*edge);
        Some(path)
    })
}

fn admits(model: &Model, property: &CompiledProperty, call: u32) -> bool {
    model
        .calls
        .get(at(call))
        .is_some_and(|call| property.admits(call.action))
}

/// The states reachable from the initial state along edges whose call `admits`.
fn forward(graph: &Graph, admits: impl Fn(u32) -> bool) -> Vec<bool> {
    let mut reached = vec![false; graph.states.len()];
    let mut queue = VecDeque::new();
    if let Some(initial) = reached.first_mut() {
        *initial = true;
        queue.push_back(0_u32);
    }
    while let Some(state) = queue.pop_front() {
        for edge in graph.out(state).iter().filter(|edge| admits(edge.call)) {
            if let Some(mark) = reached.get_mut(at(edge.to))
                && !*mark
            {
                *mark = true;
                queue.push_back(edge.to);
            }
        }
    }
    reached
}

/// The shortest run in which the condition starts to hold although only the
/// property's actors have acted since it last held, or since the start.
///
/// Breadth-first search over pairs of a state and whether anyone else has
/// acted since the condition last held. A step by someone else sets the bit;
/// a step out of a state where the condition holds clears it, because that
/// occurrence used up whatever the others did.
fn caused(
    model: &Model,
    graph: &Graph,
    property: &CompiledProperty,
    holds: &[bool],
) -> Option<Vec<Edge>> {
    let node = |state: u32, others: bool| at(state) * 2 + usize::from(others);
    let mut parent: Vec<Option<(usize, Edge)>> = vec![None; graph.states.len() * 2];
    let mut seen = vec![false; graph.states.len() * 2];
    let mut queue = VecDeque::from([(0_u32, false)]);
    *seen.first_mut()? = true;
    while let Some((from, others)) = queue.pop_front() {
        for edge in graph.out(from) {
            let alone = admits(model, property, edge.call);
            let next = !alone || (others && !flag(holds, from));
            if alone && !next && flag(holds, edge.to) && !flag(holds, from) {
                let mut path = vec![*edge];
                let mut at_node = node(from, others);
                while let Some((previous, edge)) = parent.get(at_node).copied().flatten() {
                    path.push(edge);
                    at_node = previous;
                }
                path.reverse();
                return Some(path);
            }
            let to = node(edge.to, next);
            if let Some(mark) = seen.get_mut(to)
                && !*mark
            {
                *mark = true;
                if let Some(slot) = parent.get_mut(to) {
                    *slot = Some((node(from, others), *edge));
                }
                queue.push_back((edge.to, next));
            }
        }
    }
    None
}

fn backward(
    seeds: &[bool],
    predecessors: &[Vec<u32>],
    allowed: impl Fn(usize) -> bool,
) -> Vec<bool> {
    let mut marked = seeds.to_vec();
    let mut queue: VecDeque<usize> = seeds
        .iter()
        .enumerate()
        .filter(|(_, seed)| **seed)
        .map(|(index, _)| index)
        .collect();
    while let Some(state) = queue.pop_front() {
        for previous in predecessors.get(state).map_or(&[][..], |list| list) {
            let previous = at(*previous);
            if !allowed(previous) {
                continue;
            }
            if let Some(mark) = marked.get_mut(previous)
                && !*mark
            {
                *mark = true;
                queue.push_back(previous);
            }
        }
    }
    marked
}

fn flag(flags: &[bool], state: u32) -> bool {
    flags.get(at(state)).copied().unwrap_or(false)
}

fn liveness(
    model: &Model,
    graph: &Graph,
    property: &CompiledProperty,
    predecessors: &[Vec<u32>],
) -> Result<Verdict> {
    let Some(obligation) = Liveness::evaluate(model, graph, property)? else {
        return Ok(Verdict::Holds {
            witness: None,
            note: Some(format!(
                "'{}' holds vacuously: its 'whenever' condition is never true",
                property.text
            )),
        });
    };
    let Some(run) = obligation.failure(graph, predecessors, &promises(model)) else {
        return Ok(HOLDS);
    };
    let reason = if run.loop_from.is_some() {
        "the system can run forever without it happening"
    } else {
        "the system can stop before it happens"
    };
    Ok(Failure::verdict(
        reason,
        Some(graph.trace(model, &run.path, run.loop_from)),
    ))
}

struct BadRun {
    path: Vec<Edge>,
    loop_from: Option<usize>,
}

/// Only the fair components change between trials. Keep the trigger and
/// goal evaluation fixed even for quantified conditions on large graphs.
struct Liveness {
    starts: Vec<bool>,
    region: Vec<bool>,
}

impl Liveness {
    fn evaluate(model: &Model, graph: &Graph, property: &CompiledProperty) -> Result<Option<Self>> {
        let goal = evaluate(model, graph, &property.condition)?;
        let region = goal.into_iter().map(|goal| !goal).collect();
        let starts = match &property.premise {
            Some(premise) => evaluate(model, graph, premise)?,
            None => (0..graph.states.len()).map(|state| state == 0).collect(),
        };
        Ok(starts
            .iter()
            .any(|start| *start)
            .then_some(Self { starts, region }))
    }

    fn failure(
        &self,
        graph: &Graph,
        predecessors: &[Vec<u32>],
        fair: &[Promise],
    ) -> Option<BadRun> {
        let Self { starts, region } = self;
        let component_of = fair_components(graph, fair, region);
        let mut doomed: Vec<bool> = component_of
            .iter()
            .map(|component| *component != UNVISITED)
            .collect();
        for (state, in_region) in region.iter().enumerate() {
            if *in_region
                && graph.out(index32(state)).is_empty()
                && let Some(mark) = doomed.get_mut(state)
            {
                *mark = true;
            }
        }
        let can_fail = backward(&doomed, predecessors, |state| {
            region.get(state).copied().unwrap_or(false)
        });
        let start = (0..graph.states.len())
            .find(|state| flag(starts, index32(*state)) && flag(&can_fail, index32(*state)))?;

        let start = index32(start);
        let mut path = graph.path_to(start);
        let to_doom = route(
            graph,
            start,
            |state| flag(region, state),
            |state| flag(&doomed, state),
            false,
        );
        let end = to_doom.last().map_or(start, |edge| edge.to);
        path.extend(to_doom);
        if graph.out(end).is_empty() {
            return Some(BadRun {
                path,
                loop_from: None,
            });
        }
        let component = component_of.get(at(end)).copied().unwrap_or(UNVISITED);
        let loop_from = path.len();
        path.extend(fair_cycle(graph, fair, &component_of, component, end));
        Some(BadRun {
            path,
            loop_from: Some(loop_from),
        })
    }
}

/// A fairness assumption: when one of `calls` stays enabled (weak), or is
/// enabled again and again (strong), one of them is eventually taken. A fair
/// action makes one promise per call; `assume <actor> eventually acts` makes
/// one for all of the actor's calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Promise {
    kind: Fairness,
    /// Sorted.
    calls: Vec<u32>,
}

impl Promise {
    fn covers(&self, call: u32) -> bool {
        self.calls.binary_search(&call).is_ok()
    }

    fn enabled_at(&self, graph: &Graph, state: u32) -> bool {
        graph.out(state).iter().any(|edge| self.covers(edge.call))
    }
}

fn promises(model: &Model) -> Vec<Promise> {
    expand_promises(
        model,
        |i| {
            model
                .actions
                .get(i)
                .map_or(Fairness::Unfair, |a| a.fairness)
        },
        |_| true,
    )
}

fn expand_promises(
    model: &Model,
    per_call: impl Fn(usize) -> Fairness,
    include_actor: impl Fn(usize) -> bool,
) -> Vec<Promise> {
    let action = |call: u32| model.calls.get(at(call)).map(|call| call.action);
    let calls = 0..index32(model.calls.len());
    let mut promises: Vec<Promise> = calls
        .clone()
        .filter_map(|call| {
            let kind = action(call).map_or(Fairness::Unfair, &per_call);
            (kind != Fairness::Unfair).then(|| Promise {
                kind,
                calls: vec![call],
            })
        })
        .collect();
    for (i, (kind, actions)) in model.actor_fairness.iter().enumerate() {
        if !include_actor(i) {
            continue;
        }
        let calls = calls
            .clone()
            .filter(|call| action(*call).is_some_and(|action| actions.get(action) == Some(&true)))
            .collect();
        promises.push(Promise { kind: *kind, calls });
    }
    promises
}

/// The states of `region` that lie on a fair cycle inside it, grouped into
/// strongly connected components (`UNVISITED` for every other state).
///
/// A component holds a fair cycle when it has an internal edge, every weakly
/// fair call enabled in all of its states is taken inside it, and every
/// strongly fair call enabled anywhere in it is taken inside it. A component
/// that fails only the strong condition may still contain a fair cycle that
/// avoids the states enabling the offending calls, so those states are
/// removed and the rest is decomposed again (Emerson and Lei). Each round
/// removes at least one state, and a component's set of enabled strongly fair
/// calls shrinks on every round it survives, so this terminates quickly.
fn fair_components(graph: &Graph, fair: &[Promise], region: &[bool]) -> Vec<u32> {
    let mut alive = region.to_vec();
    loop {
        let component_of = components(graph, &alive);
        let mut members: HashMap<u32, Vec<u32>> = HashMap::new();
        for (state, component) in component_of.iter().enumerate() {
            if *component != UNVISITED {
                members.entry(*component).or_default().push(index32(state));
            }
        }
        let mut changed = false;
        for (component, states) in &members {
            let usage = &usage(graph, fair, &component_of, *component, states);
            let starved = |kind: Fairness, everywhere: bool| {
                fair.iter().enumerate().filter(move |(index, promise)| {
                    let enabled = usage.enabled.get(*index).copied().unwrap_or(0);
                    promise.kind == kind
                        && enabled > 0
                        && (!everywhere || enabled == states.len())
                        && usage.taken.get(*index).is_some_and(Option::is_none)
                })
            };
            let removed: Vec<u32> =
                if usage.internal_edges == 0 || starved(Fairness::Weak, true).next().is_some() {
                    states.clone()
                } else {
                    let strong: Vec<&Promise> = starved(Fairness::Strong, false)
                        .map(|(_, promise)| promise)
                        .collect();
                    states
                        .iter()
                        .filter(|state| {
                            strong
                                .iter()
                                .any(|promise| promise.enabled_at(graph, **state))
                        })
                        .copied()
                        .collect()
                };
            for state in removed {
                if let Some(mark) = alive.get_mut(at(state)) {
                    *mark = false;
                    changed = true;
                }
            }
        }
        if !changed {
            return component_of;
        }
    }
}

fn components(graph: &Graph, region: &[bool]) -> Vec<u32> {
    let count = graph.states.len();
    let mut order = vec![UNVISITED; count];
    let mut low = vec![UNVISITED; count];
    let mut component = vec![UNVISITED; count];
    let mut on_stack = vec![false; count];
    let mut stack: Vec<u32> = Vec::new();
    let mut work: Vec<(u32, usize)> = Vec::new();
    let mut next_order: u32 = 0;
    let mut next_component: u32 = 0;

    for root in 0..count {
        if !region.get(root).copied().unwrap_or(false)
            || order.get(root).copied() != Some(UNVISITED)
        {
            continue;
        }
        work.push((index32(root), 0));
        while let Some((state, position)) = work.last().copied() {
            let here = at(state);
            if position == 0 {
                if let (Some(order), Some(low)) = (order.get_mut(here), low.get_mut(here)) {
                    *order = next_order;
                    *low = next_order;
                }
                next_order += 1;
                stack.push(state);
                if let Some(mark) = on_stack.get_mut(here) {
                    *mark = true;
                }
            }
            if let Some(edge) = graph.out(state).get(position) {
                if let Some(top) = work.last_mut() {
                    top.1 += 1;
                }
                let to = at(edge.to);
                if !region.get(to).copied().unwrap_or(false) {
                    continue;
                }
                let to_order = order.get(to).copied().unwrap_or(UNVISITED);
                if to_order == UNVISITED {
                    work.push((edge.to, 0));
                } else if on_stack.get(to).copied().unwrap_or(false)
                    && let Some(low) = low.get_mut(here)
                {
                    *low = (*low).min(to_order);
                }
                continue;
            }
            work.pop();
            let here_low = low.get(here).copied().unwrap_or(UNVISITED);
            if let Some((parent, _)) = work.last()
                && let Some(low) = low.get_mut(at(*parent))
            {
                *low = (*low).min(here_low);
            }
            if order.get(here).copied() == Some(here_low) {
                while let Some(member) = stack.pop() {
                    if let Some(mark) = on_stack.get_mut(at(member)) {
                        *mark = false;
                    }
                    if let Some(slot) = component.get_mut(at(member)) {
                        *slot = next_component;
                    }
                    if member == state {
                        break;
                    }
                }
                next_component += 1;
            }
        }
    }
    component
}

struct Usage {
    internal_edges: usize,
    /// Per promise: in how many of the component's states it is enabled.
    enabled: Vec<usize>,
    /// Per promise: an internal edge that keeps it, and the state it leaves.
    taken: Vec<Option<(u32, Edge)>>,
}

fn usage(
    graph: &Graph,
    fair: &[Promise],
    component_of: &[u32],
    component: u32,
    states: &[u32],
) -> Usage {
    let mut usage = Usage {
        internal_edges: 0,
        enabled: vec![0; fair.len()],
        taken: vec![None; fair.len()],
    };
    let mut enabled = vec![false; fair.len()];
    for state in states {
        enabled.fill(false);
        for edge in graph.out(*state) {
            let internal = component_of.get(at(edge.to)).copied() == Some(component);
            usage.internal_edges += usize::from(internal);
            for (index, promise) in fair.iter().enumerate() {
                if !promise.covers(edge.call) {
                    continue;
                }
                if let Some(mark) = enabled.get_mut(index) {
                    *mark = true;
                }
                if internal && let Some(slot @ None) = usage.taken.get_mut(index) {
                    *slot = Some((*state, *edge));
                }
            }
        }
        for (count, enabled) in usage.enabled.iter_mut().zip(&enabled) {
            *count += usize::from(*enabled);
        }
    }
    usage
}

fn route(
    graph: &Graph,
    from: u32,
    inside: impl Fn(u32) -> bool,
    accept: impl Fn(u32) -> bool,
    must_move: bool,
) -> Vec<Edge> {
    graph
        .shortest_path(from, inside, accept, must_move)
        .into_iter()
        .filter_map(|index| graph.edges.get(index).copied())
        .collect()
}

fn fair_cycle(
    graph: &Graph,
    fair: &[Promise],
    component_of: &[u32],
    component: u32,
    entry: u32,
) -> Vec<Edge> {
    let states: Vec<u32> = component_of
        .iter()
        .enumerate()
        .filter(|(_, id)| **id == component)
        .map(|(state, _)| index32(state))
        .collect();
    let usage = usage(graph, fair, component_of, component, &states);
    let inside = |state: u32| component_of.get(at(state)).copied() == Some(component);
    let mut cycle: Vec<Edge> = Vec::new();
    let mut current = entry;
    for (index, promise) in fair.iter().enumerate() {
        let enabled = usage.enabled.get(index).copied().unwrap_or(0);
        if enabled == 0 {
            continue;
        }
        let disabled_at = |state: u32| !promise.enabled_at(graph, state);
        let strong = promise.kind == Fairness::Strong;
        let satisfied = cycle.iter().any(|edge| promise.covers(edge.call))
            || !strong && (disabled_at(entry) || cycle.iter().any(|edge| disabled_at(edge.to)));
        if satisfied {
            continue;
        }
        if enabled == states.len() || strong {
            let Some((from, edge)) = usage.taken.get(index).copied().flatten() else {
                continue;
            };
            cycle.extend(route(graph, current, inside, |state| state == from, false));
            cycle.push(edge);
            current = edge.to;
        } else {
            let leg = route(graph, current, inside, disabled_at, false);
            current = leg.last().map_or(current, |edge| edge.to);
            cycle.extend(leg);
        }
    }
    let must_move = cycle.is_empty();
    cycle.extend(route(
        graph,
        current,
        inside,
        |state| state == entry,
        must_move,
    ));
    cycle
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rng(u64);

    impl Rng {
        fn below(&mut self, bound: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % bound
        }
    }

    fn random_graph(rng: &mut Rng, states: usize, calls: u32) -> Graph {
        let mut graph = Graph {
            states: (0..states).map(|_| Box::from([])).collect(),
            parents: vec![None; states],
            edges: Vec::new(),
            first_edge: Vec::new(),
            index: HashMap::new(),
            symmetry: None,
        };
        for _ in 0..states {
            graph.first_edge.push(graph.edges.len());
            for call in 0..calls {
                if rng.below(2) == 0 {
                    let to = index32(usize::try_from(rng.below(states as u64)).unwrap());
                    graph.edges.push(Edge { call, to });
                }
            }
        }
        graph.first_edge.push(graph.edges.len());
        graph
    }

    /// Whether some run stays in exactly `subset` forever while respecting
    /// fairness: the subset is strongly connected through its own edges, and
    /// the run may take every one of those edges infinitely often.
    /// Whether a run around `edges`, visiting `states`, keeps `promise`.
    fn kept(graph: &Graph, promise: &Promise, edges: &[Edge], states: &[u32]) -> bool {
        let taken = edges.iter().any(|edge| promise.covers(edge.call));
        let enabled = |state: &u32| promise.enabled_at(graph, *state);
        match promise.kind {
            Fairness::Unfair => true,
            Fairness::Weak => taken || !states.iter().all(enabled),
            Fairness::Strong => taken || !states.iter().any(enabled),
        }
    }

    fn fair_subset(graph: &Graph, fair: &[Promise], subset: &[bool]) -> bool {
        let members: Vec<u32> = (0..subset.len())
            .filter(|state| subset[*state])
            .map(index32)
            .collect();
        let inside = |state: u32| subset[at(state)];
        let Some(first) = members.first() else {
            return false;
        };
        let internal: Vec<Edge> = members
            .iter()
            .flat_map(|state| graph.out(*state).iter().copied())
            .filter(|edge| inside(edge.to))
            .collect();
        if internal.is_empty() {
            return false;
        }
        let reach = |from: u32, forward: bool| {
            let mut seen = vec![false; subset.len()];
            let mut stack = vec![from];
            seen[at(from)] = true;
            while let Some(state) = stack.pop() {
                for other in &members {
                    let (a, b) = if forward {
                        (state, *other)
                    } else {
                        (*other, state)
                    };
                    if !seen[at(*other)] && graph.out(a).iter().any(|edge| edge.to == b) {
                        seen[at(*other)] = true;
                        stack.push(*other);
                    }
                }
            }
            members.iter().all(|state| seen[at(*state)])
        };
        if !reach(*first, true) || !reach(*first, false) {
            return false;
        }
        fair.iter()
            .all(|promise| kept(graph, promise, &internal, &members))
    }

    #[test]
    fn fair_components_match_brute_force_over_every_subset() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..3000 {
            let states = usize::try_from(rng.below(7) + 1).unwrap();
            let calls = u32::try_from(rng.below(4) + 1).unwrap();
            let graph = random_graph(&mut rng, states, calls);
            // One promise per fair call, as fair actions make, then up to
            // two over random groups of calls, as fair actors make.
            let kind = |rng: &mut Rng| {
                if rng.below(2) == 0 {
                    Fairness::Weak
                } else {
                    Fairness::Strong
                }
            };
            let mut fair = Vec::new();
            for call in 0..calls {
                if rng.below(3) != 0 {
                    fair.push(Promise {
                        kind: kind(&mut rng),
                        calls: vec![call],
                    });
                }
            }
            for _ in 0..rng.below(3) {
                let calls: Vec<u32> = (0..calls).filter(|_| rng.below(2) == 0).collect();
                if !calls.is_empty() {
                    fair.push(Promise {
                        kind: kind(&mut rng),
                        calls,
                    });
                }
            }
            let region: Vec<bool> = (0..states).map(|_| rng.below(4) != 0).collect();

            let mut expected = vec![false; states];
            for mask in 1u32..(1 << states) {
                let subset: Vec<bool> = (0..states).map(|state| mask & (1 << state) != 0).collect();
                if subset
                    .iter()
                    .zip(&region)
                    .any(|(member, allowed)| *member && !allowed)
                {
                    continue;
                }
                if fair_subset(&graph, &fair, &subset) {
                    for (state, member) in subset.iter().enumerate() {
                        expected[state] |= *member;
                    }
                }
            }
            let component_of = fair_components(&graph, &fair, &region);
            let actual: Vec<bool> = component_of.iter().map(|c| *c != UNVISITED).collect();
            assert_eq!(actual, expected, "fairness {fair:?}, region {region:?}");

            for (state, member) in actual.iter().enumerate() {
                if !member {
                    continue;
                }
                let entry = index32(state);
                let component = component_of[state];
                let cycle = fair_cycle(&graph, &fair, &component_of, component, entry);
                assert!(!cycle.is_empty());
                assert_eq!(cycle.last().map(|edge| edge.to), Some(entry));
                let mut on_cycle = vec![false; states];
                let mut current = entry;
                for edge in &cycle {
                    assert!(graph.out(current).contains(edge), "{cycle:?} is not a path");
                    current = edge.to;
                    on_cycle[at(current)] = true;
                }
                let visited: Vec<u32> = (0..states).filter(|s| on_cycle[*s]).map(index32).collect();
                for promise in &fair {
                    assert!(
                        kept(&graph, promise, &cycle, &visited),
                        "cycle {cycle:?} starves {promise:?}"
                    );
                }
            }
        }
    }
}

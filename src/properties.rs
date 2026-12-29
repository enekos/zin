use crate::ast::{Fairness, PropertyKind};
use crate::check::{KnownViolation, PropertyResult};
use crate::explore::{Counterexample, Edge, Graph};
use crate::model::{CompiledCondition, CompiledProperty, Model, at, index32};
use crate::per_state::PerState;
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
) -> Result<PerState<bool>> {
    let mut locals = model.new_locals();
    graph
        .states
        .iter()
        .map(|(state, values)| {
            model
                .holds(condition, values, &mut locals)
                .map_err(|fault| {
                    Error::of(ErrorKind::Model, Some(fault.line), fault.message)
                        .with_counterexample(graph.trace_to(model, state))
                })
        })
        .collect()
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
    predecessors: &mut Option<PerState<Vec<u32>>>,
) -> Result<Verdict> {
    match property.kind {
        PropertyKind::Always | PropertyKind::Never if property.invariant().is_some() => Ok(HOLDS),
        PropertyKind::Always | PropertyKind::Never => {
            let wanted = property.kind == PropertyKind::Always;
            let holds = evaluate(model, graph, &property.condition)?;
            Ok(match holds.find(|holds| *holds != wanted) {
                Some(state) => Failure::verdict(
                    "a reachable state breaks it",
                    Some(graph.trace_to(model, state)),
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
                match graph
                    .numbers()
                    .find(|state| holds[*state] && reachable[*state])
                {
                    Some(first) => Verdict::Holds {
                        witness: Some(first),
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
            Ok(match can_reach.find(|reachable| !reachable) {
                Some(stuck) => Failure::verdict(
                    "after this execution it can never happen again",
                    Some(graph.trace_to(model, stuck)),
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
    for (state, before) in graph.states.iter() {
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
    holds: &PerState<bool>,
) -> Option<Vec<Edge>> {
    let mut matching = graph.numbers().filter(|state| holds[*state]);
    matching.find_map(|state| {
        let mut out = graph.out(state).iter();
        let edge = out.find(|edge| admits(model, property, edge.call))?;
        let mut path = graph.path_to(state);
        path.push(*edge);
        Some(path)
    })
}

fn admits(model: &Model, property: &CompiledProperty, call: u32) -> bool {
    property.admits(model.calls[at(call)].action)
}

/// The states reachable from the initial state along edges whose call `admits`.
fn forward(graph: &Graph, admits: impl Fn(u32) -> bool) -> PerState<bool> {
    let mut reached = graph.per_state(false);
    reached.mark(0);
    let mut queue = VecDeque::from([0]);
    while let Some(state) = queue.pop_front() {
        for edge in graph.out(state).iter().filter(|edge| admits(edge.call)) {
            if reached.mark(edge.to) {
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
    holds: &PerState<bool>,
) -> Option<Vec<Edge>> {
    /// How the search first reached a state, one entry per value of the bit.
    #[derive(Clone, Copy)]
    enum Seen {
        No,
        Start,
        From(u32, bool, Edge),
    }
    let mut seen = graph.per_state([Seen::No; 2]);
    seen[0][0] = Seen::Start;
    let mut queue = VecDeque::from([(0, false)]);
    while let Some((from, others)) = queue.pop_front() {
        for edge in graph.out(from) {
            let alone = admits(model, property, edge.call);
            let next = !alone || (others && !holds[from]);
            if alone && !next && holds[edge.to] && !holds[from] {
                let mut path = vec![*edge];
                let mut here = (from, others);
                while let Seen::From(state, others, edge) = seen[here.0][usize::from(here.1)] {
                    path.push(edge);
                    here = (state, others);
                }
                path.reverse();
                return Some(path);
            }
            let to = &mut seen[edge.to][usize::from(next)];
            if matches!(to, Seen::No) {
                *to = Seen::From(from, others, *edge);
                queue.push_back((edge.to, next));
            }
        }
    }
    None
}

/// The states that can reach a seed through `allowed` states.
fn backward(
    seeds: &PerState<bool>,
    predecessors: &PerState<Vec<u32>>,
    allowed: impl Fn(u32) -> bool,
) -> PerState<bool> {
    let mut marked = seeds.clone();
    let mut queue: VecDeque<u32> = seeds
        .iter()
        .filter(|(_, seed)| **seed)
        .map(|(state, _)| state)
        .collect();
    while let Some(state) = queue.pop_front() {
        for previous in &predecessors[state] {
            if allowed(*previous) && marked.mark(*previous) {
                queue.push_back(*previous);
            }
        }
    }
    marked
}

fn liveness(
    model: &Model,
    graph: &Graph,
    property: &CompiledProperty,
    predecessors: &PerState<Vec<u32>>,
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
    /// The states that must be followed by a goal state.
    starts: PerState<bool>,
    /// The states where the goal does not hold.
    region: PerState<bool>,
}

impl Liveness {
    fn evaluate(model: &Model, graph: &Graph, property: &CompiledProperty) -> Result<Option<Self>> {
        let goal = evaluate(model, graph, &property.condition)?;
        let region = goal.iter().map(|(_, goal)| !goal).collect();
        let starts = match &property.premise {
            Some(premise) => evaluate(model, graph, premise)?,
            None => graph.numbers().map(|state| state == 0).collect(),
        };
        Ok(starts.find(|start| *start).map(|_| Self { starts, region }))
    }

    fn failure(
        &self,
        graph: &Graph,
        predecessors: &PerState<Vec<u32>>,
        fair: &[Promise],
    ) -> Option<BadRun> {
        let Self { starts, region } = self;
        let component_of = fair_components(graph, fair, region);
        let doomed: PerState<bool> = graph
            .numbers()
            .map(|state| {
                component_of[state] != UNVISITED || region[state] && graph.out(state).is_empty()
            })
            .collect();
        let can_fail = backward(&doomed, predecessors, |state| region[state]);
        let start = graph
            .numbers()
            .find(|state| starts[*state] && can_fail[*state])?;
        let mut path = graph.path_to(start);
        let to_doom = route(
            graph,
            start,
            |state| region[state],
            |state| doomed[state],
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
        let loop_from = path.len();
        path.extend(fair_cycle(graph, fair, &component_of, end));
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
    expand_promises(model, |i| model.actions[i].fairness, |_| true)
}

fn expand_promises(
    model: &Model,
    per_call: impl Fn(usize) -> Fairness,
    include_actor: impl Fn(usize) -> bool,
) -> Vec<Promise> {
    let action = |call: u32| model.calls[at(call)].action;
    let calls = 0..index32(model.calls.len());
    let mut promises: Vec<Promise> = calls
        .clone()
        .filter_map(|call| {
            let kind = per_call(action(call));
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
            .filter(|call| actions[action(*call)])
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
fn fair_components(graph: &Graph, fair: &[Promise], region: &PerState<bool>) -> PerState<u32> {
    let mut alive = region.clone();
    loop {
        let component_of = components(graph, &alive);
        let mut members: HashMap<u32, Vec<u32>> = HashMap::new();
        for (state, component) in component_of.iter() {
            if *component != UNVISITED {
                members.entry(*component).or_default().push(state);
            }
        }
        let mut changed = false;
        for (component, states) in &members {
            let usage = &usage(graph, fair, &component_of, *component, states);
            let starved = |kind: Fairness, everywhere: bool| {
                fair.iter().enumerate().filter(move |(index, promise)| {
                    let enabled = usage.enabled[*index];
                    promise.kind == kind
                        && enabled > 0
                        && (!everywhere || enabled == states.len())
                        && usage.taken[*index].is_none()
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
                alive[state] = false;
                changed = true;
            }
        }
        if !changed {
            return component_of;
        }
    }
}

fn components(graph: &Graph, region: &PerState<bool>) -> PerState<u32> {
    let mut order = graph.per_state(UNVISITED);
    let mut low = graph.per_state(UNVISITED);
    let mut component = graph.per_state(UNVISITED);
    let mut on_stack = graph.per_state(false);
    let mut stack: Vec<u32> = Vec::new();
    let mut work: Vec<(u32, usize)> = Vec::new();
    let mut next_order: u32 = 0;
    let mut next_component: u32 = 0;

    for root in graph.numbers() {
        if !region[root] || order[root] != UNVISITED {
            continue;
        }
        work.push((root, 0));
        while let Some((state, position)) = work.last_mut() {
            let state = *state;
            if *position == 0 {
                order[state] = next_order;
                low[state] = next_order;
                next_order += 1;
                stack.push(state);
                on_stack[state] = true;
            }
            if let Some(edge) = graph.out(state).get(*position) {
                *position += 1;
                if !region[edge.to] {
                    continue;
                }
                if order[edge.to] == UNVISITED {
                    work.push((edge.to, 0));
                } else if on_stack[edge.to] {
                    low[state] = low[state].min(order[edge.to]);
                }
                continue;
            }
            work.pop();
            if let Some((parent, _)) = work.last() {
                low[*parent] = low[*parent].min(low[state]);
            }
            if order[state] == low[state] {
                while let Some(member) = stack.pop() {
                    on_stack[member] = false;
                    component[member] = next_component;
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
    component_of: &PerState<u32>,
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
            let internal = component_of[edge.to] == component;
            usage.internal_edges += usize::from(internal);
            for (index, promise) in fair.iter().enumerate() {
                if !promise.covers(edge.call) {
                    continue;
                }
                enabled[index] = true;
                if internal {
                    usage.taken[index].get_or_insert((*state, *edge));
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
        .map(|index| graph.edges[index])
        .collect()
}

fn fair_cycle(
    graph: &Graph,
    fair: &[Promise],
    component_of: &PerState<u32>,
    entry: u32,
) -> Vec<Edge> {
    let component = component_of[entry];
    let inside = |state: u32| component_of[state] == component;
    let states: Vec<u32> = graph.numbers().filter(|state| inside(*state)).collect();
    let usage = usage(graph, fair, component_of, component, &states);
    let mut cycle: Vec<Edge> = Vec::new();
    let mut current = entry;
    for (index, promise) in fair.iter().enumerate() {
        let enabled = usage.enabled[index];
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
            let Some((from, edge)) = usage.taken[index] else {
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
            parents: PerState::filled(states, None),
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
            let region: PerState<bool> = (0..states).map(|_| rng.below(4) != 0).collect();

            let mut expected = vec![false; states];
            for mask in 1u32..(1 << states) {
                let subset: Vec<bool> = (0..states).map(|state| mask & (1 << state) != 0).collect();
                if subset
                    .iter()
                    .zip(region.iter())
                    .any(|(member, (_, allowed))| *member && !allowed)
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
            let actual: Vec<bool> = component_of.iter().map(|(_, c)| *c != UNVISITED).collect();
            assert_eq!(actual, expected, "fairness {fair:?}, region {region:?}");

            for (state, member) in actual.iter().enumerate() {
                if !member {
                    continue;
                }
                let entry = index32(state);
                let cycle = fair_cycle(&graph, &fair, &component_of, entry);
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

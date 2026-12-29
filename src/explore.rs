use crate::model::{Fault, Model, at, index32};
use crate::per_state::PerState;
use crate::symmetry::Symmetry;
use crate::{Error, ErrorKind, Result, Trace, TraceStep};
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::Arc;

/// About 2 GiB for each of the two copies of the reachable states.
const MAX_STORED_VALUES: usize = 256_000_000;

pub(crate) const MAX_TRANSITIONS: usize = 20_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    pub call: u32,
    pub to: u32,
}

/// The step that first reached a state: `call`, taken in `from`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Parent {
    pub(crate) from: u32,
    pub(crate) call: u32,
}

/// The reachable states, numbered from 0, the initial state, in the order
/// a breadth-first search finds them.
#[derive(Debug, Clone)]
pub struct Graph {
    pub(crate) states: PerState<Box<[i64]>>,
    /// `None` for the initial state only.
    pub(crate) parents: PerState<Option<Parent>>,
    /// Every state's outgoing edges, one state after another.
    pub(crate) edges: Vec<Edge>,
    /// Where each state's edges start, then where the last state's end.
    pub(crate) first_edge: Vec<usize>,
    pub(crate) index: HashMap<Box<[i64]>, u32>,
    /// The relabelings that made states representatives, when reduced.
    pub(crate) symmetry: Option<Arc<Symmetry>>,
}

impl Graph {
    #[must_use]
    pub fn state_count(&self) -> usize {
        self.states.len()
    }

    #[must_use]
    pub fn transition_count(&self) -> usize {
        self.edges.len()
    }

    /// The steps the state allows, sorted by call.
    ///
    /// # Panics
    ///
    /// If the graph has no such state.
    #[must_use]
    pub fn out(&self, state: u32) -> &[Edge] {
        &self.edges[self.edges_from(state)]
    }

    /// Where the state's outgoing edges are among [`Self::edges`].
    pub(crate) fn edges_from(&self, state: u32) -> Range<usize> {
        let state = at(state);
        self.first_edge[state]..self.first_edge[state + 1]
    }

    /// The number of every state.
    pub(crate) fn numbers(&self) -> Range<u32> {
        0..index32(self.states.len())
    }

    /// A table holding `value` for every state.
    pub(crate) fn per_state<T: Clone>(&self, value: T) -> PerState<T> {
        PerState::filled(self.states.len(), value)
    }

    /// The shortest run from `from` to a state where `accept` holds, through
    /// states where `inside` holds, as indices into the graph's edges. Empty
    /// when no such run exists, or when `from` already qualifies and
    /// `must_move` is false. An edge may lead back into `from` (closing a
    /// cycle), but the search never continues from there.
    pub(crate) fn shortest_path(
        &self,
        from: u32,
        inside: impl Fn(u32) -> bool,
        accept: impl Fn(u32) -> bool,
        must_move: bool,
    ) -> Vec<usize> {
        if !must_move && accept(from) {
            return Vec::new();
        }
        let mut parents: HashMap<u32, (u32, usize)> = HashMap::new();
        let mut queue = VecDeque::from([from]);
        let mut found = None;
        'search: while let Some(state) = queue.pop_front() {
            for index in self.edges_from(state) {
                let edge = self.edges[index];
                if !inside(edge.to) || parents.contains_key(&edge.to) {
                    continue;
                }
                parents.insert(edge.to, (state, index));
                if accept(edge.to) {
                    found = Some(edge.to);
                    break 'search;
                }
                if edge.to != from {
                    queue.push_back(edge.to);
                }
            }
        }
        let mut path = Vec::new();
        let mut current = found;
        while let Some(state) = current {
            let Some(&(previous, edge)) = parents.get(&state) else {
                break;
            };
            path.push(edge);
            current = Some(previous).filter(|previous| *previous != from);
        }
        path.reverse();
        path
    }

    /// Whether states are representatives under symmetry, not every state.
    #[must_use]
    pub fn reduced(&self) -> bool {
        self.symmetry.is_some()
    }

    /// How many relabelings exploration used; zero without reduction.
    #[must_use]
    pub fn relabelings(&self) -> usize {
        self.symmetry.as_ref().map_or(0, |s| s.relabeling_count())
    }

    /// Where `call` leads from the state, or `None` when it is refused.
    ///
    /// # Panics
    ///
    /// If the graph has no such state.
    #[must_use]
    pub fn target(&self, state: u32, call: u32) -> Option<u32> {
        let edges = self.out(state);
        edges
            .binary_search_by_key(&call, |edge| edge.call)
            .ok()
            .map(|index| edges[index].to)
    }

    pub(crate) fn state(&self, state: u32) -> &[i64] {
        &self.states[state]
    }

    pub(crate) fn path_to(&self, state: u32) -> Vec<Edge> {
        path_to(&self.parents, state)
    }

    pub(crate) fn trace(
        &self,
        model: &Model,
        path: &[Edge],
        loop_from: Option<usize>,
    ) -> Counterexample {
        trace(model, self, path, loop_from)
    }

    /// The representative of a state the model reached.
    pub(crate) fn canonical(&self, state: Box<[i64]>) -> Box<[i64]> {
        match &self.symmetry {
            Some(symmetry) => symmetry.canonical(state),
            None => state,
        }
    }

    pub(crate) fn trace_to(&self, model: &Model, state: u32) -> Counterexample {
        self.trace(model, &self.path_to(state), None)
    }

    pub(crate) fn predecessors(&self) -> PerState<Vec<u32>> {
        self.predecessors_through(|_| true)
    }

    /// Each state's predecessors along the edges whose call `admits`.
    pub(crate) fn predecessors_through(&self, admits: impl Fn(u32) -> bool) -> PerState<Vec<u32>> {
        let mut predecessors = self.per_state(Vec::new());
        for from in self.numbers() {
            for edge in self.out(from).iter().filter(|edge| admits(edge.call)) {
                predecessors[edge.to].push(from);
            }
        }
        predecessors
    }
}

fn path_to(parents: &PerState<Option<Parent>>, state: u32) -> Vec<Edge> {
    let mut path = Vec::new();
    let mut current = state;
    while let Some(Parent { from, call }) = parents[current] {
        path.push(Edge { call, to: current });
        current = from;
    }
    path.reverse();
    path
}

/// A trace to report, and whether it is a real run of the specification.
/// Under symmetry a path through representatives is a run only once lifted;
/// a path that does not lift means the reduction was unsound for this model.
pub(crate) struct Counterexample {
    pub(crate) trace: Trace,
    pub(crate) lifted: bool,
}

fn trace(model: &Model, graph: &Graph, path: &[Edge], loop_from: Option<usize>) -> Counterexample {
    let Some(symmetry) = &graph.symmetry else {
        return Counterexample {
            trace: representative_trace(model, graph, path, loop_from),
            lifted: true,
        };
    };
    match symmetry.lift(model, &graph.states, path, loop_from) {
        Some((trace, _)) => Counterexample {
            trace,
            lifted: true,
        },
        None => Counterexample {
            trace: representative_trace(model, graph, path, loop_from),
            lifted: false,
        },
    }
}

fn representative_trace(
    model: &Model,
    graph: &Graph,
    path: &[Edge],
    loop_from: Option<usize>,
) -> Trace {
    let decode = |state: u32| model.decode(graph.state(state));
    Trace {
        initial: decode(0),
        steps: path
            .iter()
            .map(|edge| TraceStep {
                call: model.call_text(edge.call),
                state: decode(edge.to),
            })
            .collect(),
        loop_from,
    }
}

struct Explorer<'a> {
    model: &'a Model,
    graph: Graph,
    locals: Vec<i64>,
}

impl Explorer<'_> {
    fn fail(&self, kind: ErrorKind, line: usize, message: String, state: u32) -> Error {
        Error::of(kind, Some(line).filter(|line| *line > 0), message)
            .with_counterexample(self.graph.trace_to(self.model, state))
    }

    /// A model fault while taking `call` from `state`. Under symmetry the
    /// fault is replayed on the concrete state the lifted trace reaches, so
    /// the message names the same values as the trace. If that replay does
    /// not reproduce it, the report stays on representatives throughout.
    fn call_fault(&self, call: u32, fault: Fault, state: u32) -> Error {
        let model = self.model;
        if let Some(symmetry) = &self.graph.symmetry {
            let path = self.graph.path_to(state);
            return symmetry
                .lift_fault(model, &self.graph.states, &path, call)
                .unwrap_or_else(|| {
                    let message = format!("{}: {}", model.call_text(call), fault.message);
                    Error::of(
                        ErrorKind::Model,
                        Some(fault.line).filter(|l| *l > 0),
                        message,
                    )
                    .with_counterexample(Counterexample {
                        trace: representative_trace(model, &self.graph, &path, None),
                        lifted: false,
                    })
                });
        }
        let message = format!("{}: {}", model.call_text(call), fault.message);
        self.fail(ErrorKind::Model, fault.line, message, state)
    }

    fn fault(&self, fault: Fault, state: u32) -> Error {
        self.fail(ErrorKind::Model, fault.line, fault.message, state)
    }

    fn check_safety(&mut self, state: u32) -> Result<()> {
        let model = self.model;
        for property in &model.properties {
            let Some(wanted) = property.invariant() else {
                continue;
            };
            let values = self.graph.state(state);
            let holds = model
                .holds(&property.condition, values, &mut self.locals)
                .map_err(|fault| self.fault(fault, state))?;
            if holds != wanted {
                return Err(self.fail(
                    ErrorKind::Violation,
                    property.line,
                    format!("'{}' is violated", property.text),
                    state,
                ));
            }
        }
        Ok(())
    }

    fn add(&mut self, values: Box<[i64]>, parent: Option<Parent>) -> Result<u32> {
        if let Some(existing) = self.graph.index.get(&values) {
            return Ok(*existing);
        }
        if self.graph.states.len() >= self.model.state_limit {
            return Err(Error::of(
                ErrorKind::Limit,
                None,
                format!(
                    "more than {} states are reachable; tighten the ranges or raise the limit with 'explore at most N states'",
                    self.model.state_limit
                ),
            ));
        }
        // The state limit counts states, and a state may be thousands of
        // values wide. Each is held twice, here and as its own index key.
        if self.graph.states.len().saturating_mul(values.len()) >= MAX_STORED_VALUES {
            return Err(Error::of(
                ErrorKind::Limit,
                None,
                format!(
                    "the reachable states hold more than {MAX_STORED_VALUES} values in all \
                     ({} states of {} values each); narrow the state or its ranges",
                    self.graph.states.len(),
                    values.len()
                ),
            ));
        }
        let id = index32(self.graph.states.len());
        self.graph.index.insert(values.clone(), id);
        self.graph.states.push(values);
        self.graph.parents.push(parent);
        self.check_safety(id)?;
        Ok(id)
    }
}

/// Explores every reachable state, or with `symmetry` one representative of
/// each class of states the model's interchangeable types make equivalent.
pub(crate) fn explore(model: &Model, symmetry: Option<Arc<Symmetry>>) -> Result<Graph> {
    let mut explorer = Explorer {
        model,
        graph: Graph {
            states: PerState::new(),
            parents: PerState::new(),
            edges: Vec::new(),
            first_edge: Vec::new(),
            index: HashMap::new(),
            symmetry,
        },
        locals: model.new_locals(),
    };
    explorer.add(model.initial.clone(), None)?;
    let calls = index32(model.calls.len());
    let mut from = 0;
    while at(from) < explorer.graph.states.len() {
        explorer.graph.first_edge.push(explorer.graph.edges.len());
        let current = explorer.graph.states[from].clone();
        for call in 0..calls {
            let next = match model.step(call, &current, &mut explorer.locals) {
                Ok(Some(next)) => next,
                Ok(None) => continue,
                Err(fault) => return Err(explorer.call_fault(call, fault, from)),
            };
            if explorer.graph.edges.len() >= MAX_TRANSITIONS {
                return Err(Error::of(
                    ErrorKind::Limit,
                    None,
                    format!("more than {MAX_TRANSITIONS} transitions are reachable"),
                ));
            }
            let next = explorer.graph.canonical(next);
            let to = explorer.add(next, Some(Parent { from, call }))?;
            explorer.graph.edges.push(Edge { call, to });
        }
        from += 1;
    }
    explorer.graph.first_edge.push(explorer.graph.edges.len());
    Ok(explorer.graph)
}

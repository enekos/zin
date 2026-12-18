//! Counterfactual fairness checks on the same full reachable graph.
//! One bit names a source clause, even if it expands into many promises.
use super::{Liveness, Promise, expand_promises, promises};
use crate::ast::{Fairness, PropertyKind};
use crate::{Edge, Error, ErrorKind, Graph, Model, Result, Spec, Trace, Verification};

#[derive(Clone, Copy)]
pub(crate) enum Scope {
    Action(usize),
    Actor(usize),
}

pub(crate) struct Clause {
    pub name: String,
    pub line: usize,
    pub kind: Fairness,
    pub scope: Scope,
}

pub(crate) struct Catalog {
    pub explicit: Vec<Clause>,
    pub implicit: Vec<Clause>,
}

impl Catalog {
    fn new(spec: &Spec, model: &Model) -> Result<Self> {
        let mut explicit = Vec::new();
        let mut implicit = Vec::new();
        for source in &spec.action_promises {
            let action = model
                .actions
                .iter()
                .position(|a| a.name == source.name)
                .ok_or_else(|| Error::at(source.line, "missing action for fairness clause"))?;
            let clause = Clause {
                name: source.name.clone(),
                kind: source.kind,
                line: source.line,
                scope: Scope::Action(action),
            };
            if source.implicit {
                implicit.push(clause);
            } else {
                explicit.push(clause);
            }
        }
        for (i, actor) in spec.actor_fairness.iter().enumerate() {
            explicit.push(Clause {
                name: actor.actor.clone(),
                line: actor.line,
                kind: actor.fairness,
                scope: Scope::Actor(i),
            });
        }
        explicit.sort_by_key(|clause| clause.line);
        if explicit.len() > 62 {
            return Err(Error::of(
                ErrorKind::Limit,
                None,
                "fairness audit supports at most 62 explicit clauses",
            ));
        }
        let catalog = Self { explicit, implicit };
        // Refuse to audit an expansion we cannot reconstruct from source.
        if catalog.expand(model, catalog.full()) != promises(model) {
            return Err(Error::new(
                "unsupported fairness expansion: source clauses do not reproduce the model's promises",
            ));
        }
        Ok(catalog)
    }

    pub fn full(&self) -> u64 {
        (1u64 << self.explicit.len()) - 1
    }

    pub fn indices(&self, mask: u64) -> impl Iterator<Item = usize> {
        (0..self.explicit.len()).filter(move |i| mask & (1 << i) != 0)
    }

    fn expand(&self, model: &Model, mask: u64) -> Vec<Promise> {
        let mut actions = vec![Fairness::Unfair; model.actions.len()];
        let mut actors = vec![false; model.actor_fairness.len()];
        let kept = self
            .explicit
            .iter()
            .enumerate()
            .filter_map(|(i, clause)| (mask & (1 << i) != 0).then_some(clause));
        for clause in self.implicit.iter().chain(kept) {
            match clause.scope {
                // A shared action takes the strongest remaining declaration.
                Scope::Action(i) => actions[i] = actions[i].max(clause.kind),
                Scope::Actor(i) => actors[i] = true,
            }
        }
        expand_promises(model, |i| actions[i], |i| actors[i])
    }

    /// The full set was checked by verify(). Try none, then each single
    /// omission, then remaining masks lazily, without allocating a power set.
    fn subsets(&self) -> impl Iterator<Item = u64> {
        let full = self.full();
        let omissions = self.indices(full).map(move |i| full ^ (1 << i));
        (full != 0)
            .then_some(0)
            .into_iter()
            .chain(omissions.filter(|m| *m != 0))
            .chain((1..full).filter(move |m| (full ^ m).count_ones() != 1))
    }
}

pub(crate) struct Trial {
    pub kept: u64,
    pub regression: Option<Trace>,
}

pub(crate) struct Progress {
    pub trials: Vec<Trial>,
    pub required: u64,
    pub untested_omissions: u64,
    pub minimal: Vec<u64>,
    pub complete: bool,
}

impl Progress {
    fn summarize(full: u64, trials: Vec<Trial>) -> Self {
        let complete = trials.len() as u64 == full;
        let mut required = 0;
        let mut untested_omissions = full;
        for trial in &trials {
            let omitted = full ^ trial.kept;
            if omitted.is_power_of_two() {
                untested_omissions &= !omitted;
                if trial.regression.is_some() {
                    required |= omitted;
                }
            }
        }
        // Only publish minima after exhausting every proper subset.
        let mut minimal = Vec::new();
        if complete {
            let mut passing: Vec<_> = trials
                .iter()
                .filter(|t| t.regression.is_none())
                .map(|t| t.kept)
                .chain([full])
                .collect();
            passing.sort_unstable();
            for mask in passing {
                if !minimal.iter().any(|smaller| mask & smaller == *smaller) {
                    minimal.push(mask);
                }
            }
        }
        Self {
            trials,
            required,
            untested_omissions,
            minimal,
            complete,
        }
    }
}

pub(crate) enum Finding {
    Safety,
    Reachability,
    Vacuous,
    Progress(Progress),
}

pub(crate) struct Report {
    pub catalog: Catalog,
    /// Aligned with Verification::properties. Known violations stay separate.
    pub findings: Vec<Finding>,
}

impl Report {
    pub fn complete(&self) -> bool {
        !self
            .findings
            .iter()
            .any(|f| matches!(f, Finding::Progress(p) if !p.complete))
    }
}

pub(crate) fn audit(spec: &Spec, verified: &Verification, budget: usize) -> Result<Report> {
    let model = &verified.model;
    let graph = &verified.graph;
    let catalog = Catalog::new(spec, model)?;
    let mut findings = Vec::new();
    let mut predecessors = None;
    let mut remaining_steps = 100_000usize;
    for property in model.properties.iter().filter(|p| !p.known) {
        let finding = match property.kind {
            PropertyKind::Sometimes | PropertyKind::AlwaysPossible => Finding::Reachability,
            PropertyKind::Always
            | PropertyKind::Never
            | PropertyKind::Cause
            | PropertyKind::Take => Finding::Safety,
            PropertyKind::Eventually | PropertyKind::LeadsTo => {
                let Some(obligation) = Liveness::evaluate(model, graph, property)? else {
                    findings.push(Finding::Vacuous);
                    continue;
                };
                let predecessors = predecessors.get_or_insert_with(|| graph.predecessors());
                let mut trials = Vec::new();
                for kept in catalog.subsets().take(budget) {
                    let fair = catalog.expand(model, kept);
                    let regression = if let Some(run) =
                        obligation.failure(graph, predecessors, &fair)
                    {
                        // Dropping fairness can only add infinite paths.
                        if !run
                            .loop_from
                            .is_some_and(|start| valid_loop(graph, &run.path, start, &fair))
                        {
                            return Err(Error::of(
                                ErrorKind::Model,
                                Some(property.line),
                                "could not replay the fairness regression under the remaining promises",
                            ));
                        }
                        remaining_steps = remaining_steps.checked_sub(run.path.len()).ok_or_else(|| {
                            Error::of(
                                ErrorKind::Limit,
                                Some(property.line),
                                "fairness audit exceeds 100000 trace steps, try a smaller --max-subsets",
                            )
                        })?;
                        Some(graph.trace(model, &run.path, run.loop_from).trace)
                    } else {
                        None
                    };
                    trials.push(Trial { kept, regression });
                }
                Finding::Progress(Progress::summarize(catalog.full(), trials))
            }
        };
        findings.push(finding);
    }
    Ok(Report { catalog, findings })
}

/// Validate the actual walk, independently of SCC membership and the cycle
/// builder. A promise enabled only in the finite prefix cannot affect the loop.
fn valid_loop(graph: &Graph, path: &[Edge], loop_from: usize, fair: &[Promise]) -> bool {
    let Some(cycle) = path.get(loop_from..).filter(|edges| !edges.is_empty()) else {
        return false;
    };
    let mut state = 0;
    let mut entry = 0;
    for (i, edge) in path.iter().enumerate() {
        if i == loop_from {
            entry = state;
        }
        if !graph.out(state).contains(edge) {
            return false;
        }
        state = edge.to;
    }
    state == entry
        && fair.iter().all(|promise| {
            let enabled = |edge: &Edge| promise.enabled_at(graph, edge.to);
            cycle.iter().any(|e| promise.covers(e.call))
                || match promise.kind {
                    Fairness::Weak => !cycle.iter().all(enabled),
                    Fairness::Strong => !cycle.iter().any(enabled),
                    Fairness::Unfair => true,
                }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replay_rejects_bad_edges_open_loops_and_starvation() {
        let model = crate::parse(
            r#"system "Loop"
state
  odd: boolean initially false
action tick
  odd becomes not odd
action answer
  only when odd
  odd becomes false
"#,
        )
        .unwrap();
        let v = crate::verify(&model).unwrap();
        let tick = Edge { call: 0, to: 1 };
        let back = Edge { call: 0, to: 0 };
        let answer = Edge { call: 1, to: 0 };
        let fair = |path: &[Edge], kind| {
            valid_loop(
                &v.graph,
                path,
                0,
                &[Promise {
                    kind,
                    calls: vec![1],
                }],
            )
        };
        assert!(!fair(&[back], Fairness::Weak));
        assert!(!fair(&[tick], Fairness::Weak));
        assert!(fair(&[tick, back], Fairness::Weak));
        assert!(!fair(&[tick, back], Fairness::Strong));
        assert!(fair(&[tick, answer], Fairness::Strong));
    }
}

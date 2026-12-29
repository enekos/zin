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
}

/// Why a comparison stopped before every subset was decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    Trials,
    SearchSpace,
    TraceSteps,
}

pub(crate) struct Trial {
    pub kept: u64,
    pub regression: Option<Trace>,
}

pub(crate) struct Progress {
    /// The subsets actually checked, in the order they were tried.
    pub trials: Vec<Trial>,
    pub required: u64,
    /// Single omissions that were neither tried nor decided by another trial.
    pub untested_omissions: u64,
    /// Every inclusion-minimal sufficient set. Empty unless complete.
    pub minimal: Vec<u64>,
    pub stopped: Option<Stop>,
}

impl Progress {
    pub fn complete(&self) -> bool {
        self.stopped.is_none()
    }

    /// Failing trials that no other failing trial explains with fewer
    /// removals. In a complete comparison these are exactly the minimal sets
    /// of clauses whose removal breaks the property.
    pub fn smallest_regressions(&self) -> impl Iterator<Item = &Trial> {
        let failed = |t: &&Trial| t.regression.is_some();
        self.trials.iter().filter(failed).filter(move |trial| {
            !self
                .trials
                .iter()
                .filter(failed)
                .any(|other| other.kept != trial.kept && other.kept & trial.kept == trial.kept)
        })
    }
}

enum Attempt {
    Holds,
    Fails(Trace),
    /// The regression is real, but its trace no longer fits the step budget.
    TooLong,
}

/// Steps spent per property looking for a subset the trials leave open.
const MAX_SEED_STEPS: usize = 1 << 18;

/// What the trials have settled: every superset of a `minimal` set holds and
/// every subset of a `maximal` set fails.
#[derive(Default)]
struct Border {
    /// Sufficient sets that fail once any clause is dropped.
    minimal: Vec<u64>,
    /// Failing sets that hold once any further clause is kept.
    maximal: Vec<u64>,
}

enum Seed {
    Open(u64),
    Settled,
    OutOfSteps,
}

impl Border {
    fn holds(&self, kept: u64) -> bool {
        self.minimal.iter().any(|set| kept & set == *set)
    }

    fn fails(&self, kept: u64) -> bool {
        self.maximal.iter().any(|set| kept & set == kept)
    }

    /// A subset neither list decides, or proof that none is left. Clauses are
    /// decided lowest first. A branch is cut once the kept clauses contain a
    /// minimal set, or once nothing it can still keep lies outside some
    /// maximal set.
    fn open(&self, full: u64, steps: &mut usize) -> Seed {
        let mut stack = vec![(0u64, full)];
        while let Some((kept, undecided)) = stack.pop() {
            let Some(left) = steps.checked_sub(1) else {
                return Seed::OutOfSteps;
            };
            *steps = left;
            if self.holds(kept) || self.fails(kept | undecided) {
                continue;
            }
            if undecided == 0 {
                return Seed::Open(kept);
            }
            let bit = undecided & undecided.wrapping_neg();
            // Smaller sets first: they fail more often, and a failing set
            // grows into a maximal one that settles all its subsets.
            stack.push((kept | bit, undecided ^ bit));
            stack.push((kept, undecided ^ bit));
        }
        Seed::Settled
    }
}

/// Fairness is monotone: keeping more clauses only removes infinite paths, so
/// a superset of a sufficient set is sufficient and a subset of a failing set
/// fails. The search tries the empty set and each single omission, then picks
/// any subset the trials so far leave open. A sufficient one is shrunk clause
/// by clause to a minimal set, a failing one is grown to a maximal failing
/// set, and either result settles a whole cone of subsets. The trials thus
/// follow the border between passing and failing instead of the power set,
/// and a finished search has decided all `2^count` subsets.
struct Search {
    full: u64,
    budget: usize,
    seed_steps: usize,
    trials: Vec<Trial>,
    stopped: Option<Stop>,
}

impl Search {
    /// `None` once the search has stopped.
    fn holds(
        &mut self,
        kept: u64,
        attempt: &mut impl FnMut(u64) -> Result<Attempt>,
    ) -> Result<Option<bool>> {
        if kept == self.full {
            // verify() checked the baseline.
            return Ok(Some(true));
        }
        if let Some(trial) = self.trials.iter().find(|t| t.kept == kept) {
            return Ok(Some(trial.regression.is_none()));
        }
        if self.trials.len() >= self.budget {
            self.stopped = Some(Stop::Trials);
            return Ok(None);
        }
        let regression = match attempt(kept)? {
            Attempt::Holds => None,
            Attempt::Fails(trace) => Some(trace),
            Attempt::TooLong => {
                self.stopped = Some(Stop::TraceSteps);
                return Ok(None);
            }
        };
        let holds = regression.is_none();
        self.trials.push(Trial { kept, regression });
        Ok(Some(holds))
    }

    /// The minimal sufficient sets, or `None` once the search has stopped.
    fn minimal(
        &mut self,
        attempt: &mut impl FnMut(u64) -> Result<Attempt>,
    ) -> Result<Option<Vec<u64>>> {
        let full = self.full;
        let Some(without_any) = self.holds(0, attempt)? else {
            return Ok(None);
        };
        if without_any {
            return Ok(Some(vec![0]));
        }
        let mut border = Border::default();
        for bit in bits(full) {
            match self.holds(full ^ bit, attempt)? {
                None => return Ok(None),
                Some(false) => border.maximal.push(full ^ bit),
                Some(true) => {}
            }
        }
        loop {
            let seed = match border.open(full, &mut self.seed_steps) {
                Seed::Open(seed) => seed,
                Seed::Settled => break,
                Seed::OutOfSteps => {
                    self.stopped = Some(Stop::SearchSpace);
                    return Ok(None);
                }
            };
            let Some(sufficient) = self.holds(seed, attempt)? else {
                return Ok(None);
            };
            let mut set = seed;
            // One pass suffices either way: a clause that could not be
            // dropped (or added) then cannot be dropped (or added) later.
            let candidates = if sufficient { seed } else { full ^ seed };
            for bit in bits(candidates) {
                let next = set ^ bit;
                let settled = if sufficient {
                    border.fails(next)
                } else {
                    border.holds(next)
                };
                if settled {
                    continue;
                }
                match self.holds(next, attempt)? {
                    None => return Ok(None),
                    Some(holds) if holds == sufficient => set = next,
                    Some(_) => {}
                }
            }
            if sufficient {
                border.minimal.push(set);
            } else {
                border.maximal.push(set);
            }
        }
        border
            .minimal
            .sort_unstable_by_key(|set| (set.count_ones(), *set));
        Ok(Some(border.minimal))
    }
}

fn search(
    count: usize,
    budget: usize,
    mut attempt: impl FnMut(u64) -> Result<Attempt>,
) -> Result<Progress> {
    let full = low_bits(count);
    let mut search = Search {
        full,
        budget,
        seed_steps: MAX_SEED_STEPS,
        trials: Vec::new(),
        stopped: None,
    };
    let minimal = search.minimal(&mut attempt)?;
    let Search {
        trials, stopped, ..
    } = search;
    let mut required = 0;
    let mut untested_omissions = if minimal.is_some() { 0 } else { full };
    for trial in &trials {
        let omitted = full ^ trial.kept;
        if omitted.is_power_of_two() {
            untested_omissions &= !omitted;
            if trial.regression.is_some() {
                required |= omitted;
            }
        }
    }
    Ok(Progress {
        trials,
        required,
        untested_omissions,
        minimal: minimal.unwrap_or_default(),
        stopped,
    })
}

fn low_bits(count: usize) -> u64 {
    if count >= 64 {
        u64::MAX
    } else {
        (1u64 << count) - 1
    }
}

/// The set bits of `mask` as single-bit masks, lowest first.
fn bits(mask: u64) -> impl Iterator<Item = u64> {
    let mut rest = mask;
    std::iter::from_fn(move || {
        let bit = rest & rest.wrapping_neg();
        rest ^= bit;
        (bit != 0).then_some(bit)
    })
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
            .any(|f| matches!(f, Finding::Progress(p) if !p.complete()))
    }
}

/// Trace steps kept across the whole report.
pub(crate) const MAX_TRACE_STEPS: usize = 100_000;

pub(crate) fn audit(spec: &Spec, verified: &Verification, budget: usize) -> Result<Report> {
    let model = &verified.model;
    let graph = &verified.graph;
    if verified.reduced {
        return Err(Error::of(
            ErrorKind::Model,
            None,
            "fairness audit needs the full state space, not symmetry representatives",
        ));
    }
    let catalog = Catalog::new(spec, model)?;
    let mut findings = Vec::new();
    let mut predecessors = None;
    let mut remaining_steps = MAX_TRACE_STEPS;
    for property in model.properties.iter().filter(|p| !p.known) {
        let finding = match property.kind {
            PropertyKind::Sometimes | PropertyKind::AlwaysPossible => Finding::Reachability,
            PropertyKind::Always
            | PropertyKind::Never
            | PropertyKind::Cause
            | PropertyKind::Take
            | PropertyKind::Step => Finding::Safety,
            PropertyKind::Eventually | PropertyKind::LeadsTo => {
                match Liveness::evaluate(model, graph, property)? {
                    None => Finding::Vacuous,
                    Some(obligation) => {
                        let predecessors = predecessors.get_or_insert_with(|| graph.predecessors());
                        let unsound = |what: &str| {
                            Error::of(
                                ErrorKind::Model,
                                Some(property.line),
                                format!("fairness audit is inconsistent: {what}"),
                            )
                        };
                        // The audit and verify() must agree on the baseline.
                        if obligation
                            .failure(graph, predecessors, &catalog.expand(model, catalog.full()))
                            .is_some()
                        {
                            return Err(unsound("the verified baseline fails when rechecked"));
                        }
                        Finding::Progress(search(catalog.explicit.len(), budget, |kept| {
                            let fair = catalog.expand(model, kept);
                            let Some(run) = obligation.failure(graph, predecessors, &fair) else {
                                return Ok(Attempt::Holds);
                            };
                            // Dropping fairness can only add infinite paths, so
                            // a regression is always a loop. Replay it.
                            if !run.loop_from.is_some_and(|start| {
                                valid_loop(graph, &obligation, &run.path, start, &fair)
                            }) {
                                return Err(unsound(
                                    "a regression does not replay under the remaining promises",
                                ));
                            }
                            let Some(left) = remaining_steps.checked_sub(run.path.len()) else {
                                return Ok(Attempt::TooLong);
                            };
                            remaining_steps = left;
                            Ok(Attempt::Fails(
                                graph.trace(model, &run.path, run.loop_from).trace,
                            ))
                        })?)
                    }
                }
            }
        };
        findings.push(finding);
    }
    if findings.len() != verified.properties.len() {
        return Err(Error::of(
            ErrorKind::Model,
            None,
            "fairness audit is inconsistent: findings do not line up with the verified properties",
        ));
    }
    Ok(Report { catalog, findings })
}

/// Validate the actual walk, independently of SCC membership and the cycle
/// builder: every step is an edge of the graph, the loop closes, a trigger
/// state is followed by no goal state for the rest of the run, and the loop
/// honors each remaining promise. A promise enabled only in the finite prefix
/// cannot affect the loop.
fn valid_loop(
    graph: &Graph,
    obligation: &Liveness,
    path: &[Edge],
    loop_from: usize,
    fair: &[Promise],
) -> bool {
    let Some(cycle) = path.get(loop_from..).filter(|edges| !edges.is_empty()) else {
        return false;
    };
    let mut visited = vec![0u32];
    let mut state = 0;
    for edge in path {
        if !graph.out(state).contains(edge) {
            return false;
        }
        state = edge.to;
        visited.push(state);
    }
    let flag = |flags: &[bool], state: &u32| {
        flags
            .get(crate::model::at(*state))
            .copied()
            .unwrap_or(false)
    };
    // The first position after which the goal never holds again.
    let waiting_from = visited
        .iter()
        .rposition(|state| !flag(&obligation.region, state))
        .map_or(0, |goal| goal + 1);
    let triggered = visited
        .get(waiting_from..=loop_from)
        .is_some_and(|states| states.iter().any(|s| flag(&obligation.starts, s)));
    visited.get(loop_from) == Some(&state)
        && triggered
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
    fn replay_rejects_bad_edges_open_loops_starvation_and_runs_that_reach_the_goal() {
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
        let waiting = |starts: [bool; 2], region: [bool; 2]| Liveness {
            starts: starts.to_vec(),
            region: region.to_vec(),
        };
        let anywhere = waiting([true, false], [true, true]);
        let fair = |path: &[Edge], kind| {
            valid_loop(
                &v.graph,
                &anywhere,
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
        // A loop only counts when it starts waiting and never reaches the goal.
        let replays = |obligation: &Liveness, loop_from| {
            valid_loop(
                &v.graph,
                obligation,
                &[tick, back, tick, back],
                loop_from,
                &[],
            )
        };
        assert!(replays(&anywhere, 2));
        assert!(!replays(&waiting([true, false], [true, false]), 2));
        assert!(!replays(&waiting([false, false], [true, true]), 2));
        assert!(replays(&waiting([false, true], [true, true]), 2));
        // The goal held before the trigger, never after it.
        let loop_at_odd = [tick, back, tick];
        let late = waiting([false, true], [false, true]);
        assert!(!valid_loop(&v.graph, &late, &loop_at_odd, 1, &[]));
        let self_loop = crate::parse(
            "system \"Stay\"\nstate\n  on: boolean initially false\naction go\n  on becomes true\n",
        )
        .unwrap();
        let v = crate::verify(&self_loop).unwrap();
        let go = Edge { call: 0, to: 1 };
        assert!(valid_loop(&v.graph, &late, &[go, go], 1, &[]));
        assert!(!valid_loop(&v.graph, &late, &[go, go], 0, &[]));
    }

    fn dummy() -> Trace {
        Trace {
            initial: crate::State::new(),
            steps: Vec::new(),
            loop_from: None,
        }
    }

    /// Runs the search against a monotone oracle given by its minimal sets.
    fn decide(count: usize, budget: usize, sufficient: &[u64]) -> Progress {
        search(count, budget, |kept| {
            Ok(if sufficient.iter().any(|set| kept & set == *set) {
                Attempt::Holds
            } else {
                Attempt::Fails(dummy())
            })
        })
        .unwrap()
    }

    #[test]
    fn search_finds_exactly_the_minimal_sets_of_every_monotone_oracle() {
        // Every antichain over three clauses, then sampled ones over six.
        let antichain = |family: &[u64]| {
            family
                .iter()
                .all(|a| family.iter().all(|b| a == b || a & b != *a))
        };
        let mut families: Vec<(usize, Vec<u64>)> = (0u32..1 << 8)
            .map(|chosen| (0..8).filter(|set| chosen & (1 << set) != 0).collect())
            .filter(|family: &Vec<u64>| antichain(family))
            .map(|family| (3, family))
            .collect();
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..400 {
            let mut family: Vec<u64> = Vec::new();
            for _ in 0..random() % 5 {
                let set = random() % 64;
                if family
                    .iter()
                    .all(|other| set & other != *other && set & other != set)
                {
                    family.push(set);
                }
            }
            families.push((6, family));
        }
        for (count, mut family) in families {
            let full = low_bits(count);
            // The baseline always holds.
            if !family.iter().any(|set| full & set == *set) {
                family.push(full);
            }
            family.sort_unstable();
            let holds = |kept: u64| family.iter().any(|set| kept & set == *set);
            let result = decide(count, usize::MAX, &family);
            assert!(result.complete(), "{family:?}");
            let mut found = result.minimal.clone();
            found.sort_unstable();
            assert_eq!(found, family);
            assert_eq!(result.untested_omissions, 0);
            let required = bits(full).filter(|bit| !holds(full ^ bit)).sum::<u64>();
            assert_eq!(result.required, required, "{family:?}");
            let mut kept: Vec<u64> = result.trials.iter().map(|t| t.kept).collect();
            kept.sort_unstable();
            kept.dedup();
            assert_eq!(kept.len(), result.trials.len(), "a subset was tried twice");
            assert!(!kept.contains(&full));
            for trial in &result.trials {
                assert_eq!(trial.regression.is_none(), holds(trial.kept));
            }
            // The printed regressions are the maximal failing sets.
            let mut smallest: Vec<u64> = result.smallest_regressions().map(|t| t.kept).collect();
            smallest.sort_unstable();
            let maximal_failing: Vec<u64> = (0..=full)
                .filter(|kept| !holds(*kept) && bits(full & !kept).all(|bit| holds(kept | bit)))
                .collect();
            assert_eq!(smallest, maximal_failing, "{family:?}");
        }
    }

    #[test]
    fn search_prunes_instead_of_enumerating_the_power_set() {
        // No fairness needed: one trial settles all 2^40 subsets.
        let free = decide(40, 256, &[0]);
        assert!(free.complete());
        assert_eq!((free.minimal.as_slice(), free.trials.len()), (&[0][..], 1));
        // One required clause among forty: none, forty omissions, the clause.
        let one = decide(40, 256, &[1 << 7]);
        assert!(one.complete());
        assert_eq!(one.minimal, [1 << 7]);
        assert_eq!((one.required, one.trials.len()), (1 << 7, 42));
        // Everything required: the baseline is the only sufficient set.
        let all = decide(40, 256, &[low_bits(40)]);
        assert!(all.complete());
        assert_eq!(all.minimal, [low_bits(40)]);
        assert_eq!(all.trials.len(), 41);
    }

    #[test]
    fn a_stopped_search_withholds_minimal_sets_and_says_why() {
        let short = decide(4, 3, &[0b0011, 0b1100]);
        assert_eq!(short.stopped, Some(Stop::Trials));
        assert!(short.minimal.is_empty());
        assert_eq!(short.trials.len(), 3);
        assert_eq!(short.untested_omissions, 0b1100);
        // Any two of thirty suffice: 435 minimal sets do not fit 256 trials.
        let pairs: Vec<u64> = bits(low_bits(30))
            .flat_map(|a| {
                bits(low_bits(30))
                    .filter(move |b| a < *b)
                    .map(move |b| a | b)
            })
            .collect();
        let wide = decide(30, 256, &pairs);
        assert_eq!(wide.stopped, Some(Stop::Trials));
        assert_eq!(wide.trials.len(), 256);
        assert_eq!((wide.required, wide.untested_omissions), (0, 0));
        let mut calls = 0;
        let long = search(3, 256, |_| {
            calls += 1;
            Ok(if calls == 2 {
                Attempt::TooLong
            } else {
                Attempt::Fails(dummy())
            })
        })
        .unwrap();
        assert_eq!(long.stopped, Some(Stop::TraceSteps));
        assert_eq!(long.trials.len(), 1);
        assert_eq!(long.untested_omissions, 0b111);
        // Sixty alternatives of one clause each among sixty-two.
        let singles: Vec<u64> = bits(low_bits(60)).collect();
        let many = decide(62, 256, &singles);
        assert!(many.complete(), "{:?}", many.stopped);
        assert_eq!(many.minimal, singles);
        // Two alternatives among thirty clauses have four maximal failing sets.
        let wide = decide(30, 256, &[0b11, 0b1100]);
        assert!(wide.complete(), "{:?}", wide.stopped);
        assert_eq!(wide.minimal, [0b11, 0b1100]);
        // Looking for an open subset is bounded too.
        let mut search = Search {
            full: low_bits(30),
            budget: 256,
            seed_steps: 40,
            trials: Vec::new(),
            stopped: None,
        };
        let sufficient = |kept: u64| kept & 0b11 == 0b11 || kept & 0b1100 == 0b1100;
        let found = search
            .minimal(&mut |kept| {
                Ok(if sufficient(kept) {
                    Attempt::Holds
                } else {
                    Attempt::Fails(dummy())
                })
            })
            .unwrap();
        assert!(found.is_none());
        assert_eq!(search.stopped, Some(Stop::SearchSpace));
    }
}

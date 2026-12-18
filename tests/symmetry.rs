use zin::{ErrorKind, Options, Plan, PlanOptions, Trace, Verification, parse, verify, verify_with};

fn reduced(source: &str) -> zin::Result<Verification> {
    verify_with(&parse(source)?, Options::default())
}

fn full(source: &str) -> zin::Result<Verification> {
    verify(&parse(source)?)
}

/// Every step of `trace` is a transition of the full state space, and a loop
/// returns to the state it started from.
fn assert_replays(full: &Verification, trace: &Trace) {
    let mut current = 0;
    assert_eq!(full.state(current), trace.initial, "initial state");
    let mut visited = vec![current];
    for (index, step) in trace.steps.iter().enumerate() {
        let edge = full
            .graph
            .out(current)
            .iter()
            .find(|edge| full.call_text(edge.call) == step.call)
            .unwrap_or_else(|| panic!("step {}: {} is not enabled\n{trace}", index + 1, step.call));
        current = edge.to;
        assert_eq!(
            full.state(current),
            step.state,
            "step {}\n{trace}",
            index + 1
        );
        visited.push(current);
    }
    if let Some(loop_from) = trace.loop_from {
        assert_eq!(
            visited.last(),
            visited.get(loop_from),
            "the loop does not close\n{trace}"
        );
    }
}

/// Reduced and full checking agree, and a reduced counterexample is a real run.
fn assert_agree(source: &str) -> Option<zin::Error> {
    let concrete = full(source);
    let symmetric = reduced(source);
    match (&concrete, &symmetric) {
        (Ok(concrete), Ok(symmetric)) => {
            assert!(symmetric.reduced);
            assert!(symmetric.graph.state_count() <= concrete.graph.state_count());
            assert_eq!(symmetric.properties.len(), concrete.properties.len());
            None
        }
        (Err(expected), Err(actual)) => {
            assert_eq!(actual.kind, expected.kind, "{actual}");
            assert_eq!(actual.line, expected.line, "{actual}");
            assert_eq!(actual.message, expected.message);
            let mut bare = parse(source).unwrap();
            bare.properties.clear();
            bare.scenarios.clear();
            bare.terminal = None;
            let concrete = verify(&bare).expect("the state space without properties");
            if let Some(trace) = &actual.trace {
                let concrete = &concrete;
                assert_replays(concrete, trace);
                let shortest = expected.trace.as_ref().expect("a full counterexample");
                if trace.loop_from.is_none() {
                    assert_eq!(trace.steps.len(), shortest.steps.len(), "{trace}");
                }
            }
            Some(actual.clone())
        }
        (expected, actual) => panic!("full: {expected:?}\nreduced: {actual:?}"),
    }
}

const MUTEX: &str = include_str!("../examples/mutex.zin");

#[test]
fn interchangeable_workers_shrink_the_state_space() {
    let symmetric = reduced(MUTEX).unwrap();
    let concrete = full(MUTEX).unwrap();
    assert_eq!(symmetric.graph.state_count(), 9);
    assert_eq!(concrete.graph.state_count(), 48);
    assert!(symmetric.summary().contains("9 states up to symmetry"));
    assert!(!concrete.reduced);
    assert_agree(MUTEX);
}

#[test]
fn a_broken_lock_has_the_same_verdict_and_a_real_counterexample() {
    let broken = MUTEX.replace(
        "only when at[w] is waiting and holder is nobody",
        "only when at[w] is waiting",
    );
    let error = assert_agree(&broken).expect("a violation");
    assert_eq!(error.kind, ErrorKind::Violation);
    let trace = error.trace.expect("a counterexample");
    let Some(zin::Value::Map(at)) = trace.steps.last().and_then(|step| step.state.get("at")) else {
        panic!("{trace}");
    };
    let critical = at
        .values()
        .filter(|phase| phase.to_string() == "critical")
        .count();
    assert_eq!(critical, 2, "{trace}");
}

#[test]
fn lifted_safety_traces_relabel_calls_along_the_way() {
    let source = r#"system "Climbers"
interchangeable type climber is one of ann, ben, cid
state
  level: map from climber to 0..3 initially map {each: 0}
never
  some a in climber satisfies (some b in climber satisfies (level[a] is 3 and level[b] is 2))
action climb(c: climber)
  only when level[c] < 3
  level[c] becomes level[c] + 1
action fall(c: climber)
  only when level[c] > 0
  level[c] becomes 0
"#;
    let error = assert_agree(source).expect("a violation");
    let trace = error.trace.expect("a counterexample");
    assert_eq!(trace.steps.len(), 5, "{trace}");
    let Some(zin::Value::Map(levels)) = trace.steps.last().and_then(|step| step.state.get("level"))
    else {
        panic!("{trace}");
    };
    let mut levels: Vec<String> = levels.values().map(ToString::to_string).collect();
    levels.sort();
    assert_eq!(levels, ["0", "2", "3"], "{trace}");
}

#[test]
fn lifted_loops_close_on_a_concrete_state() {
    let source = r#"system "Token ring"
interchangeable type node is one of ann, ben, cid
state
  has: map from node to boolean initially map {each: false}
  done: boolean initially false
must reach done
action grab(n: node)
  only when every m in node satisfies (not has[m])
  has[n] becomes true
action pass(from: node, to: node)
  only when has[from] and not has[to]
  has[from] becomes false
  has[to] becomes true
"#;
    let error = assert_agree(source).expect("a violation");
    assert!(error.message.contains("can run forever"), "{error}");
    let trace = error.trace.expect("a counterexample");
    assert!(trace.loop_from.is_some());
    let symmetric = reduced(source).unwrap_err();
    assert_eq!(symmetric.message, error.message);
}

#[test]
fn liveness_under_fairness_turns_reduction_off() {
    let source = MUTEX.replace(
        "action leave(w: worker)",
        "action leave(w: worker)\n  assume each call eventually runs if it stays enabled",
    ) + "\nwhenever holder is not nobody\n  must reach holder is nobody\n";
    let verification = reduced(&source).unwrap();
    assert!(!verification.reduced);
    assert_eq!(verification.graph.state_count(), 48);
    assert!(
        verification
            .notes
            .iter()
            .any(|note| note.contains("symmetry reduction is off")),
        "{:?}",
        verification.notes
    );
}

#[test]
fn scenarios_may_name_interchangeable_values() {
    let verification = reduced(MUTEX).unwrap();
    assert_eq!(verification.scenarios.len(), 1);
    let broken = MUTEX.replace("expect refusal of enter(ben)", "enter(ben)");
    let error = reduced(&broken).unwrap_err();
    assert!(
        error.message.contains("enter(ben) is not allowed"),
        "{error}"
    );
    let trace = error.trace.expect("the scenario so far");
    assert_eq!(trace.steps.len(), 3);
}

#[test]
fn the_specification_cannot_single_out_an_interchangeable_value() {
    for (needle, replacement, line) in [
        (" nobody initially nobody\n", " nobody initially ann\n", 13),
        (
            "only when at[w] is idle",
            "only when at[w] is idle and w is not ann",
            24,
        ),
        (
            "from any state can reach holder is nobody",
            "from any state can reach holder is \"ben\"",
            21,
        ),
    ] {
        let error = full(&MUTEX.replacen(needle, replacement, 1)).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Spec);
        assert_eq!(error.line, Some(line), "{error}");
        assert!(error.message.contains("cannot single it out"), "{error}");
    }
}

#[test]
fn an_enumeration_holds_all_interchangeable_values_or_none() {
    let error = full(&MUTEX.replace(
        "holder: one of ann, ben, cid, dot, nobody",
        "holder: one of ann, ben, nobody",
    ))
    .unwrap_err();
    assert_eq!(error.line, Some(13));
    assert!(error.message.contains("ann, ben, cid, dot"), "{error}");

    let error = full(&MUTEX.replace(
        "interchangeable type worker is one of ann, ben, cid, dot",
        "interchangeable type worker is 1..4",
    ))
    .unwrap_err();
    assert!(error.message.contains("only an enumeration"), "{error}");
}

#[test]
fn short_circuiting_quantifiers_with_partial_bodies_use_concrete_evaluation() {
    for workers in ["ann, ben", "ben, ann"] {
        for (expr, kind) in [
            ("1 / (1 - load[w]) > 0", "division by zero"),
            ("9223372036854775807 + load[w] > 0", "integer overflow"),
            ("valid[load[w]] is true", "is not a key"),
        ] {
            let model = format!(
                r#"system "Workers"
interchangeable type worker is one of {workers}
type zero is 0..0
state
  load: map from worker to 0..1 initially map {{each: 0}}
  valid: map from zero to boolean initially map {{each: true}}
always some w in worker satisfies ({expr})
action start(w: worker)
  only when every v in worker satisfies (load[v] is 0)
  load[w] becomes 1
"#
            );
            let error = reduced(&model).unwrap_err();
            assert_eq!(error, full(&model).unwrap_err());
            assert!(error.message.contains(kind), "{error}");
            assert_eq!(error.trace.unwrap().steps.len(), 1);
            let safe = model.replace("load[w] becomes 1", "load[w] becomes 0");
            let verification = reduced(&safe).unwrap();
            assert!(!verification.reduced);
            assert!(
                verification
                    .notes
                    .iter()
                    .any(|note| note.contains("quantifier"))
            );
        }
    }
}

#[test]
fn model_fault_names_the_same_concrete_worker_as_its_prefix() {
    let model = r#"system "Climb"
interchangeable type worker is one of ann, ben
state
  load: map from worker to 0..1 initially map {each: 0}
action increment(w: worker)
  load[w] becomes load[w] + 1
"#;
    let error = reduced(model).unwrap_err();
    assert_eq!(error, full(model).unwrap_err());
    assert!(
        error
            .message
            .starts_with("increment(ann): load[ann] would become 2")
    );
    assert_eq!(error.trace.unwrap().steps[0].call, "increment(ann)");
}

#[test]
fn representatives_cannot_become_concrete_plans() {
    let source = include_str!("../examples/mutex.zin");
    let representatives = reduced(source).unwrap();
    assert!(representatives.reduced);
    let error = Plan::build(&representatives, &PlanOptions::default()).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Usage);
    assert!(Plan::build(&full(source).unwrap(), &PlanOptions::default()).is_ok());
}

#[test]
fn bounded_arithmetic_in_quantifiers_keeps_the_reduction() {
    let source = include_str!("../examples/mutex.zin").replace(
        "from any state can reach holder is nobody",
        "from any state can reach holder is nobody\nalways every w in worker satisfies (0 + 1 > 0)",
    );
    let verification = reduced(&source).unwrap();
    assert!(verification.reduced, "{:?}", verification.notes);
    assert_eq!(verification.graph.state_count(), 9);
}

const MARKED: &str = r#"system "Marked"
interchangeable type worker is one of ann, ben, cid
state
  load: map from worker to 0..2 initially map {each: 0}
  mark: worker or nothing initially nothing
never some w in worker satisfies (mark is w and load[w] is 2)
action pick(w: worker)
  only when mark is nothing
  mark becomes w
action skew
  only when mark is not nothing
  load becomes map {ann: 0, ben: 0, cid: 0}
"#;

#[test]
fn a_map_literal_cannot_give_interchangeable_keys_different_values() {
    let uniform = reduced(MARKED).unwrap();
    assert!(uniform.reduced);
    for (needle, replacement, line) in [
        (
            "load becomes map {ann: 0, ben: 0, cid: 0}",
            "load becomes map {ann: 0, ben: 0, cid: 2}",
            12,
        ),
        (
            "never some w",
            "never load is map {ann: 1, ben: 0, cid: 0}\nnever some w",
            6,
        ),
        (
            "initially map {each: 0}\n",
            "initially map {ann: 0, ben: 1, cid: 0}\n",
            4,
        ),
    ] {
        let error = full(&MARKED.replacen(needle, replacement, 1)).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Spec);
        assert_eq!(error.line, Some(line), "{error}");
        assert!(error.message.contains("singles them out"), "{error}");
    }
}

#[test]
fn an_outer_or_else_around_a_quantifier_keeps_its_verdict() {
    // The read is absent for the first worker visited. The `or else` outside
    // answers false before a later worker can be the witness, so the result
    // depends on which worker comes first.
    let source = "system \"Probe\"\ninterchangeable type W is one of ann, ben\nstate\n  m: map from W to 0..1 or nothing initially map {each: nothing}\n  bad: boolean initially false\nnever bad\naction set(w: W)\n  only when every v in W satisfies (m[v] is nothing)\n  m[w] becomes 1\naction probe\n  only when (some w in W satisfies (m[w] > 0)) or else false\n  bad becomes true\n";
    assert_eq!(full(source).unwrap_err().kind, ErrorKind::Violation);
    assert_eq!(reduced(source).unwrap_err().kind, ErrorKind::Violation);
    // Recovering inside the body is the same for every order.
    let inner = source.replace(
        "(some w in W satisfies (m[w] > 0)) or else false",
        "some w in W satisfies ((m[w] > 0) or else false)",
    );
    assert_eq!(reduced(&inner).unwrap_err().kind, ErrorKind::Violation);
}

#[test]
fn a_case_with_members_cannot_be_an_interchangeable_value() {
    let source = "system \"Case\"\ninterchangeable type W is one of ann, ben\ntype T is one of\n  idle\n  ann(n: 0..1)\n  ben(n: 0..1)\nstate\n  t: T initially idle\nnever t is ben(n: 1)\naction mk\n  only when t is idle\n  t becomes ben(n: 1)\n";
    let error = reduced(source).unwrap_err();
    assert!(
        error.message.contains("enumeration case with members"),
        "{error}"
    );
}

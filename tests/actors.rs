use zin::ast::{ActionCall, CallArguments, PropertyKind, PropertyScope, Value};
use zin::{ErrorKind, Model, Monitor, check_trace, parse, verify};

fn check(source: &str) -> zin::Result<zin::Verification> {
    verify(&parse(source)?)
}

fn violation(source: &str) -> zin::Error {
    let error = check(source).expect_err("the property should fail");
    assert_eq!(error.kind, ErrorKind::Violation, "{}", error.report());
    error
}

fn calls(error: &zin::Error) -> Vec<String> {
    let trace = error.trace.as_ref().expect("a counterexample");
    trace.steps.iter().map(|step| step.call.clone()).collect()
}

/// A tool runs only with a person's approval, one approval per run.
fn tool(run_guard: &str) -> String {
    format!(
        r#"system "Tool"
state
  pending: boolean initially false
  approved: boolean initially false
  ran: boolean initially false
action propose by agent
  only when not pending
  pending becomes true
  ran becomes false
action approve by human
  only when pending and not approved
  approved becomes true
  ran becomes false
action run by harness
  only when {run_guard}
  pending becomes false
  approved becomes false
  ran becomes true
agent and harness alone can never cause ran
"#
    )
}

fn alone(names: &[&str]) -> PropertyScope {
    PropertyScope::Actors(names.iter().map(ToString::to_string).collect())
}

#[test]
fn actions_carry_their_actor_and_properties_their_actors() {
    let spec = parse(&tool("pending and approved")).unwrap();
    let actors: Vec<_> = spec.actions.iter().map(|a| a.actor.as_deref()).collect();
    assert_eq!(actors, [Some("agent"), Some("human"), Some("harness")]);
    let property = &spec.properties[0];
    assert_eq!(property.kind, PropertyKind::Cause);
    assert_eq!(property.scope, alone(&["agent", "harness"]));
    assert_eq!(
        property.display(),
        "agent and harness alone can never cause ran"
    );
}

#[test]
fn a_step_after_someone_else_acted_is_not_caused_alone() {
    check(&tool("pending and approved")).unwrap();
}

#[test]
fn a_step_with_nobody_else_acting_is_caused_alone() {
    let error = violation(&tool("pending"));
    assert_eq!(calls(&error), ["propose", "run"]);
    assert!(
        error.message.contains("no one else acting"),
        "{}",
        error.message
    );
}

#[test]
fn one_approval_does_not_cover_a_second_run() {
    // Approval is never withdrawn, so the second run rides on the first.
    let error = violation(&tool("pending and approved").replace("  approved becomes false\n", ""));
    assert_eq!(
        calls(&error),
        ["propose", "approve", "run", "propose", "run"]
    );
}

#[test]
fn a_condition_that_stays_true_is_not_caused_again() {
    check(
        r#"system "Sticky"
state
  done: boolean initially false
  noise: 0..1 initially 0
action finish by human
  done becomes true
action fidget by agent
  noise becomes 1 - noise
agent alone can never cause done
"#,
    )
    .unwrap();
}

#[test]
fn restricted_reachability_uses_only_the_actors_steps() {
    let source = |claim: &str| {
        format!(
            r#"system "Turn"
state
  phase: one of thinking, waiting, done initially thinking
action ask by agent
  only when phase is thinking
  phase becomes waiting
action answer by human
  only when phase is waiting
  phase becomes thinking
action finish by agent
  only when phase is thinking
  phase becomes done
action stop by operator
  phase becomes done
{claim}
"#
        )
    };
    check(&source("agent alone can reach phase is done")).unwrap();
    check(&source(
        "from any state operator alone can reach phase is done",
    ))
    .unwrap();
    let error = violation(&source(
        "from any state agent alone can reach phase is done",
    ));
    assert_eq!(calls(&error), ["ask"]);
    let error = violation(&source("human alone can reach phase is done"));
    assert!(
        error.message.contains("along their steps alone"),
        "{}",
        error.message
    );
}

#[test]
fn actor_lists_take_and_or_commas_and_blocks() {
    let spec = parse(
        r#"system "Lists"
state
  n: 0..1 initially 0
action up by a
  n becomes 1
action down by b
  n becomes 0
action noop by c
  n becomes n
a, b and c alone can reach n is 1
b alone can never cause
  n is 1
  n is 0 and false
"#,
    )
    .unwrap();
    assert_eq!(spec.properties[0].scope, alone(&["a", "b", "c"]));
    assert_eq!(spec.properties.len(), 3);
    assert!(
        spec.properties[1..]
            .iter()
            .all(|p| p.scope == alone(&["b"]))
    );
}

#[test]
fn unknown_actors_and_misplaced_claims_are_rejected() {
    let base = "system \"S\"\nstate\n  n: 0..1 initially 0\naction up by agent\n  n becomes 1\n";
    let error = check(&format!("{base}agnet alone can reach n is 1\n")).unwrap_err();
    assert_eq!(error.code(), "actor.unknown");
    assert_eq!(error.fixes().next().unwrap().replacement, "agent");
    let error = parse(&format!(
        "{base}from any state agent alone can never cause n is 1\n"
    ))
    .unwrap_err();
    assert!(
        error.message.contains("drop 'from any state'"),
        "{}",
        error.message
    );
    let error = parse(&format!("{base}action down by and\n  n becomes 0\n")).unwrap_err();
    assert!(
        error.message.contains("cannot name an actor"),
        "{}",
        error.message
    );
}

#[test]
fn the_word_alone_elsewhere_is_not_a_property() {
    check(
        r#"system "Alone"
state
  solo: boolean initially false
action leave(alone: boolean) by agent
  solo becomes alone
action pick(x: one of alone, together)
  solo becomes x is alone
always solo or not solo
"#,
    )
    .unwrap();
}

fn call(name: &str, args: Vec<Value>) -> ActionCall {
    ActionCall::new(name, CallArguments::Positional(args))
}

#[test]
fn a_monitor_answers_before_and_records_after_each_call() {
    let model = Model::compile(&parse(&tool("pending and approved")).unwrap()).unwrap();
    let mut monitor = Monitor::new(model);
    let texts = |monitor: &mut Monitor, actor| {
        monitor
            .allowed(actor)
            .unwrap()
            .into_iter()
            .map(|allowed| allowed.text)
            .collect::<Vec<_>>()
    };
    assert_eq!(texts(&mut monitor, None), ["propose"]);
    assert!(!monitor.allows(&call("run", vec![])).unwrap());
    monitor.record(&call("propose", vec![]), true).unwrap();
    assert_eq!(texts(&mut monitor, Some("agent")), Vec::<String>::new());
    assert_eq!(texts(&mut monitor, Some("human")), ["approve"]);

    let error = monitor.record(&call("run", vec![]), true).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Violation);
    assert!(error.message.contains("accepted run"), "{}", error.message);
    monitor.record(&call("run", vec![]), false).unwrap();

    monitor.record(&call("approve", vec![]), true).unwrap();
    monitor.record(&call("run", vec![]), true).unwrap();
    assert_eq!(monitor.state()["ran"], Value::Boolean(true));
    let observed = [("ran".to_string(), zin::Json::Bool(false))];
    assert_eq!(
        monitor.confirm(&observed).unwrap_err().kind,
        ErrorKind::Violation
    );
    monitor.reset();
    assert_eq!(monitor.state()["ran"], Value::Boolean(false));

    let error = monitor.allows(&call("launch", vec![])).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Usage);
}

#[test]
fn traces_check_the_actor_an_event_names() {
    let model = Model::compile(&parse(&tool("pending and approved")).unwrap()).unwrap();
    check_trace(&model, "{\"action\":\"propose\",\"actor\":\"agent\"}\n").unwrap();
    let error = check_trace(&model, "{\"action\":\"propose\",\"actor\":\"human\"}\n").unwrap_err();
    assert_eq!(
        error.message,
        "trace line 1: human took propose, but the specification says only agent does"
    );
}

#[test]
fn shipped_agent_examples_verify() {
    for (name, source) in [
        (
            "approvals",
            include_str!("../examples/agents/approvals.zin"),
        ),
        ("handoff", include_str!("../examples/agents/handoff.zin")),
    ] {
        check(source).unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

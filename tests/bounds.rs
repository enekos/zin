use zin::ast::{ActionCall, CallArguments, Value};
use zin::{ErrorKind, Json, Model, Monitor, Plan, PlanOptions, check_trace, parse, verify};

/// An agent calls tools until it finishes. `steps` and `used` count without
/// limit; `or more` bounds them only for the check.
fn budget(or_more: &str, finish: &str) -> String {
    format!(
        r#"system "Budget"
type Tool is one of search, send
state
  turn: one of idle, thinking initially idle
  steps: 0..3{or_more} initially 0
  used: map from Tool to 0..1{or_more} initially map {{each: 0}}
action ask by human
  only when turn is idle
  turn becomes thinking
action call(t: Tool) by agent
  only when turn is thinking
  steps becomes steps + 1
  used[t] becomes used[t] + 1
action wait by agent
  only when turn is thinking
action finish by agent
{finish}  only when turn is thinking
  turn becomes idle
whenever turn is thinking
  must reach turn is idle
from any state agent alone can reach turn is idle
may stop only when turn is idle
"#
    )
}

const FAIR: &str = "  assume each call eventually runs if it stays enabled\n";

fn call(name: &str, args: Vec<Value>) -> ActionCall {
    ActionCall::new(name, CallArguments::Positional(args))
}

#[test]
fn without_or_more_the_top_of_a_range_is_a_fault() {
    let error = verify(&parse(&budget("", FAIR)).unwrap()).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Model);
    assert!(
        error.message.contains("would become 2"),
        "{}",
        error.message
    );
}

#[test]
fn the_check_stops_past_the_top_and_says_so() {
    let verification = verify(&parse(&budget(" or more", FAIR)).unwrap()).unwrap();
    assert_eq!(verification.graph.frontier_count(), 4);
    assert_eq!(verification.properties.len(), 2);
    assert!(
        verification
            .notes
            .iter()
            .any(|note| note.starts_with("4 states go past the top of steps, used ('or more')")),
        "{:?}",
        verification.notes
    );
    // A frontier state has no outgoing steps, but it is not where runs end.
    assert_eq!(verification.terminal_states, 0);
}

#[test]
fn liveness_failures_inside_the_bounds_still_show() {
    let error = verify(&parse(&budget(" or more", "")).unwrap()).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Violation);
    let trace = error.trace.expect("a run");
    let calls: Vec<_> = trace.steps.iter().map(|step| step.call.as_str()).collect();
    assert_eq!(calls, ["ask", "wait"]);
    assert_eq!(trace.loop_from, Some(1));
}

#[test]
fn a_monitor_counts_past_the_top() {
    let model = Model::compile(&parse(&budget(" or more", FAIR)).unwrap()).unwrap();
    let mut monitor = Monitor::new(model);
    monitor.record(&call("ask", vec![]), true).unwrap();
    for _ in 0..10 {
        let search = call("call", vec![Value::Symbol("search".into())]);
        assert!(monitor.allows(&search).unwrap());
        monitor.record(&search, true).unwrap();
    }
    assert_eq!(monitor.state()["steps"], Value::Integer(10));
    monitor
        .confirm(&[("steps".to_string(), Json::Int(10))])
        .unwrap();
    let mut trace = String::from("{\"action\":\"ask\"}\n");
    for _ in 0..6 {
        trace.push_str("{\"action\":\"call\",\"args\":{\"t\":\"send\"}}\n");
    }
    let model = Model::compile(&parse(&budget(" or more", FAIR)).unwrap()).unwrap();
    check_trace(&model, &trace).unwrap();
}

#[test]
fn plans_refuse_nothing_past_the_top() {
    let verification = verify(&parse(&budget(" or more", FAIR)).unwrap()).unwrap();
    let plan = Plan::build(&verification, &PlanOptions::default()).unwrap();
    for test in &plan.tests {
        let mut state = 0;
        for step in &test.steps {
            assert!(
                !(verification.graph.frontier_count() > 0
                    && step.to.is_none()
                    && beyond(&verification, state)),
                "a refusal at a state past the top"
            );
            if let Some(to) = step.to {
                state = to;
            }
        }
    }
    let json = plan.to_json(&verification).to_compact();
    assert!(json.contains("\"or_more\":true"), "{json}");
}

fn beyond(verification: &zin::Verification, state: u32) -> bool {
    let state = verification.state(state);
    matches!(state["steps"], Value::Integer(steps) if steps > 3)
        || matches!(&state["used"], Value::Map(used) if used.values().any(|used| *used == Value::Integer(2)))
}

#[test]
fn or_more_needs_an_integer_range() {
    let source = budget(" or more", FAIR).replace(
        "  turn: one of idle, thinking initially idle",
        "  turn: one of idle, thinking or more initially idle",
    );
    let error = verify(&parse(&source).unwrap()).unwrap_err();
    assert!(
        error.message.contains("'or more' needs turn"),
        "{}",
        error.message
    );
}

#[test]
fn a_scenario_cannot_follow_a_run_past_the_top() {
    let source = format!(
        "{}scenario \"Long turn\"\n  ask\n  call(send)\n  call(send)\n  call(send)\n",
        budget(" or more", FAIR)
    );
    let error = verify(&parse(&source).unwrap()).unwrap_err();
    assert!(
        error.message.contains("raise the range's top"),
        "{}",
        error.message
    );
}

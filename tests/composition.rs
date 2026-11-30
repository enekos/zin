use std::collections::BTreeSet;
use zin::ast::Fairness;
use zin::{ErrorKind, Verification, parse, verify};

fn check(source: &str) -> zin::Result<Verification> {
    verify(&parse(source)?)
}

fn failure(source: &str) -> zin::Error {
    check(source).expect_err("the composition should be rejected")
}

const REQUEST_REPLY: &str = include_str!("../examples/request-reply.zin");

/// The same system as `examples/request-reply.zin`, written by hand as one block.
const FLAT: &str = r#"system "Flat"
state
  waiting: boolean initially false
  asked: 0..3 initially 0
  job: 0..3 initially 0
  done: boolean initially false
action request(n: 1..3)
  only when not waiting
  only when job is 0
  waiting becomes true
  asked becomes n
  job becomes n
action reply(n: 1..3)
  assume each call eventually runs if it stays enabled
  only when waiting and asked is n
  only when done and job is n
  waiting becomes false
  job becomes 0
  done becomes false
action work
  assume each call eventually runs if it stays enabled
  only when job is not 0 and not done
  done becomes true
"#;

fn transitions(verification: &Verification) -> BTreeSet<String> {
    let mut all = BTreeSet::new();
    for state in 0..verification.graph.state_count() {
        let from = u32::try_from(state).unwrap();
        for edge in verification.graph.out(from) {
            all.insert(format!(
                "{} --{}--> {}",
                zin::display_state(&verification.state(from)),
                verification.call_text(edge.call),
                zin::display_state(&verification.state(edge.to))
            ));
        }
    }
    all
}

#[test]
fn a_composition_is_the_synchronized_product_of_its_components() {
    let composed = check(REQUEST_REPLY).unwrap();
    let flat = check(FLAT).unwrap();
    assert_eq!(composed.model.name, "Request and reply");
    assert_eq!(transitions(&composed), transitions(&flat));
    assert_eq!(composed.properties.len(), 4);
    assert_eq!(composed.scenarios.len(), 1);
    let reply = composed.model.action_index("reply").unwrap();
    assert_eq!(composed.model.actions[reply].fairness, Fairness::Weak);
    let request = composed.model.action_index("request").unwrap();
    assert_eq!(composed.model.actions[request].fairness, Fairness::Unfair);
}

#[test]
fn a_bug_in_one_component_breaks_a_property_of_the_whole() {
    let broken = REQUEST_REPLY.replace("  job becomes n\n", "  job becomes 1\n");
    let error = failure(&broken);
    assert_eq!(error.kind, ErrorKind::Violation);
    assert!(
        error
            .message
            .contains("'always Client.waiting implies Server.job is Client.asked'"),
        "{error}"
    );
    let trace = error.trace.expect("a counterexample");
    assert_eq!(trace.steps.len(), 1);
    assert_eq!(trace.steps[0].call, "request(2)");
}

#[test]
fn composition_requires_a_system_name() {
    let source = REQUEST_REPLY.replace("system \"Request and reply\"", "");
    assert!(parse(&source).is_err());
}

#[test]
fn components_share_no_state() {
    let error = failure(&REQUEST_REPLY.replace(
        "only when waiting and asked is n",
        "only when waiting and Server.job is n",
    ));
    assert!(
        error.message.contains("cannot access Server.job"),
        "{error}"
    );
    let error =
        failure(&REQUEST_REPLY.replace("done becomes true", "Client.waiting becomes false"));
    assert!(error.message.contains("Client.waiting"), "{error}");
}

#[test]
fn shared_actions_bind_declared_parameters() {
    let error = failure(&REQUEST_REPLY.replacen("on reply(n)", "on reply(quantity)", 1));
    assert!(
        error.message.contains("unknown shared parameter quantity"),
        "{error}"
    );
    let error = failure(&REQUEST_REPLY.replace("component Server", "component Other"));
    assert!(error.message.contains("handler"), "{error}");
}

#[test]
fn components_have_distinct_handlers_and_actions() {
    let error = failure(&REQUEST_REPLY.replace("action work", "action request"));
    assert!(
        error.message.contains("duplicate action request"),
        "{error}"
    );
}

#[test]
fn the_strongest_fairness_of_a_shared_action_wins() {
    let strong = REQUEST_REPLY.replacen(
        "on reply(n)",
        "on reply(n)\n    assume each call eventually runs if enabled infinitely often",
        1,
    );
    let v = check(&strong).unwrap();
    assert_eq!(
        v.model.actions[v.model.action_index("reply").unwrap()].fairness,
        Fairness::Strong
    );
}

#[test]
fn a_component_is_driven_by_a_controllable_environment() {
    let spec = zin::parse(include_str!("../examples/request-reply.zin")).unwrap();
    let client = zin::verify_component(&spec, "Client").unwrap();
    assert_eq!(client.model.component.as_deref(), Some("Client"));
    assert_eq!(client.model.fields.len(), 2);
    assert!(client.model.action_index("work").is_none());
    let calls: Vec<_> = client.scenarios[0]
        .events
        .iter()
        .filter_map(|event| match event {
            zin::ScenarioEvent::Call { call, .. } => Some(client.call_text(*call)),
            _ => None,
        })
        .collect();
    assert_eq!(calls, ["request(2)", "reply(2)"]);
    // The whole system refuses an early reply because the server is still
    // working. The client alone allows it, so that refusal never reaches it.
    assert!(!client.scenarios[0].events.iter().any(|event| matches!(
        event,
        zin::ScenarioEvent::Reject { call } if client.call_text(*call) == "reply(2)"
    )));
    let plan = zin::Plan::build(&client, &zin::PlanOptions::default()).unwrap();
    let json = plan.to_json(&client).to_compact();
    assert!(json.contains("\"component\":\"Client\""), "{json}");
}

#[test]
fn an_unknown_or_stateless_component_is_a_usage_error() {
    let spec = zin::parse(include_str!("../examples/request-reply.zin")).unwrap();
    let error = zin::verify_component(&spec, "Nobody").unwrap_err();
    assert_eq!(error.kind, zin::ErrorKind::Usage);
    assert!(error.message.contains("Client"), "{error}");
    let error = zin::verify_component(&spec, "Request and reply").unwrap_err();
    assert!(error.message.contains("unknown component"), "{error}");
}

#[test]
fn another_components_parameter_never_changes_what_a_name_means() {
    let painter = r#"system "Painter"
state
  hue: one of red, blue initially blue
  coats: 0..2 initially 0
action paint
  only when coats is 0
  hue becomes red
  coats becomes coats + 1
always hue is red or coats is 0
always coats is 0 or coats is 1
"#;
    check(painter).unwrap();
    let body = painter
        .lines()
        .skip(1)
        .map(|line| format!("  {}\n", line.replace("action paint", "on paint")))
        .collect::<String>();
    let composed = format!(
        r#"system "Painting"
share paint(red: one of red, blue) between Painter and Palette
component Painter
{body}component Palette
  state
    picked: one of red, blue initially red
  on paint(red)
    picked becomes red
"#
    );
    let verification = check(&composed).unwrap();
    let hues: BTreeSet<String> = transitions(&verification)
        .into_iter()
        .filter(|edge| edge.contains("--paint"))
        .collect();
    assert!(
        hues.iter()
            .all(|edge| edge.contains("--> coats=1, hue=red,")),
        "{hues:#?}"
    );
    assert!(
        hues.iter().any(|edge| edge.contains("picked=blue")),
        "{hues:#?}"
    );
}

#[test]
fn an_enum_case_keeps_its_meaning_beside_a_field_of_the_same_name() {
    let source = r#"system "Signal"
share send(value: boolean) between Sender and Receiver
component Sender
  state
    phase: one of idle, busy initially idle
  on send(value)
    phase becomes busy
component Receiver
  state
    busy: boolean initially false
  on send(value)
    busy becomes value
always Sender.phase is idle or Sender.phase is busy
can reach Receiver.busy and Sender.phase is busy
"#;
    let verification = check(source).unwrap();
    assert!(
        transitions(&verification)
            .iter()
            .any(|edge| edge.contains("Receiver.busy=true") && edge.contains("phase=busy")),
        "{:#?}",
        transitions(&verification)
    );
}

#[test]
fn a_component_may_share_the_name_of_its_system() {
    let source = r#"system "Signal"
share send(value: boolean) between Signal and Receiver
define agreed as Signal.active is Receiver.active
component Signal
  state
    active: boolean initially false
  on send(value)
    active becomes value
component Receiver
  state
    active: boolean initially false
  on send(value)
    active becomes value
always agreed
"#;
    check(source).unwrap();
    let error = failure(&source.replace("active becomes value", "active becomes agreed"));
    assert!(
        error
            .message
            .contains("Signal cannot access agreed, which the system defines outside it"),
        "{error}"
    );
}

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
  waiting is a boolean
  asked is an integer from 0 to 3
  job is an integer from 0 to 3
  done is a boolean
initially
  waiting is false
  asked is 0
  job is 0
  done is false
action request(n is an integer from 1 to 3)
  requires not waiting
  requires job is 0
  waiting becomes true
  asked becomes n
  job becomes n
fair action reply(n is an integer from 1 to 3)
  requires waiting and asked is n
  requires done and job is n
  waiting becomes false
  job becomes 0
  done becomes false
fair action work
  requires job is not 0 and not done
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
    assert!(error.message.contains("cannot read Server.job"), "{error}");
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
  hue is one of red, blue
  coats is an integer from 0 to 2
initially
  hue is blue
  coats is 0
action paint
  requires coats is 0
  hue becomes red
  coats becomes coats + 1
always hue is red or coats is 0
always coats is 0 or coats is 1
"#;
    check(painter).unwrap();
    let composed = format!(
        r#"{painter}
system "Palette"
state
  picked is one of red, blue
initially
  picked is red
action paint(red is one of red, blue)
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

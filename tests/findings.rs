use zin::ast::PropertyKind;
use zin::{ErrorKind, parse, verify};

fn check(source: &str) -> zin::Result<zin::Verification> {
    verify(&parse(source)?)
}

fn calls(trace: Option<&zin::Trace>) -> Vec<String> {
    let trace = trace.expect("a run");
    trace.steps.iter().map(|step| step.call.clone()).collect()
}

/// An agent reads, possibly untrusted text, and drafts a message that the
/// harness sends once a person approves it.
fn outbox(properties: &str) -> String {
    format!(
        r#"system "Outbox"
state
  pending: boolean initially false
  approved: boolean initially false
  tainted: boolean initially false
  sent: boolean initially false
action read by agent
  only when not approved
  tainted becomes true
action draft by agent
  only when not pending
  pending becomes true
action approve by human
  only when pending
  approved becomes true
action send by harness
  only when pending and approved
  pending becomes false
  approved becomes false
  sent becomes true
{properties}
"#
    )
}

#[test]
fn never_take_rules_out_actions_where_a_condition_holds() {
    let verification = check(&outbox(
        "never take send when not approved\nnever take approve, send when not pending",
    ))
    .unwrap();
    assert_eq!(verification.properties.len(), 2);

    let error = check(&outbox("never take send when tainted")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Violation, "{}", error.report());
    assert_eq!(
        calls(error.trace.as_ref()),
        ["read", "draft", "approve", "send"]
    );
    assert!(error.message.contains("rules out"), "{}", error.message);
}

#[test]
fn never_take_without_a_condition_rules_out_the_action() {
    let error = check(&outbox("never take send")).unwrap_err();
    assert_eq!(calls(error.trace.as_ref()), ["draft", "approve", "send"]);
}

#[test]
fn an_actor_can_never_act_where_a_condition_holds() {
    check(&outbox("agent can never act when approved")).unwrap();
    let error = check(&outbox("agent and human can never act when pending")).unwrap_err();
    assert_eq!(calls(error.trace.as_ref()), ["draft", "read"]);
}

#[test]
fn action_properties_display_as_written() {
    let spec = parse(&outbox(
        "never take approve, send when tainted\nagent and human can never act\nknown violation: never take send",
    ))
    .unwrap();
    let texts: Vec<_> = spec.properties.iter().map(|p| p.display()).collect();
    assert_eq!(
        texts,
        [
            "never take approve, send when tainted",
            "agent and human can never act",
            "known violation: never take send",
        ]
    );
    assert!(spec.properties.iter().all(|p| p.kind == PropertyKind::Take));
    assert_eq!(spec.properties[0].actions, ["approve", "send"]);
    assert_eq!(spec.properties[1].actors, ["agent", "human"]);
}

#[test]
fn unknown_actions_and_actors_are_rejected() {
    let error = check(&outbox("never take sned")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Spec);
    assert!(
        error.report().to_string().contains("did you mean"),
        "{}",
        error.report()
    );
    let error = check(&outbox("operator can never act")).unwrap_err();
    assert!(error.message.contains("by operator"), "{}", error.message);
    let error = check(&outbox("never take send, send")).unwrap_err();
    assert!(
        error.message.contains("repeated action send"),
        "{}",
        error.message
    );
}

#[test]
fn known_violations_record_how_each_fails() {
    let verification = check(&outbox(
        "known violation: never take send when tainted
known violation: never sent
known violation: agent alone can never cause pending
known violation: from any state human alone can reach sent
known violation: whenever pending
  must reach sent
always sent or not sent",
    ))
    .unwrap();
    assert_eq!(verification.properties.len(), 1);
    let known: Vec<_> = verification
        .known
        .iter()
        .map(|known| (known.text.as_str(), known.reason.as_str()))
        .collect();
    assert_eq!(
        known,
        [
            (
                "known violation: never take send when tainted",
                "fails: the last step is one it rules out"
            ),
            (
                "known violation: never sent",
                "fails: a reachable state breaks it"
            ),
            (
                "known violation: agent alone can never cause pending",
                "fails: the last step causes it with no one else acting since it last held"
            ),
            (
                "known violation: from any state human alone can reach sent",
                "fails: after this execution it can never happen again"
            ),
            (
                "known violation: whenever pending must reach sent",
                "fails: the system can run forever without it happening"
            ),
        ]
    );
    assert_eq!(
        calls(verification.known[1].trace.as_ref()),
        ["draft", "approve", "send"]
    );
    assert!(
        verification
            .summary()
            .contains("1 property, 5 known violations")
    );
}

#[test]
fn a_known_violation_that_holds_fails_the_check() {
    let error = check(&outbox(
        "known violation: never take send when not approved",
    ))
    .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Violation);
    assert!(error.message.contains("holds now"), "{}", error.message);
}

#[test]
fn a_known_safety_violation_does_not_stop_exploration_or_induction() {
    let verification = check(&outbox(
        "known violation: never tainted\nnever approved and not pending",
    ))
    .unwrap();
    assert_eq!(
        verification.graph.state_count(),
        check(&outbox("")).unwrap().graph.state_count()
    );
    let induction = zin::check_induction(&verification).unwrap();
    assert_eq!(induction.properties, 1);
}

#[test]
fn known_violation_takes_one_property() {
    let error = check(&outbox("known violation: never\n  sent")).unwrap_err();
    assert!(error.message.contains("not a block"), "{}", error.message);
    let error = check(&outbox("known violation: sent")).unwrap_err();
    assert!(
        error.message.contains("expected a property"),
        "{}",
        error.message
    );
}

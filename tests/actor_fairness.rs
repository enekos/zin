use zin::ast::Fairness;
use zin::{ErrorKind, parse, verify};

/// A proposal waits for a person, who approves or denies it, while the agent
/// may think forever.
fn review(assumption: &str) -> String {
    format!(
        r#"system "Review"
state
  proposal: one of none, pending, approved, denied initially none
action propose by agent
  only when proposal is none
  proposal becomes pending
action think by agent
  only when proposal is pending
action approve by human
  only when proposal is pending
  proposal becomes approved
action deny by human
  only when proposal is pending
  proposal becomes denied
action reopen by human
  only when proposal is denied
  proposal becomes none
whenever proposal is pending
  must reach proposal is approved or proposal is denied
{assumption}
"#
    )
}

#[test]
fn without_a_promise_the_person_may_never_answer() {
    let error = verify(&parse(&review("")).unwrap()).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Violation);
    let trace = error.trace.unwrap();
    let calls: Vec<_> = trace.steps.iter().map(|step| step.call.as_str()).collect();
    assert_eq!(calls, ["propose", "think"]);
}

#[test]
fn a_person_who_eventually_acts_answers_one_way_or_the_other() {
    // Neither approve nor deny alone is promised; the person as a whole is.
    let spec = parse(&review(
        "assume human eventually acts if they can act all along",
    ))
    .unwrap();
    assert_eq!(spec.actor_fairness[0].actor, "human");
    assert_eq!(spec.actor_fairness[0].fairness, Fairness::Weak);
    verify(&spec).unwrap();
}

#[test]
fn a_promise_about_another_actor_does_not_help() {
    let error = verify(
        &parse(&review(
            "assume agent eventually acts if they can act all along",
        ))
        .unwrap(),
    )
    .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Violation);
}

#[test]
fn strong_actor_fairness_covers_interrupted_chances() {
    // The person can answer only while the agent is not busy; busy toggles
    // forever, so the person is able to act infinitely often but not all along.
    let source = r#"system "Busy"
state
  pending: boolean initially true
  busy: boolean initially false
action toggle by agent
  only when pending
  busy becomes not busy
action answer by human
  only when pending and not busy
  pending becomes false
must reach not pending
assume agent eventually acts if they can act all along
"#;
    let weak = format!("{source}assume human eventually acts if they can act all along\n");
    assert!(verify(&parse(&weak).unwrap()).is_err());
    let strong = format!("{source}assume human eventually acts if they can act infinitely often\n");
    verify(&parse(&strong).unwrap()).unwrap();
}

#[test]
fn malformed_and_unknown_promises_are_rejected() {
    let error = parse(&review("assume human eventually acts")).unwrap_err();
    assert!(
        error.message.contains("unknown fairness assumption"),
        "{}",
        error.message
    );
    let error = verify(
        &parse(&review(
            "assume operator eventually acts if they can act all along",
        ))
        .unwrap(),
    )
    .unwrap_err();
    assert!(error.message.contains("by operator"), "{}", error.message);
}

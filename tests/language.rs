use zin::{ErrorKind, parse, verify};

fn check(source: &str) -> zin::Result<zin::Verification> {
    verify(&parse(source)?)
}

fn failure(source: &str) -> zin::Error {
    check(source).expect_err("the specification should be rejected")
}

const LIGHT: &str = r#"system "Light"
state
  on: boolean initially false
action toggle
  on becomes not on
"#;

#[test]
fn shipped_examples_verify() {
    for (name, source) in [
        ("account", include_str!("../examples/account.zin")),
        ("counter", include_str!("../examples/counter.zin")),
        ("delivery", include_str!("../examples/delivery.zin")),
        ("job", include_str!("../examples/job.zin")),
        ("mutex", include_str!("../examples/mutex.zin")),
        (
            "request-reply",
            include_str!("../examples/request-reply.zin"),
        ),
    ] {
        check(source).unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

#[test]
fn explores_every_reachable_state() {
    let verification = check(LIGHT).unwrap();
    assert_eq!(verification.graph.state_count(), 2);
    assert_eq!(verification.graph.transition_count(), 2);
}

#[test]
fn safety_violation_reports_the_shortest_counterexample() {
    let error = failure(include_str!("../examples/broken/lost-update.zin"));
    assert_eq!(error.kind, ErrorKind::Violation);
    let trace = error.trace.expect("a counterexample");
    let calls: Vec<&str> = trace.steps.iter().map(|step| step.call.as_str()).collect();
    assert_eq!(calls.len(), 4);
    assert!(
        calls.starts_with(&["read(alice)", "read(bob)"]),
        "{calls:?}"
    );
    assert_eq!(trace.loop_from, None);
}

#[test]
fn liveness_violation_reports_a_lasso() {
    let error = failure(include_str!("../examples/broken/stuck-job.zin"));
    assert_eq!(error.kind, ErrorKind::Violation);
    assert!(error.message.contains("can run forever"), "{error}");
    let trace = error.trace.as_ref().expect("a counterexample");
    assert_eq!(trace.loop_from, Some(0));
    assert!(error.to_string().contains("then forever:"), "{error}");
}

#[test]
fn fairness_rules_out_starving_a_continuously_enabled_action() {
    let spec = |fair: &str| {
        format!(
            r#"system "Spinner"
state
  done: boolean initially false
  ticks: 0..1 initially 0
must reach
  done
may stop only when done
action tick
  only when not done
  ticks becomes 1 - ticks
action finish
{fair}
  only when not done
  done becomes true
"#
        )
    };
    let error = failure(&spec(""));
    assert!(error.message.contains("can run forever"), "{error}");
    check(&spec(
        "  assume each call eventually runs if it stays enabled",
    ))
    .unwrap();
}

#[test]
fn strong_fairness_rules_out_starving_an_action_enabled_on_and_off() {
    let source = include_str!("../examples/broken/stuck-job.zin");
    let error = failure(source);
    assert!(error.message.contains("can run forever"), "{error}");
    let strong = source.replace(
        "action succeed\n  assume each call eventually runs if it stays enabled",
        "action succeed\n  assume each call eventually runs if enabled infinitely often",
    );
    check(&strong).unwrap();
}

#[test]
fn strong_fairness_still_allows_a_cycle_that_never_enables_the_action() {
    let error = failure(
        r#"system "Detour"
state
  at: one of home, park, shop, done initially home
must reach
  at is done
action to_park
  only when at is home
  at becomes park
action to_shop
  only when at is home
  at becomes shop
action back
  only when at is park or at is shop
  at becomes home
action finish
  assume each call eventually runs if enabled infinitely often
  only when at is shop
  at becomes done
"#,
    );
    assert!(error.message.contains("can run forever"), "{error}");
    let trace = error.trace.expect("a counterexample");
    let looped: Vec<&str> = trace
        .steps
        .iter()
        .skip(trace.loop_from.expect("a loop"))
        .map(|step| step.call.as_str())
        .collect();
    assert_eq!(looped, ["to_park", "back"], "{trace}");
}

#[test]
fn strong_fairness_on_a_call_enabled_in_part_of_a_loop_forces_it() {
    let source = |fairness: &str| {
        format!(
            r#"system "Doorbell"
state
  light: boolean initially false
  answered: boolean initially false
must reach
  answered
may stop only when answered
action flicker
  assume each call eventually runs if it stays enabled
  only when not answered
  light becomes not light
action answer
{fairness}
  only when light and not answered
  answered becomes true
"#
        )
    };
    assert!(failure(&source("")).message.contains("can run forever"));
    assert!(
        failure(&source(
            "  assume each call eventually runs if it stays enabled"
        ))
        .message
        .contains("can run forever")
    );
    check(&source(
        "  assume each call eventually runs if enabled infinitely often",
    ))
    .unwrap();
}

#[test]
fn strongly_needs_fair_action() {
    let error = failure(
        r#"system "Typo"
state
  on: boolean initially false
strongly action toggle
  on becomes not on
"#,
    );
    assert_eq!(error.line, Some(4));
    assert!(
        error.message.contains("unrecognized declaration"),
        "{error}"
    );
}

#[test]
fn stopping_before_the_goal_violates_eventually() {
    let error = failure(
        r#"system "Stops short"
state
  step: 0..2 initially 0
must reach
  step is 2
action advance
  only when step is 0
  step becomes 1
"#,
    );
    assert!(error.message.contains("stop"), "{error}");
    assert_eq!(error.trace.expect("a counterexample").steps.len(), 1);
}

#[test]
fn leads_to_holds_only_when_every_premise_state_recovers() {
    let spec = |recover: &str| {
        format!(
            r#"system "Alarm"
state
  alarm: one of quiet, ringing initially quiet
whenever alarm is ringing
  must reach alarm is quiet
action trip
  assume each call eventually runs if it stays enabled
  only when alarm is quiet
  alarm becomes ringing
action silence
{recover}
  only when alarm is ringing
  alarm becomes quiet
"#
        )
    };
    check(&spec(
        "  assume each call eventually runs if it stays enabled",
    ))
    .unwrap();
    // Without `silence` the alarm rings with nothing left to do.
    let stuck = spec("  assume each call eventually runs if it stays enabled")
        .replace("  alarm becomes quiet", "  alarm becomes ringing");
    assert_eq!(failure(&stuck).kind, ErrorKind::Violation);
}

#[test]
fn always_possible_finds_a_state_with_no_way_back() {
    let error = failure(
        r#"system "Trapdoor"
state
  room: one of hall, cellar initially hall
from any state can reach room is hall
action fall
  only when room is hall
  room becomes cellar
action pace
  only when room is cellar
  room becomes cellar
"#,
    );
    assert_eq!(error.kind, ErrorKind::Violation);
    assert!(
        error.message.contains("from any state can reach"),
        "{error}"
    );
}

#[test]
fn sometimes_needs_a_witness() {
    let error = failure(&format!("{LIGHT}can reach\n  on and not on\n"));
    assert_eq!(error.kind, ErrorKind::Violation);
    assert!(error.message.contains("no reachable state"), "{error}");
}

#[test]
fn deadlock_is_reported_when_terminal_states_are_declared() {
    let error = failure(
        r#"system "Door"
state
  door: one of open, closed, jammed initially closed
may stop only when door is open
action open
  only when door is closed
  door becomes open
action jam
  only when door is closed
  door becomes jammed
"#,
    );
    assert_eq!(error.kind, ErrorKind::Violation);
    assert!(error.message.contains("deadlock"), "{error}");
}

#[test]
fn out_of_range_assignment_is_a_model_fault_with_a_trace() {
    let error = failure(
        r#"system "Overflow"
state
  n: 0..2 initially 0
action bump
  n becomes n + 1
"#,
    );
    assert_eq!(error.kind, ErrorKind::Model);
    assert!(
        error.message.contains("add an 'only when' guard"),
        "{error}"
    );
    assert_eq!(error.trace.expect("a trace").steps.len(), 2);
}

#[test]
fn state_limit_is_enforced() {
    let error = failure(
        r#"system "Big"
explore at most 10 states
state
  n: 0..100 initially 0
action bump
  only when n < 100
  n becomes n + 1
"#,
    );
    assert_eq!(error.kind, ErrorKind::Limit);
}

#[test]
fn maps_quantifiers_and_conditionals_evaluate() {
    let verification = check(
        r#"system "Votes"
type voter is one of ann, ben, cat
state
  vote: map from voter to boolean initially map {each: false}
  passed: boolean initially false
always
  passed is (count(v in voter where vote[v]) >= 2)
can reach
  every v in voter satisfies (vote[v])
  passed and some v in voter satisfies (not vote[v])
action approve(v: voter)
  only when not vote[v]
  vote[v] becomes true
  passed becomes if count(w in voter where vote[w]) >= 1 then true else false
"#,
    )
    .unwrap();
    assert_eq!(verification.graph.state_count(), 8);
}

#[test]
fn assignments_in_one_action_read_the_state_before_the_action() {
    check(
        r#"system "Swap"
state
  a: 0..1 initially 0
  b: 0..1 initially 1
always
  a + b is 1
action swap
  a becomes b
  b becomes a
scenario "Swap twice"
  swap
  expect a is 1 and b is 0
  swap
  expect a is 0 and b is 1
"#,
    )
    .unwrap();
}

#[test]
fn scenario_failures_name_the_scenario() {
    let error = failure(&format!(
        "{LIGHT}scenario \"Wrong\"\n  toggle\n  expect not on\n"
    ));
    assert_eq!(error.kind, ErrorKind::Violation);
    assert!(error.message.contains("Wrong"), "{error}");
    let error = failure(&format!(
        "{LIGHT}scenario \"Refused\"\n  expect refusal of toggle\n"
    ));
    assert!(error.message.contains("Refused"), "{error}");
}

#[test]
fn parse_errors_carry_line_numbers() {
    for (source, line, needle) in [
        ("state\n  x is a boolean\n", 1, "system"),
        ("system \"S\"\nstate\n  x: frog initially 1\n", 3, "frog"),
        (
            "system \"S\"\nstate\n  x: boolean initially false\naction a\n  y becomes true\n",
            5,
            "y",
        ),
        ("system \"S\"\nstate\n  x: boolean initially 3\n", 3, ""),
        (
            "system \"S\"\nstate\n  x: boolean initially false\n  x: boolean initially false\n",
            4,
            "x",
        ),
    ] {
        let error = failure(source);
        assert_eq!(error.kind, ErrorKind::Spec, "{source}: {error}");
        assert_eq!(error.line, Some(line), "{source}: {error}");
        assert!(error.message.contains(needle), "{source}: {error}");
    }
}

#[test]
fn assume_can_also_be_the_target_of_a_guarded_transition_or_path() {
    let source = r#"system "Keyword"
state
  assume: 0..1 initially 0
action advance
  assume each call eventually runs if it stays enabled
  assume goes from 0 to 1
must reach assume is 1
"#;
    check(source).unwrap();
    let map = source
        .replace("state", "type Side is one of left, right\nstate")
        .replace(
            "0..1 initially 0",
            "map from Side to 0..1 initially map {each: 0}",
        )
        .replace("assume goes", "assume [left] goes")
        .replace("assume is", "assume[left] is");
    check(&map).unwrap();
}

#[test]
fn fields_named_like_clause_keywords_can_be_assigned_and_expected() {
    let model = r#"system "Keywords"
state
  assume: 0..1 initially 0
  expect: boolean initially false
action mark
  assume each call eventually runs if it stays enabled
  only when assume is 0
  assume becomes 1
  expect becomes true
always assume is 1 implies expect
must reach expect
scenario "Mark once"
  expect not expect
  mark
  expect expect and assume is 1
  expect refusal of mark
"#;
    let verification = check(model).unwrap();
    assert_eq!(verification.graph.state_count(), 2);
    // A fairness clause keeps its own diagnostics.
    let err = failure(&model.replace("each call eventually runs", "every call eventually runs"));
    assert!(err.message.contains("unknown fairness assumption"), "{err}");
}

#[test]
fn hostile_input_is_rejected_without_panicking() {
    let deep = format!(
        "system \"S\"\nstate\n  x: boolean initially false\nalways\n  {}x{}\n",
        "(".repeat(10_000),
        ")".repeat(10_000)
    );
    assert_eq!(failure(&deep).kind, ErrorKind::Spec);
    for source in [
        "",
        "\u{0}",
        "system",
        "system \"",
        "action",
        "💥",
        "state\n\tx",
    ] {
        let _ = check(source);
    }
}

#[test]
fn a_property_header_without_conditions_is_refused() {
    // A forgotten indent used to leave zero properties and a passing check.
    for header in [
        "always",
        "never",
        "can reach",
        "must reach",
        "from any state can reach",
        "worker alone can never cause",
    ] {
        let at_end = format!("{LIGHT}{header}\n");
        let err = failure(&at_end);
        assert!(
            err.message.contains("needs indented conditions"),
            "{header}: {err}"
        );
        assert_eq!(err.line, Some(6), "{header}");
        let between = LIGHT.replace("action toggle", &format!("{header}\naction toggle"));
        let err = failure(&between);
        assert!(
            err.message.contains("needs indented conditions"),
            "{header}: {err}"
        );
        assert_eq!(err.line, Some(4), "{header}");
    }
    check(&format!("{LIGHT}always\n  on or not on\n")).unwrap();
}

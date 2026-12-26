use zin::ast::{PropertyKind, PropertyScope};
use zin::{ErrorKind, Options, parse, verify, verify_with};

fn check(source: &str) -> zin::Result<zin::Verification> {
    verify(&parse(source)?)
}

fn violation(source: &str) -> zin::Error {
    let error = check(source).expect_err("the property should fail");
    assert_eq!(error.kind, ErrorKind::Violation, "{}", error.report());
    error
}

fn spec_error(source: &str) -> String {
    let error = check(source).expect_err("the specification should be refused");
    assert_eq!(error.kind, ErrorKind::Spec, "{}", error.report());
    error.message
}

fn calls(error: &zin::Error) -> Vec<String> {
    let trace = error.trace.as_ref().expect("a counterexample");
    trace.steps.iter().map(|step| step.call.clone()).collect()
}

/// Deposits and withdrawals per customer, and a freeze that `freeze_effect`
/// may also disturb.
fn account(freeze_effect: &str, properties: &str) -> String {
    format!(
        r#"system "Account"
type Customer is one of ann, ben
state
  balance: map from Customer to 0..3 initially map {{each: 0}}
  frozen: boolean initially false
action deposit(c: Customer)
  only when balance[c] < 3 and not frozen
  balance[c] becomes balance[c] + 1
action withdraw(c: Customer)
  only when balance[c] > 0
  balance[c] becomes balance[c] - 1
action freeze
  only when not frozen
  frozen becomes true
  {freeze_effect}
{properties}
"#
    )
}

const RULES: &str = "each step of deposit ensures
  every c in Customer satisfies (balance[c] >= previous balance[c])
each step ensures previous frozen implies frozen
each step of freeze ensures balance is previous balance";

#[test]
fn step_properties_parse_with_their_actions() {
    let spec = parse(&account("", RULES)).unwrap();
    let kinds: Vec<_> = spec.properties.iter().map(|p| p.kind).collect();
    assert_eq!(kinds, [PropertyKind::Step; 3]);
    assert_eq!(
        spec.properties[0].scope,
        PropertyScope::Only(vec!["deposit".into()])
    );
    assert_eq!(spec.properties[1].scope, PropertyScope::All);
    assert_eq!(
        spec.properties[2].display(),
        "each step of freeze ensures balance is previous balance"
    );
}

#[test]
fn step_properties_hold_on_every_admitted_step() {
    let verification = check(&account("", RULES)).unwrap();
    assert_eq!(verification.graph.state_count(), 32);
}

#[test]
fn a_step_that_breaks_the_relation_is_the_last_of_a_shortest_run() {
    let error = violation(&account("balance[ann] becomes 0", RULES));
    assert!(
        error.message.contains("the last step breaks it"),
        "{}",
        error.message
    );
    assert_eq!(calls(&error), ["deposit(ann)", "freeze"]);
}

#[test]
fn the_restriction_leaves_other_actions_free() {
    let properties = "each step of deposit ensures balance[ann] >= previous balance[ann]";
    check(&account("", properties)).unwrap();
    let everywhere = "each step ensures balance[ann] >= previous balance[ann]";
    let error = violation(&account("", everywhere));
    assert_eq!(calls(&error), ["deposit(ann)", "withdraw(ann)"]);
}

#[test]
fn a_known_violation_records_a_broken_step() {
    let properties = "known violation: each step ensures balance[ann] >= previous balance[ann]";
    let verification = check(&account("", properties)).unwrap();
    assert_eq!(verification.known.len(), 1);
}

#[test]
fn previous_reads_the_state_before_the_step_inside_any_expression() {
    let properties = "each step of deposit ensures
  balance[ann] + balance[ben] is (previous balance[ann]) + (previous balance[ben]) + 1
each step of withdraw ensures previous (balance[ann] + balance[ben]) is balance[ann] + balance[ben] + 1";
    check(&account("", properties)).unwrap();
}

#[test]
fn previous_belongs_only_in_step_properties() {
    let message = spec_error(&account("", "always previous frozen implies frozen"));
    assert!(
        message.contains("only appear in 'each step ensures'"),
        "{message}"
    );
}

#[test]
fn previous_does_not_nest() {
    let message = spec_error(&account(
        "",
        "each step ensures previous (previous frozen) implies frozen",
    ));
    assert!(
        message.contains("already reading the state before"),
        "{message}"
    );
}

#[test]
fn a_field_named_previous_is_still_a_field() {
    let source = r#"system "Counter"
state
  previous: 0..2 initially 0
  n: 0..2 initially 0
action up
  only when n < 2
  previous becomes n
  n becomes n + 1
always previous <= n
each step ensures previous previous <= previous
"#;
    check(source).unwrap();
}

#[test]
fn a_list_item_bound_outside_previous_is_refused_inside_it() {
    let source = r#"system "Queue"
type Job is one of a, b
state
  queue: list of at most 2 Job initially []
action push(j: Job)
  only when queue.size() < 2
  queue becomes queue.append(j)
each step ensures every j in queue satisfies (previous j is j)
"#;
    let message = spec_error(source);
    assert!(message.contains("'previous' cannot read it"), "{message}");
}

#[test]
fn optional_fields_compare_across_the_step() {
    let source = r#"system "Lease"
type Worker is one of ann, ben
state
  holder: Worker or nothing initially nothing
action take(w: Worker)
  only when holder is nothing
  holder becomes w
action release
  only when holder is not nothing
  holder becomes nothing
each step of take ensures previous holder is nothing and holder is not nothing
each step of release ensures previous holder is not nothing
"#;
    check(source).unwrap();
}

/// With symmetry reduction an edge leads to a representative, which may be
/// a renaming of the state the step reaches. Compared with that renaming,
/// `jump(ann)` from `{ann: 0, ben: 1}` seems to change `ben` while `last` is
/// `ann`.
#[test]
fn symmetry_reduction_compares_the_state_the_step_reaches() {
    let source = |rule: &str| {
        format!(
            r#"system "Counters"
interchangeable type Worker is one of ann, ben, cid
state
  x: map from Worker to 0..3 initially map {{each: 0}}
  last: Worker or nothing initially nothing
action inc(w: Worker)
  only when x[w] < 3
  x[w] becomes x[w] + 1
  last becomes w
action jump(w: Worker)
  only when x[w] < 2
  x[w] becomes x[w] + 2
  last becomes w
{rule}
"#
        )
    };
    let reduced = |rule: &str| verify_with(&parse(&source(rule))?, Options::default());
    let only_last =
        "each step ensures every w in Worker satisfies (x[w] is previous x[w] or last is w)";
    let verification = reduced(only_last).unwrap();
    assert!(verification.reduced);
    assert_eq!(verification.graph.state_count(), 31);
    check(&source(only_last)).unwrap();

    let monotone = "each step of inc ensures every w in Worker satisfies (x[w] <= previous x[w])";
    let error = reduced(monotone).expect_err("an increment breaks it");
    assert_eq!(calls(&error), ["inc(ann)"]);
}

#[test]
fn each_step_except_names_the_only_actions_that_may_change_a_field() {
    let only_money = "each step except deposit, withdraw ensures balance is previous balance";
    let spec = parse(&account("", only_money)).unwrap();
    assert_eq!(
        spec.properties[0].scope,
        PropertyScope::Except(vec!["deposit".into(), "withdraw".into()])
    );
    assert_eq!(spec.properties[0].display(), only_money);
    check(&account("", only_money)).unwrap();
    let error = violation(&account("balance[ben] becomes 0", only_money));
    assert_eq!(calls(&error), ["deposit(ben)", "freeze"]);
}

#[test]
fn an_unknown_action_in_a_step_property_is_refused() {
    let message = spec_error(&account("", "each step except depost ensures frozen"));
    assert!(message.contains("unknown action depost"), "{message}");
}

#[test]
fn previous_on_a_map_keeps_the_key_after_the_step() {
    let source = |jump: &str| {
        format!(
            r#"system "Counters"
type Worker is one of ann, ben
state
  x: map from Worker to 0..3 initially map {{each: 0}}
  last: Worker or nothing initially nothing
action inc(w: Worker)
  only when x[w] < 3
  x[w] becomes x[w] + 1
  last becomes w
action jump(w: Worker)
  only when x[w] < 2
  x[w] becomes x[w] + {jump}
  last becomes w
each step ensures last is nothing or x[last] is (previous x)[last] + 1
"#
        )
    };
    check(&source("1")).unwrap();
    let error = violation(&source("2"));
    assert_eq!(calls(&error), ["jump(ann)"]);
}

#[test]
fn an_empty_step_block_cannot_silently_drop_the_rule() {
    for header in [
        "each step ensures",
        "each step of deposit ensures",
        "each step except withdraw ensures",
    ] {
        for tail in ["", "\n# comment\nalways not frozen or frozen"] {
            let model = account("", &format!("{header}{tail}"));
            let err = parse(&model).expect_err("missing step condition");
            assert!(err.message.contains("needs indented conditions"), "{err}");
            assert_eq!(model.lines().nth(err.line.unwrap() - 1), Some(header));
        }
    }
}

#[test]
fn a_local_step_rule_follows_the_local_action_when_a_share_has_the_same_name() {
    let source = r#"system "Clocks"
share tick between A and B
component A
  state
    x: boolean initially false
  on tick
    x becomes true
component B
  state
    y: boolean initially false
  on tick
    y becomes true
component C
  state
    z: boolean initially false
  action tick
    z becomes true
  each step of tick ensures z is previous z
"#;
    // The shared tick leaves z alone. Only C.tick can break this rule.
    assert_eq!(calls(&violation(source)), ["C.tick"]);
    check(&source.replace("of tick", "except tick")).unwrap();
    let forbidden = source.replace(
        "each step of tick ensures z is previous z",
        "never take tick",
    );
    assert_eq!(calls(&violation(&forbidden)), ["C.tick"]);
}

#[test]
fn a_failed_save_must_preserve_edits_made_while_waiting() {
    let editor = include_str!("../examples/editor.zin");
    let rule = "\neach step of server_fails ensures draft is previous draft\n";
    check(&format!("{editor}{rule}")).unwrap();

    // The existing scenarios cover a stale success and a failed save,
    // but no failed save with a more recent edit still on screen.
    let broken = editor.replace(
        "  status becomes failed",
        "  status becomes failed\n  draft becomes sent",
    );
    assert_ne!(broken, editor);
    check(&broken).unwrap();
    assert_eq!(
        calls(&violation(&format!("{broken}{rule}"))),
        ["increase", "save", "increase", "server_fails"]
    );
}

fn lease(rule: &str) -> String {
    format!(
        r#"system "Lease"
type Key is one of p, q
state
  last: Key or nothing initially nothing
  x: map from Key to 0..3 initially map {{each: 0}}
action set(k: Key)
  last becomes k
action clear
  last becomes nothing
{rule}
"#
    )
}

fn notes(source: &str) -> Vec<String> {
    let verification = check(source).unwrap();
    let unguarded = verification.unguarded.into_iter();
    unguarded.map(|read| read.message).collect()
}

#[test]
fn a_guard_on_the_previous_state_guards_reads_of_that_state() {
    for rule in [
        "each step ensures previous last is not nothing implies previous x[last] >= 0",
        "each step ensures previous last is nothing or previous x[last] >= 0",
        "each step ensures previous (last is not nothing implies x[last] >= 0)",
        "each step ensures if previous last is nothing then true else previous x[last] >= 0",
    ] {
        assert_eq!(notes(&lease(rule)), Vec::<String>::new(), "{rule}");
    }
}

#[test]
fn an_unguarded_previous_read_is_told_apart_from_a_read_after_the_step() {
    // `clear` is refused when nothing is held, so the read never faults.
    let source = lease("each step of clear ensures previous x[last] >= 0").replace(
        "action clear\n",
        "action clear\n  only when last is not nothing\n",
    );
    let notes = notes(&source);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("write 'previous last is not nothing and ...'"),
        "{notes:?}"
    );

    let after = lease("each step ensures previous last is not nothing implies x[last] >= 0");
    let error = check(&after).unwrap_err();
    assert!(
        error.message.starts_with("last is nothing"),
        "{}",
        error.message
    );
    let before = lease("each step ensures last is not nothing implies previous x[last] >= 0");
    let error = check(&before).unwrap_err();
    assert!(
        error.message.starts_with("previous last is nothing"),
        "{}",
        error.message
    );
}

#[test]
fn arithmetic_on_a_previous_value_keeps_symmetry_reduction() {
    let source = r#"system "Balances"
interchangeable type Who is one of a, b, c, d
state
  balance: map from Who to 0..5 initially map {each: 0}
action deposit(w: Who)
  only when balance[w] < 5
  balance[w] becomes balance[w] + 1
each step ensures every w in Who satisfies (balance[w] <= previous balance[w] + 1)
"#;
    let reduced = verify_with(&parse(source).unwrap(), Options::default()).unwrap();
    assert!(reduced.reduced, "{:?}", reduced.notes);
    assert_eq!(reduced.graph.state_count(), 126);
    assert_eq!(check(source).unwrap().graph.state_count(), 1296);
}

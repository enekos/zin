use zin::{ErrorKind, RefinementMode, RefinementOptions, parse, refine, verify};

const CONTRACT: &str = "system \"Contract\"\nstate\n  on: boolean initially false\naction light\n  only when not on\n  on becomes true\n";
const CONCRETE: &str = "system \"Concrete\"\nstate\n  lit: boolean initially false\n  phase: boolean initially false\naction flip\n  only when not lit\n  lit becomes true\naction poll\n  phase becomes not phase\n";

fn compare(concrete: &str, max_pairs: usize) -> zin::Result<zin::Refinement> {
    let mut options = RefinementOptions {
        max_pairs,
        ..Default::default()
    };
    options.actions.insert("light".into(), "flip".into());
    options.fields.insert("on".into(), "lit".into());
    refine(&parse(CONTRACT)?, &parse(concrete)?, &options)
}

#[test]
fn accepts_renaming_and_hidden_steps() {
    assert_eq!(compare(CONCRETE, 4).unwrap().state_pairs, 4);
    assert_eq!(compare(CONCRETE, 3).unwrap_err().kind, ErrorKind::Limit);
}

#[test]
fn a_private_step_can_change_a_later_refusal_without_changing_visible_state() {
    let changed = CONCRETE.replace("not lit", "not lit and not phase");
    let err = compare(&changed, 4).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Violation);
    assert!(err.message.contains("(stutter) | poll"), "{err}");
    assert!(
        err.message
            .contains("concrete rejects flip, but abstract accepts light"),
        "{err}"
    );
}

#[test]
fn a_one_step_observation_beats_a_two_step_refusal() {
    let old = format!("{CONTRACT}action pulse\n  on becomes false\n");
    let new = old
        .replace("  only when not on\n", "")
        .replace("on becomes false", "on becomes true");
    let err = refine(
        &parse(&old).unwrap(),
        &parse(&new).unwrap(),
        &Default::default(),
    )
    .unwrap_err();
    // light, light distinguishes the two too, but pulse alone is enough.
    assert_eq!(err.kind, ErrorKind::Violation);
    assert!(err.message.contains("pulse | pulse"), "{err}");
    assert!(!err.message.contains("light | light"), "{err}");
}

#[test]
fn an_initial_refusal_needs_no_second_pair_in_either_direction() {
    let old = parse(&format!(
        "{CONTRACT}action pulse\n  only when on\n  on becomes false\n"
    ))
    .unwrap();
    let new = parse(&format!("{CONTRACT}action pulse\n  on becomes false\n")).unwrap();
    let options = RefinementOptions {
        max_pairs: 1,
        ..Default::default()
    };
    for (a, b) in [(&old, &new), (&new, &old)] {
        let err = refine(a, b, &options).unwrap_err();
        assert_eq!(err.kind, ErrorKind::Violation, "{err}");
        assert!(err.message.contains("pulse"), "{err}");
    }
}

#[test]
fn check_observations_already_in_budget_before_reporting_the_limit() {
    // The pair reached by flip fits, but the pair reached by poll does not.
    let broken = CONCRETE.replace("lit becomes true", "lit becomes false");
    let err = compare(&broken, 2).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Violation, "{err}");
    assert!(err.message.contains("light | flip"), "{err}");
    assert_eq!(compare(&broken, 1).unwrap_err().kind, ErrorKind::Limit);
}

#[test]
fn passing_properties_and_scenarios_can_still_hide_a_breaking_change() {
    let account = include_str!("../examples/account.zin");
    let ledger = include_str!("../examples/ledger.zin");
    for (source, changed, prefix, refused) in [
        (
            account,
            account.replacen(
                "only when status is open",
                "only when status is open\n  only when not (balance is 1 and amount is 2)",
                1,
            ),
            "deposit(1)",
            "deposit(2)",
        ),
        (
            ledger,
            ledger.replace("holds at most 2", "holds at most 1"),
            "pay(p1)",
            "pay(p2)",
        ),
    ] {
        let baseline = parse(source).unwrap();
        let candidate = parse(&changed).unwrap();
        verify(&baseline).unwrap();
        verify(&candidate).unwrap();
        let err = refine(&baseline, &candidate, &Default::default()).unwrap_err();
        assert_eq!(err.kind, ErrorKind::Violation);
        assert!(
            err.message.contains(&format!("{prefix} | {prefix}")),
            "{err}"
        );
        assert!(
            err.message.contains(&format!("concrete rejects {refused}")),
            "{err}"
        );
    }
}

#[test]
fn checks_initial_state_acceptance_refusals_and_hidden_observations() {
    for (change, message) in [
        (
            CONCRETE.replace(
                "lit: boolean initially false",
                "lit: boolean initially true",
            ),
            "abstract on",
        ),
        (
            CONCRETE.replace("only when not lit", "only when phase"),
            "concrete rejects flip",
        ),
        (
            CONCRETE.replace("  only when not lit\n", ""),
            "concrete accepts flip",
        ),
        (
            CONCRETE.replace("phase becomes not phase", "lit becomes true"),
            "(stutter) | poll",
        ),
    ] {
        let err = compare(&change, 20).unwrap_err();
        assert_eq!(err.kind, ErrorKind::Violation);
        assert!(err.message.contains("paired witness"), "{}", err.message);
        assert!(err.message.contains(message), "{}", err.message);
    }
}

#[test]
fn cli_compares_same_spec_and_rejects_bad_mapping() {
    let run = |extra: &[&str]| {
        let mut args = vec!["refine", "examples/account.zin", "examples/account.zin"];
        args.extend_from_slice(extra);
        zin::cli::run(&args.into_iter().map(str::to_owned).collect::<Vec<_>>())
    };
    let same = run(&["--max-pairs", "22"]);
    assert_eq!(same.code, 0, "{}", same.stderr);
    assert!(same.stdout.contains("22 reachable state pairs"));
    assert_eq!(run(&["--field", "typo=balance"]).code, 2);
    for limit in ["0", "1", "21", "-1", "many"] {
        let out = run(&["--max-pairs", limit]);
        assert_eq!(out.code, 2, "{limit}");
        assert!(out.stdout.is_empty());
    }
    assert_eq!(run(&["--max-pairs", "1", "--max-pairs", "100"]).code, 2);
    assert_eq!(run(&["--field", "balance=status"]).code, 2);
    assert_eq!(run(&["--action", "close=reopen"]).code, 2);
    assert_eq!(
        run(&["--action", "close=close", "--action", "close=close"]).code,
        2
    );
}

#[test]
fn actors_and_complete_signatures_must_match_even_for_disabled_actions() {
    let old = "system \"A\"\nstate\n  on: boolean initially false\naction pulse(n: 1..2) by worker\n  only when on\n  on becomes false\n";
    let a = parse(old).unwrap();
    for change in [
        old.replace("worker", "admin"),
        old.replace(" by worker", ""),
        old.replace("n: 1..2", "m: 1..2"),
        old.replace("1..2", "1..1"),
        old.replace("1..2", "1..3"),
    ] {
        let b = parse(&change).unwrap();
        verify(&b).unwrap();
        let err = refine(&a, &b, &Default::default()).unwrap_err();
        assert_eq!(err.kind, ErrorKind::Spec, "{err}");
        assert!(err.message.contains("pulse"), "{err}");
    }
}

#[test]
fn parameter_names_map_even_when_order_changes_and_extra_calls_are_rejected() {
    let contract = "system \"Pair\"\nstate\n  mark: 0..2 initially 0\naction put(x: 0..1, y: 1..2)\n  mark becomes y\n";
    let reordered = contract.replace("x: 0..1, y: 1..2", "y: 1..2, x: 0..1");
    let a = parse(contract).unwrap();
    let options = RefinementOptions::default();
    assert!(refine(&a, &parse(&reordered).unwrap(), &options).is_ok());
    let wider = reordered.replace("y: 1..2", "y: 0..2");
    let err = refine(&a, &parse(&wider).unwrap(), &options).unwrap_err();
    assert!(
        err.message
            .contains("outside the abstract action signature"),
        "{}",
        err.message
    );
}

#[test]
fn nested_set_members_survive_a_change_in_declaration_order() {
    let source = r#"system "Colors"
type color is one of red, blue
state
  box: record(colors: set of color) initially {colors: set {}}
action paint
  box.colors becomes set {red, blue}
"#;
    let reordered = source.replace("one of red, blue", "one of blue, red");
    let compare =
        |a: &str, b: &str| refine(&parse(a).unwrap(), &parse(b).unwrap(), &Default::default());
    assert_eq!(compare(source, &reordered).unwrap().state_pairs, 2);
    let loss = reordered.replace("becomes set {red, blue}", "becomes set {red}");
    assert_eq!(
        compare(source, &loss).unwrap_err().kind,
        ErrorKind::Violation
    );
    let list = source
        .replace("set of color", "list of at most 2 color")
        .replace("set {}", "[]")
        .replace("set {red, blue}", "[red, blue]");
    assert_eq!(
        compare(&list, &list.replace("[red, blue]", "[blue, red]"))
            .unwrap_err()
            .kind,
        ErrorKind::Violation
    );
}

/// Each of the four (state, call) slots can refuse, go to 0, or go to 1.
/// A shortest distinguishing word visits at most four distinct state pairs
/// before its final call. Record all words through that length independently
/// of the checker's graph and product search.
#[test]
fn refinement_agrees_with_observing_every_short_word() {
    fn outcomes(
        table: &[[usize; 2]; 2],
        state: usize,
        depth: usize,
        out: &mut Vec<(usize, usize)>,
    ) {
        if depth == 4 {
            return;
        }
        for &next in &table[state] {
            out.push((depth + 1, next));
            outcomes(table, if next == 2 { state } else { next }, depth + 1, out);
        }
    }

    // Inclusion compares only words the concrete machine can finish.
    // Once a call is refused, no extension belongs to that language.
    fn accepted(table: &[[usize; 2]; 2], word: usize, depth: usize) -> Option<usize> {
        let mut state = 0;
        for bit in (0..depth).rev() {
            state = table[state][(word >> bit) & 1];
            if state == 2 {
                return None;
            }
        }
        Some(state)
    }

    let mut models = Vec::new();
    for code in 0..81 {
        let mut digits = code;
        let mut table = [[0; 2]; 2];
        for row in &mut table {
            for next in row {
                *next = digits % 3;
                digits /= 3;
            }
        }
        let mut source = String::from("system \"Two switches\"\nstate\n  q: 0..1 initially 0\n");
        for (call, name) in ["left", "right"].iter().enumerate() {
            let a = table[0][call];
            let b = table[1][call];
            source.push_str(&format!("action {name}\n  only when if q is 0 then {} else {}\n  q becomes if q is 0 then {} else {}\n", a != 2, b != 2, a.min(1), b.min(1)));
        }
        let mut signature = Vec::new();
        outcomes(&table, 0, 0, &mut signature);
        models.push((parse(&source).unwrap(), signature, table));
    }
    let inclusion = RefinementOptions {
        mode: RefinementMode::Inclusion,
        ..Default::default()
    };
    for (a, (contract, expected, old)) in models.iter().enumerate() {
        for (b, (concrete, actual, new)) in models.iter().enumerate() {
            let included = (1..=4).all(|depth| {
                (0..1 << depth).all(|word| {
                    accepted(new, word, depth)
                        .is_none_or(|value| accepted(old, word, depth) == Some(value))
                })
            });
            match refine(contract, concrete, &inclusion) {
                Ok(_) => assert!(included, "inclusion of {b} in {a} should fail"),
                Err(err) => {
                    assert_eq!(err.kind, ErrorKind::Violation, "{err}");
                    assert!(!included, "inclusion of {b} in {a}: {err}");
                }
            }

            let result = refine(contract, concrete, &Default::default());
            let shortest = expected
                .iter()
                .zip(actual)
                .filter(|(left, right)| left != right)
                .map(|((depth, _), _)| *depth)
                .min();
            if let Some(length) = shortest {
                let err = result.unwrap_err();
                assert_eq!(err.kind, ErrorKind::Violation, "tables {a}, {b}");
                // Every agreed call produces a step. A refusal mismatch
                // names the final attempted call in the diagnostic instead.
                let steps = err.message.matches("  ->  ").count();
                let refusal = err.message.contains(" rejects ");
                assert_eq!(
                    steps + usize::from(refusal),
                    length,
                    "tables {a}, {b}: {err}"
                );
            } else {
                assert!(result.is_ok(), "tables {a}, {b}: {result:?}");
            }
        }
    }
}

const ACCOUNT: &str = "system \"Account\"\nstate\n  balance: 0..4 initially 0\naction deposit\n  only when balance < 4\n  balance becomes balance + 1\naction withdraw\n  only when balance > 0\n  balance becomes balance - 1\n";
const LEDGER: &str = "system \"Ledger\"\nstate\n  credit: 0..4 initially 0\n  debit: 0..4 initially 0\n  audits: 0..2 initially 0\naction deposit\n  only when credit - debit < 3 and credit < 4\n  credit becomes credit + 1\naction withdraw\n  only when credit > debit\n  debit becomes debit + 1\naction audit\n  only when audits < 2\n  audits becomes audits + 1\n";

fn ledger(mode: RefinementMode, balance: &str, concrete: &str) -> zin::Result<zin::Refinement> {
    let mut options = RefinementOptions {
        mode,
        ..Default::default()
    };
    options.fields.insert("balance".into(), balance.into());
    refine(&parse(ACCOUNT)?, &parse(concrete)?, &options)
}

#[test]
fn inclusion_allows_refusing_more_where_equivalence_does_not() {
    let err = ledger(RefinementMode::Equivalence, "credit - debit", LEDGER).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Violation, "{err}");
    assert!(
        err.message
            .contains("concrete rejects deposit, but abstract accepts deposit"),
        "{err}"
    );
    let ok = ledger(RefinementMode::Inclusion, "credit - debit", LEDGER).unwrap();
    assert!(ok.state_pairs > 1);
}

#[test]
fn inclusion_still_rejects_a_call_the_contract_refuses() {
    let mut options = RefinementOptions {
        mode: RefinementMode::Inclusion,
        ..Default::default()
    };
    options.actions.insert("light".into(), "flip".into());
    options.fields.insert("on".into(), "lit".into());
    let looser = CONCRETE.replace("  only when not lit\n", "");
    let err = refine(
        &parse(CONTRACT).unwrap(),
        &parse(&looser).unwrap(),
        &options,
    )
    .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Violation, "{err}");
    assert!(
        err.message
            .contains("concrete accepts flip, but abstract rejects light"),
        "{err}"
    );
    let unchanged = refine(
        &parse(CONTRACT).unwrap(),
        &parse(CONCRETE).unwrap(),
        &options,
    );
    assert_eq!(unchanged.unwrap().state_pairs, 4);
}

#[test]
fn inclusion_compares_computed_observations() {
    let err = ledger(RefinementMode::Inclusion, "credit + debit", LEDGER).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Violation, "{err}");
    assert!(
        err.message
            .contains("concrete credit + debit is 2, but abstract balance is 0"),
        "{err}"
    );
    assert!(err.message.contains("withdraw | withdraw"), "{err}");
}

#[test]
fn a_computed_value_outside_the_abstract_type_is_a_mapping_error() {
    let err = ledger(RefinementMode::Inclusion, "debit - credit", LEDGER).unwrap_err();
    assert_eq!(err.kind.exit_code(), 2, "{err}");
    assert!(err.message.contains("is -1 in concrete state"), "{err}");
    assert!(err.message.contains("not an integer from 0 to 4"), "{err}");
    let fault = ledger(RefinementMode::Inclusion, "credit / debit", LEDGER).unwrap_err();
    assert_eq!(fault.kind.exit_code(), 2, "{fault}");
    assert!(fault.message.contains("division by zero"), "{fault}");
}

#[test]
fn a_computed_field_must_have_the_abstract_kind() {
    for (expr, wanted) in [
        ("credit > debit", "is a boolean"),
        ("credit +", "expected"),
        ("ghost + 1", "ghost"),
    ] {
        let err = ledger(RefinementMode::Inclusion, expr, LEDGER).unwrap_err();
        assert_eq!(err.kind.exit_code(), 2, "{expr}: {err}");
        assert!(err.message.contains(wanted), "{expr}: {err}");
    }
    let records = "system \"R\"\ntype Pair is a record\n  a: 0..1\n  b: 0..1\nstate\n  pair: Pair initially {a: 0, b: 0}\n";
    let mut options = RefinementOptions::default();
    options.fields.insert("pair".into(), "{a: 0, b: 0}".into());
    let err = refine(&parse(records).unwrap(), &parse(records).unwrap(), &options).unwrap_err();
    assert_eq!(err.kind.exit_code(), 2, "{err}");
}

#[test]
fn a_computed_mapping_hides_every_concrete_field_it_does_not_read() {
    let enums = "system \"S\"\nstate\n  status: one of open, closed initially open\naction close\n  only when status is open\n  status becomes closed\n";
    let concrete = "system \"T\"\nstate\n  stage: one of open, closing, closed initially open\n  seen: 0..3 initially 0\naction begin\n  stage goes from open to closing\naction close\n  stage goes from closing to closed\naction look\n  only when seen < 3\n  seen becomes seen + 1\n";
    let mut options = RefinementOptions {
        mode: RefinementMode::Inclusion,
        ..Default::default()
    };
    options.fields.insert(
        "status".into(),
        "if stage is closed then closed else open".into(),
    );
    let (abstract_spec, concrete_spec) = (parse(enums).unwrap(), parse(concrete).unwrap());
    let checked =
        refine(&abstract_spec, &concrete_spec, &options).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(checked.state_pairs, 12);
    options.mode = RefinementMode::Equivalence;
    let err = refine(&abstract_spec, &concrete_spec, &options).unwrap_err();
    assert!(
        err.message
            .contains("concrete rejects close, but abstract accepts close"),
        "{err}"
    );
}

#[test]
fn cli_takes_a_mode_and_an_expression_containing_equals() {
    let dir = std::env::temp_dir().join(format!("zin-refine-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let account = dir.join("account.zin");
    let ledger = dir.join("ledger.zin");
    std::fs::write(&account, ACCOUNT).unwrap();
    std::fs::write(&ledger, LEDGER).unwrap();
    let run = |extra: &[&str]| {
        let mut args = vec![
            "refine".to_owned(),
            account.display().to_string(),
            ledger.display().to_string(),
        ];
        args.extend(extra.iter().map(|s| (*s).to_owned()));
        zin::cli::run(&args)
    };
    let inclusion = run(&["--mode", "inclusion", "--field", "balance=credit - debit"]);
    assert_eq!(inclusion.code, 0, "{}", inclusion.stderr);
    assert!(inclusion.stdout.contains("by trace inclusion"));
    let equivalence = run(&["--field", "balance=credit - debit"]);
    assert_eq!(equivalence.code, 1, "{}", equivalence.stderr);
    let compared = run(&[
        "--mode",
        "inclusion",
        "--field",
        "balance=if credit <= debit then 0 else credit - debit",
    ]);
    assert_eq!(compared.code, 0, "{}", compared.stderr);
    assert_eq!(run(&["--mode", "both"]).code, 2);
    assert_eq!(
        run(&["--mode", "inclusion", "--mode", "equivalence"]).code,
        2
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A contract that promises the light comes on: `light` is fair, so the
/// abstract model proves `must reach on`.
const PROMISE: &str = "system \"Contract\"\nstate\n  on: boolean initially false\naction light\n  assume each call eventually runs if it stays enabled\n  only when not on\n  on becomes true\nmust reach\n  on\n";

fn refine_promise(concrete: &str, mode: RefinementMode) -> zin::Result<zin::Refinement> {
    let mut options = RefinementOptions {
        mode,
        ..Default::default()
    };
    options.actions.insert("light".into(), "flip".into());
    options.fields.insert("on".into(), "lit".into());
    refine(&parse(PROMISE)?, &parse(concrete)?, &options)
}

const FAIR_FLIP: &str = "system \"Concrete\"\nstate\n  lit: boolean initially false\n  phase: boolean initially false\naction flip\n  assume each call eventually runs if it stays enabled\n  only when not lit\n  lit becomes true\naction poll\n  phase becomes not phase\n";

#[test]
fn a_concrete_model_that_never_acts_breaks_an_abstract_must_reach() {
    // Inclusion lets the concrete model refuse light. Refusing it always is
    // a legal subset of the calls, but the light then never comes on.
    let refuses = FAIR_FLIP
        .replace("only when not lit", "only when not lit and lit")
        .replace("action poll\n  phase becomes not phase\n", "");
    let err = refine_promise(&refuses, RefinementMode::Inclusion).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Violation, "{err}");
    assert!(
        err.message
            .contains("concrete breaks abstract 'must reach on': the concrete system can stop before it happens"),
        "{err}"
    );
}

#[test]
fn a_concrete_loop_on_private_calls_breaks_an_abstract_must_reach_in_either_mode() {
    let unfair = FAIR_FLIP.replace(
        "  assume each call eventually runs if it stays enabled\n",
        "",
    );
    for mode in [RefinementMode::Equivalence, RefinementMode::Inclusion] {
        let err = refine_promise(&unfair, mode).unwrap_err();
        assert_eq!(err.kind, ErrorKind::Violation, "{err}");
        assert!(err.message.contains("can run forever"), "{mode:?}: {err}");
        let trace = err.trace.as_ref().expect("a lasso");
        assert!(trace.loop_from.is_some(), "{err}");
    }
}

#[test]
fn the_same_fairness_in_the_concrete_model_keeps_the_promise() {
    for mode in [RefinementMode::Equivalence, RefinementMode::Inclusion] {
        let checked = refine_promise(FAIR_FLIP, mode).unwrap();
        assert_eq!(checked.carried_rules, 1, "{mode:?}");
    }
}

#[test]
fn a_whenever_rule_is_carried_from_its_trigger_states() {
    let contract = "system \"Contract\"\nstate\n  on: boolean initially false\n  done: boolean initially false\naction light\n  only when not on\n  on becomes true\naction finish\n  assume each call eventually runs if it stays enabled\n  only when on and not done\n  done becomes true\nwhenever on\n  must reach done\n";
    let concrete = "system \"Concrete\"\nstate\n  on: boolean initially false\n  done: boolean initially false\n  phase: boolean initially false\naction light\n  only when not on\n  on becomes true\naction finish\n  only when on and not done\n  done becomes true\naction poll\n  phase becomes not phase\n";
    let options = RefinementOptions {
        mode: RefinementMode::Inclusion,
        ..Default::default()
    };
    let err = refine(
        &parse(contract).unwrap(),
        &parse(concrete).unwrap(),
        &options,
    )
    .unwrap_err();
    assert!(
        err.message
            .contains("concrete breaks abstract 'whenever on must reach done'"),
        "{err}"
    );
    let trace = err.trace.as_ref().expect("a lasso");
    assert!(
        trace.steps.iter().any(|step| step.call == "light"),
        "the run must first make the trigger true: {err}"
    );
    let fair = concrete.replace(
        "action finish\n",
        "action finish\n  assume each call eventually runs if it stays enabled\n",
    );
    assert_eq!(
        refine(&parse(contract).unwrap(), &parse(&fair).unwrap(), &options)
            .unwrap()
            .carried_rules,
        1
    );
}

#[test]
fn the_concrete_model_may_stop_only_where_the_contract_allows() {
    let contract = "system \"Contract\"\nstate\n  on: boolean initially false\naction light\n  only when not on\n  on becomes true\nmay stop only when on\n";
    let refuses = "system \"Concrete\"\nstate\n  on: boolean initially false\naction light\n  only when not on and on\n  on becomes true\n";
    let options = RefinementOptions {
        mode: RefinementMode::Inclusion,
        ..Default::default()
    };
    let err = refine(
        &parse(contract).unwrap(),
        &parse(refuses).unwrap(),
        &options,
    )
    .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Violation, "{err}");
    assert!(
        err.message.contains(
            "the concrete model stops where abstract 'may stop only when on' does not hold"
        ),
        "{err}"
    );
    let same = refine(
        &parse(contract).unwrap(),
        &parse(contract).unwrap(),
        &options,
    )
    .unwrap();
    assert_eq!(same.carried_rules, 1);
}

#[test]
fn a_contract_without_progress_rules_lets_the_concrete_model_refuse_everything() {
    // Inclusion is about what a run may do. A contract that promises no
    // progress is kept by a model that does nothing, and the count says so.
    let refuses = CONCRETE
        .replace("only when not lit", "only when not lit and lit")
        .replace("action poll\n  phase becomes not phase\n", "");
    let mut options = RefinementOptions {
        mode: RefinementMode::Inclusion,
        ..Default::default()
    };
    options.actions.insert("light".into(), "flip".into());
    options.fields.insert("on".into(), "lit".into());
    let checked = refine(
        &parse(CONTRACT).unwrap(),
        &parse(&refuses).unwrap(),
        &options,
    )
    .unwrap();
    assert_eq!(checked.carried_rules, 0);
}

#[test]
fn the_stop_rule_is_only_read_at_concrete_stops() {
    // At n = 0 the expression is undefined, but the model must move.
    let model = r#"system "Partial"
state
  n: 0..1 initially 0
action go
  n goes from 0 to 1
may stop only when 1 / n is 1
"#;
    let contract = parse(model).unwrap();
    let options = RefinementOptions {
        mode: RefinementMode::Inclusion,
        ..Default::default()
    };
    assert_eq!(
        refine(&contract, &contract, &options)
            .unwrap()
            .carried_rules,
        1
    );
    // If the concrete model stops early the same fault must be reported.
    let stopped = model
        .replace("  n goes from 0 to 1", "  only when false")
        .replace("may stop only when 1 / n is 1", "");
    let err = refine(&contract, &parse(&stopped).unwrap(), &options).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Model);
    assert!(err.message.contains("division by zero"));
    assert!(err.trace.unwrap().steps.is_empty());
}

#[test]
fn numeric_and_boolean_literals_are_computed_fields() {
    let contract = parse(
        "system \"Old\"\nstate\n  amount: 0..1 initially 0\n  ready: boolean initially true\n",
    )
    .unwrap();
    let concrete = parse("system \"New\"\nstate\n  x: boolean initially true\n").unwrap();
    let mut options = RefinementOptions::default();
    options.fields.insert("amount".into(), "0".into());
    options.fields.insert("ready".into(), "true".into());
    refine(&contract, &concrete, &options).unwrap();
    options.fields.insert("ready".into(), "false".into());
    assert_eq!(
        refine(&contract, &concrete, &options).unwrap_err().kind,
        ErrorKind::Violation
    );
}

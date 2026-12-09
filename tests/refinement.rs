use zin::{ErrorKind, RefinementOptions, parse, refine};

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
    assert_eq!(run(&[]).code, 0);
    assert_eq!(run(&["--field", "typo=balance"]).code, 2);
    assert_eq!(run(&["--max-pairs", "1"]).code, 2);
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
    fn outcomes(table: &[[usize; 2]; 2], state: usize, depth: usize, out: &mut Vec<usize>) {
        if depth == 0 {
            return;
        }
        for &next in &table[state] {
            out.push(next);
            outcomes(table, if next == 2 { state } else { next }, depth - 1, out);
        }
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
        outcomes(&table, 0, 4, &mut signature);
        models.push((parse(&source).unwrap(), signature));
    }
    for (a, (contract, expected)) in models.iter().enumerate() {
        for (b, (concrete, actual)) in models.iter().enumerate() {
            let result = refine(contract, concrete, &Default::default());
            if actual == expected {
                assert!(result.is_ok(), "tables {a}, {b}: {result:?}");
            } else {
                assert_eq!(
                    result.unwrap_err().kind,
                    ErrorKind::Violation,
                    "tables {a}, {b}"
                );
            }
        }
    }
}

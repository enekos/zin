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

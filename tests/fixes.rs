use zin::{Error, parse, parse_file, verify};

fn failure(source: &str) -> Error {
    parse(source).and_then(|spec| verify(&spec)).unwrap_err()
}

/// The replacement and replaced columns of each fix.
fn fixes(error: &Error) -> Vec<(String, usize, usize, usize)> {
    error
        .fixes()
        .map(|fix| {
            (
                fix.replacement.clone(),
                fix.span.line,
                fix.span.column,
                fix.span.end_column,
            )
        })
        .collect()
}

fn fix(
    replacement: &str,
    line: usize,
    column: usize,
    end: usize,
) -> Vec<(String, usize, usize, usize)> {
    vec![(replacement.to_owned(), line, column, end)]
}

const ORDERS: &str = "system \"Orders\"
type phase is one of pending, paid, shipped
type customer is one of ann, ben
type order is a record
  status: phase
  items: 0..2
state
  status: phase initially pending
  pendnig: 0..2 initially 0
  orders: map from customer to order initially map {each: {status: pending, items: 0}}
  seen: set of customer initially set {}
";

#[test]
fn unknown_names_suggest_the_closest_declared_name() {
    let cases = [
        // An enum value where the field's type wants one.
        (
            "action pay\n  only when status is pendng\n",
            fix("pending", 13, 23, 29),
        ),
        // A state field.
        (
            "action pay\n  only when stauts is pending\n",
            fix("status", 13, 13, 19),
        ),
        // A parameter.
        (
            "action pay(c: customer)\n  only when orders[cc].items is 1\n",
            fix("c", 13, 20, 22),
        ),
        // A map.
        (
            "action pay(c: customer)\n  only when oders[c].items is 1\n",
            fix("orders", 13, 13, 18),
        ),
        // A record member.
        (
            "action pay(c: customer)\n  only when orders[c].stats is paid\n",
            fix("status", 13, 23, 28),
        ),
        // The type a quantifier ranges over.
        (
            "always every c in custmer satisfies (orders[c].items <= 2)\n",
            fix("customer", 12, 19, 26),
        ),
        // A quoted enum value.
        (
            "action pay\n  only when status is \"paied\"\n",
            fix("\"paid\"", 13, 23, 30),
        ),
        // A record literal's member.
        (
            "action pay(c: customer)\n  orders[c] becomes {stauts: paid, items: 0}\n",
            fix("status", 13, 22, 28),
        ),
        // A map literal's key.
        (
            "always orders is map {ann: {status: pending, items: 0}, bn: {status: pending, items: 0}}\n",
            fix("ben", 12, 57, 59),
        ),
        // A scenario's action and parameter.
        (
            "action pay\n  status becomes paid\nscenario \"S\"\n  ppay\n",
            fix("pay", 15, 3, 7),
        ),
        (
            "action pay(c: customer)\n  status becomes paid\nscenario \"S\"\n  pay(cc: ann)\n",
            fix("c", 15, 7, 9),
        ),
    ];
    for (tail, expected) in cases {
        let error = failure(&format!("{ORDERS}{tail}"));
        assert_eq!(error.code(), "name.unknown", "{tail}: {error}");
        assert_eq!(fixes(&error), expected, "{tail}: {}", error.report());
    }
}

#[test]
fn unknown_type_names_in_declarations_suggest_declared_types() {
    let source = "system \"T\"\ntype worker is one of ann, ben\nstate\n  busy: map from wroker to boolean initially map {each: false}\n";
    let error = failure(source);
    assert_eq!(error.code(), "name.unknown");
    assert_eq!(fixes(&error), fix("worker", 4, 18, 24));
    let source = "system \"T\"\ntype worker is one of ann, ben\nstate\n  on: set of wroker initially set {}\n";
    assert_eq!(fixes(&failure(source)), fix("worker", 4, 14, 20));
    let source =
        "system \"T\"\ntype worker is one of ann, ben\nstate\n  who: wroker initially ann\n";
    assert_eq!(fixes(&failure(source)), fix("worker", 4, 8, 14));
}

#[test]
fn suggestions_fit_the_type_the_context_needs() {
    // `pending` and the integer field `pendnig` are both one edit from `pendng`.
    let error = failure(&format!(
        "{ORDERS}action pay\n  only when status is pendng\n"
    ));
    assert_eq!(fixes(&error), fix("pending", 13, 23, 29));
    let error = failure(&format!("{ORDERS}action pay\n  only when 1 is pendng\n"));
    assert_eq!(fixes(&error), fix("pendnig", 13, 18, 24));
}

#[test]
fn equally_close_names_are_all_offered_in_order() {
    let error = failure(
        "system \"T\"\nstate\n  pad: boolean initially false\n  pod: boolean initially false\nalways pid or true\n",
    );
    assert_eq!(
        fixes(&error),
        [("pad".to_owned(), 5, 8, 11), ("pod".to_owned(), 5, 8, 11)]
    );
}

#[test]
fn nothing_is_suggested_when_no_name_is_close() {
    let error = failure(&format!(
        "{ORDERS}action pay\n  only when status is delivered\n"
    ));
    assert_eq!(error.code(), "name.unknown");
    assert_eq!(error.fixes().count(), 0);
    assert!(
        !error.report().to_string().contains("hint"),
        "{}",
        error.report()
    );
}

#[test]
fn a_fix_is_not_placed_where_its_target_is_ambiguous() {
    // The misspelled type appears twice in the statement the error covers.
    let error = failure(
        "system \"T\"\ntype worker is one of ann, ben\nstate\n  busy: map from wroker to map from wroker to boolean initially map {each: map {ann: false, ben: false}}\n",
    );
    assert_eq!(error.code(), "name.unknown");
    assert_eq!(error.fixes().count(), 0);
    assert!(
        error
            .report()
            .to_string()
            .contains("hint: did you mean `worker`?")
    );
}

#[test]
fn the_report_shows_the_fixed_line_and_where_to_read_more() {
    let error = failure(&format!(
        "{ORDERS}action pay\n  only when status is pendng   # typo\n"
    ));
    assert_eq!(
        error.report().to_string(),
        "line 13: unknown name pendng; declare it or use a quoted enum value\n  hint: did you mean `pending`?\n    13 |   only when status is pending   # typo\n       |                       ^^^^^^^\n  = see: zin explain name.unknown"
    );
    // The first line is the error's own message, unchanged.
    assert_eq!(
        error.to_string(),
        "line 13: unknown name pendng; declare it or use a quoted enum value"
    );
}

#[test]
fn fixes_point_into_the_included_file_that_holds_the_name() {
    let dir = scratch("includes");
    std::fs::create_dir_all(dir.join("parts")).unwrap();
    std::fs::write(
        dir.join("main.zin"),
        "include \"parts/types.zin\"\ninclude \"parts/acount.zin\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("parts/types.zin"), "").unwrap();
    std::fs::write(
        dir.join("parts/account.zin"),
        "system \"A\"\nstate\n  open: boolean initially flase\n",
    )
    .unwrap();
    let error = parse_file(dir.join("main.zin")).unwrap_err();
    assert_eq!(fixes(&error), fix("\"parts/account.zin\"", 2, 9, 27));
    assert!(error.fixes().all(|fix| fix.span.file.ends_with("main.zin")));

    std::fs::write(dir.join("main.zin"), "include \"parts/account.zin\"\n").unwrap();
    let error = parse_file(dir.join("main.zin"))
        .and_then(|spec| verify(&spec))
        .unwrap_err();
    assert_eq!(fixes(&error), fix("false", 3, 27, 32));
    assert!(
        error
            .fixes()
            .all(|fix| fix.span.file.ends_with("account.zin"))
    );
}

#[test]
fn check_reports_fixes_as_json() {
    let dir = scratch("json");
    let path = dir.join("orders.zin");
    std::fs::write(
        &path,
        format!("{ORDERS}action pay\n  only when status is pendng\n"),
    )
    .unwrap();
    let output = zin::cli::run(&args(&[
        "check",
        "--format",
        "json",
        path.to_str().unwrap(),
    ]));
    assert_eq!(output.code, 2);
    let json = zin::Json::parse(&output.stdout).unwrap();
    let Some(zin::Json::Array(results)) = json.get("results") else {
        panic!("{}", output.stdout);
    };
    let Some(zin::Json::Array(fixes)) = results[0].get("error").and_then(|e| e.get("fixes")) else {
        panic!("{}", output.stdout);
    };
    assert_eq!(fixes.len(), 1);
    assert_eq!(
        fixes[0].get("replacement").and_then(zin::Json::as_str),
        Some("pending")
    );
    assert_eq!(
        fixes[0].get("label").and_then(zin::Json::as_str),
        Some("did you mean `pending`?")
    );
    let span = fixes[0].get("span").unwrap();
    for (key, value) in [("line", 13), ("column", 23), ("end_column", 29)] {
        assert_eq!(span.get(key), Some(&zin::Json::Int(value)), "{key}");
    }
}

#[test]
fn check_fix_applies_single_fixes_until_the_specification_checks() {
    let dir = scratch("fix");
    let path = dir.join("orders.zin");
    let broken =
        format!("{ORDERS}action pay\r\n  only when stauts is pendng\r\n  status becomes piad\r\n");
    std::fs::write(&path, &broken).unwrap();
    let output = zin::cli::run(&args(&["check", "--fix", path.to_str().unwrap()]));
    assert_eq!(output.code, 0, "{}{}", output.stdout, output.stderr);
    let fixed = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        fixed,
        format!("{ORDERS}action pay\r\n  only when status is pending\r\n  status becomes paid\r\n")
    );
    assert_eq!(
        output.stdout.matches("fixed ").count(),
        3,
        "{}",
        output.stdout
    );
    assert!(
        output.stdout.contains(":13:13: stauts -> status"),
        "{}",
        output.stdout
    );
}

#[test]
fn check_fix_leaves_alternatives_to_the_author() {
    let dir = scratch("alternatives");
    let path = dir.join("pads.zin");
    let source = "system \"T\"\nstate\n  pad: boolean initially false\n  pod: boolean initially false\nalways pid or true\n";
    std::fs::write(&path, source).unwrap();
    let output = zin::cli::run(&args(&["check", "--fix", path.to_str().unwrap()]));
    assert_eq!(output.code, 2);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    assert!(
        output.stderr.contains("hint: did you mean `pad`?"),
        "{}",
        output.stderr
    );
    assert!(
        output.stderr.contains("hint: did you mean `pod`?"),
        "{}",
        output.stderr
    );
    let output = zin::cli::run(&args(&["check", "--fix", "-"]));
    assert_eq!(output.code, 2);
    assert!(
        output.stderr.contains("--fix needs files"),
        "{}",
        output.stderr
    );
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|arg| (*arg).to_owned()).collect()
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("zin-fixes-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

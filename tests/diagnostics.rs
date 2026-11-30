use zin::{Error, parse, verify};

fn failure(source: &str) -> Error {
    parse(source).and_then(|spec| verify(&spec)).unwrap_err()
}

fn at(error: &Error) -> (usize, usize, usize) {
    let span = error.source_span().expect("located error");
    (span.line, span.column, span.end_column)
}

const WORKERS: &str = "system \"Workers\"
type worker is one of ann, ben
state
  busy: map from worker to boolean initially map {each: false}
";

#[test]
fn an_unknown_name_points_at_its_own_occurrence() {
    let source = format!(
        "{WORKERS}action start(v: worker)\n  only when some w in worker satisfies (busy[w]) or busy[w]\n  busy[v] becomes true\n"
    );
    let error = failure(&source);
    assert_eq!(error.code(), "name.unknown");
    assert!(error.message.contains("unknown name w"), "{error}");
    // `w` also appears as the bound variable and inside the quantifier.
    assert_eq!(at(&error), (6, 58, 59));
    assert_eq!(error.line, Some(6));
}

#[test]
fn an_unknown_map_points_at_the_map_name() {
    let error = failure(&format!(
        "{WORKERS}action start(w: worker)\n  only when not busy[w] and not idle[w]\n"
    ));
    assert_eq!(error.code(), "name.unknown");
    assert_eq!(at(&error), (6, 33, 37));
}

#[test]
fn type_mismatches_cover_the_statement() {
    let error = failure(&format!(
        "{WORKERS}action start(w: worker)\n  only when busy[w] and 1\n"
    ));
    assert_eq!(error.code(), "type.mismatch");
    assert_eq!(at(&error), (6, 13, 26));
    let error = failure(&format!(
        "{WORKERS}action start(w: worker)\n  busy[w] becomes 1   # wrong kind\n"
    ));
    assert_eq!(error.code(), "type.mismatch");
    assert_eq!(at(&error), (6, 3, 7));
}

#[test]
fn syntax_errors_point_at_the_offending_token() {
    let error = failure(&format!(
        "{WORKERS}action start(w: worker)\n  only when busy[w] and )\n"
    ));
    assert_eq!(error.code(), "spec");
    assert_eq!(at(&error), (6, 25, 26));
    let error = failure("system \"T\"\nstate\n  n: 0..1 initially \"open\n");
    assert!(error.message.contains("unterminated"), "{error}");
    assert_eq!(at(&error), (3, 21, 26));
}

#[test]
fn a_statement_without_a_token_is_highlighted_whole() {
    let error = failure(
        "system \"T\"\nstate\n  n: 0..1 initially 0\nexplore at most 0 states   # too few\n",
    );
    assert_eq!(at(&error), (4, 1, 25));
}

#[test]
fn conflicting_declarations_report_both_sites() {
    let error = failure(
        "system \"Room\"\ncomponent Lamp\n  state\n    on: boolean initially false\n    x: boolean initially false\n    on: boolean initially true\n",
    );
    assert_eq!(error.code(), "component.field_conflict");
    assert_eq!(at(&error), (6, 5, 7));
    let related = error.related_span().unwrap();
    assert_eq!(
        (related.line, related.column, related.end_column),
        (4, 5, 7)
    );
    assert!(
        error.to_string().ends_with("(first declared on line 4)"),
        "{error}"
    );
}

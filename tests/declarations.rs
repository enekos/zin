use zin::{parse, verify};

#[test]
fn named_types_and_initializers_form_one_declaration() {
    let source = r#"system "Work"
type Stage is one of
  ready
  active(attempt: 1..2)
type Worker is a record
  stage: Stage
  retries: -1..2
state
  worker: Worker
    initially {stage: ready,
               retries: -1}
always worker is {stage: ready, retries: -1}
"#;
    verify(&parse(source).unwrap()).unwrap();
    let error = parse(&source.replace("retries: -1}", "retries: @}")).unwrap_err();
    let at = error.source_span().unwrap();
    assert_eq!((at.line, at.column), (11, 25));
}

#[test]
fn the_revised_grammar_rejects_superseded_spellings() {
    let header = "system \"Light\"\nstate\n  on: boolean initially false\n";
    for old in [
        "initially\n  on is false",
        "action press\n  requires not on",
        "fair action press\n  on becomes true",
        "terminal when on",
        "sometimes on",
        "eventually on",
        "scenario \"Busy\"\n  reject press",
        "action press(x is a boolean)\n  on becomes x",
        "always on equals true",
    ] {
        assert!(parse(&format!("{header}{old}\n")).is_err(), "{old}");
    }
}

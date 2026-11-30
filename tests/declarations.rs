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

#[test]
fn superseded_operators_say_what_to_write_instead() {
    let header = "system \"Light\"\nstate\n  on: boolean initially false\n";
    for (old, hint) in [
        ("always on == true", "'is' tests that two values are equal"),
        ("always on != true", "'is not'"),
        ("always on = true", "'is'"),
        ("always !on", "'not'"),
    ] {
        let error = parse(&format!("{header}{old}\n")).unwrap_err();
        assert!(error.message.contains(hint), "{old}: {error}");
    }
}

#[test]
fn only_the_words_the_grammar_uses_are_reserved() {
    let source = r#"system "Words"
state
  equals: 0..1 initially 0
  plus: 0..1 initially 0
  of: 0..1 initially 0
  eventually: boolean initially false
action minus(times: 0..1, divided: 0..1)
  equals becomes times
  plus becomes divided
always of is 0 and not eventually
"#;
    verify(&parse(source).unwrap()).unwrap();
    for word in ["matches", "each", "in"] {
        let error = parse(&source.replace("plus", word)).unwrap_err();
        assert!(error.message.contains(word), "{word}: {error}");
    }
}

#[test]
fn a_fairness_assumption_reads_the_same_however_it_is_spaced() {
    let source = r#"system "Light"
state
  on: boolean initially false
action press
  assume each call eventually runs if it stays enabled
  only when not on
  on becomes true
must reach on
"#;
    verify(&parse(source).unwrap()).unwrap();
    verify(&parse(&source.replace("eventually runs", "eventually  runs")).unwrap()).unwrap();
    let error = parse(&source.replace("it stays enabled", "it likes")).unwrap_err();
    assert!(
        error
            .message
            .contains("'assume each call eventually runs if it stays enabled'"),
        "{error}"
    );
}

#[test]
fn a_field_cannot_take_the_name_of_an_enum_case() {
    let source = r#"system "Desk"
state
  phase: one of idle, busy initially idle
  busy: boolean initially false
always not busy
"#;
    let error = parse(source).and_then(|s| verify(&s)).unwrap_err();
    assert!(
        error
            .message
            .contains("state busy conflicts with the enum case of the same name"),
        "{error}"
    );
    verify(
        &parse(
            &source
                .replace("busy", "occupied")
                .replace("idle, occupied", "idle, busy"),
        )
        .unwrap(),
    )
    .unwrap();
}

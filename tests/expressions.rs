use zin::{parse, verify};

const MODEL: &str = r#"system "Collections"
type Person is one of ann, ben
type Phase is one of
  idle
  working(step: 1..2)
type Entry is a record
  phase: Phase
state
  entries: map from Person to Entry initially map {each: {phase: idle}}
  seen: set of Person initially set {}
  recent: list of at most 2 Person initially []
action enter(p: Person)
  only when p not in seen
  seen becomes seen.add(p)
  entries[p].phase becomes working(step: 1)
  recent becomes recent.remove_all(p).append(p)
action reset
  entries[each].phase becomes idle
always count(p in Person where p in seen) is recent.size()
can reach entries[ann].phase matches working
scenario "Two arrivals"
  enter(ann)
  expect entries[ann].phase.step is 1
  enter(ben)
  expect recent.first() is ann and recent.last() is ben
"#;

#[test]
fn paths_collections_counts_and_payloads() {
    verify(&parse(MODEL).unwrap()).unwrap();
    for (from, to) in [
        ("seen.add(p)", "seen.append(p)"),
        ("recent.remove_all(p)", "recent.add(p)"),
        ("seen.add(p)", "seen.union(p)"),
        ("entries[p].phase", "entries[p].missing"),
    ] {
        assert!(
            parse(&MODEL.replace(from, to))
                .and_then(|s| verify(&s))
                .is_err()
        );
    }
}

#[test]
fn whole_value_equality_and_case_tests_have_distinct_meanings() {
    for (from, to) in [
        ("matches working", "is working"),
        ("matches working", "matches unrelated"),
        ("recent.size()", "recent.length()"),
    ] {
        assert!(
            parse(&MODEL.replace(from, to))
                .and_then(|s| verify(&s))
                .is_err()
        );
    }
    let source = MODEL.replace("working(step: 1)", "\"working\"(step: 1)");
    verify(&parse(&source).unwrap()).unwrap();
}

fn rejection(from: &str, to: &str) -> String {
    parse(&MODEL.replace(from, to))
        .and_then(|s| verify(&s))
        .unwrap_err()
        .message
}

#[test]
fn a_case_test_reads_the_same_on_a_plain_enumeration() {
    let source = r#"system "Door"
state
  door: one of open, closed initially closed
action toggle
  door becomes if door matches open then closed else open
always door matches open or door matches closed
can reach door matches open
"#;
    verify(&parse(source).unwrap()).unwrap();
    let error = parse(&source.replace("matches open or", "matches ajar or"))
        .and_then(|s| verify(&s))
        .unwrap_err();
    assert!(error.message.contains("ajar"), "{error}");
    let error = parse(&source.replace("can reach door", "can reach 1"))
        .and_then(|s| verify(&s))
        .unwrap_err();
    assert!(
        error
            .message
            .contains("'matches' tests which case a 'one of' value is in, and this is a number"),
        "{error}"
    );
}

#[test]
fn a_wrong_method_call_names_the_methods_that_fit() {
    for (from, to, expected) in [
        (
            "seen.add(p)",
            "seen.append(p)",
            "a set has no append; its methods are size(), add(x), remove(x), union(x), difference(x)",
        ),
        (
            "recent.remove_all(p)",
            "recent.add(p)",
            "a list has no add; its methods are size(), first(), last(), rest(), remove(x), append(x), remove_all(x)",
        ),
        ("recent.size()", "recent.length()", "size"),
        (
            "recent.size()",
            "recent.size(1)",
            "size takes no argument: write size()",
        ),
        ("seen.add(p)", "seen.add()", "add(x)"),
        ("seen.add(p)", "seen.union(p)", "union combines"),
        (
            "recent.size()",
            "recent.size",
            "a method is called as recent.size()",
        ),
        (
            "p not in seen",
            "p not in p",
            "'in' needs a set or a list on its right",
        ),
    ] {
        let message = rejection(from, to);
        assert!(message.contains(expected), "{to}: {message}");
    }
}

#[test]
fn nested_quantifiers_are_bounded_by_the_combinations_they_visit() {
    let source = |top: usize| {
        format!(
            "system \"Nest\"\ntype N is 0..{top}\nstate\n  n: 0..1 initially 0\nalways every a in N satisfies (every b in N satisfies (every c in N satisfies (a + b + c + 1 >= n)))\naction step\n  n becomes 1\n"
        )
    };
    assert!(zin::verify(&zin::parse(&source(99)).unwrap()).is_ok());
    let error = zin::verify(&zin::parse(&source(999)).unwrap()).unwrap_err();
    assert!(error.message.contains("nested quantifiers"), "{error}");
}

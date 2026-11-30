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
        ("recent.remove_all(p)", "recent.remove(p)"),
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

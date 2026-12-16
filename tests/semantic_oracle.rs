//! The expected results come from tests/oracles/ThreeStates.lean.
use zin::{ErrorKind, State, Value, check_induction, parse, verify};

fn position(state: &State) -> u32 {
    let Value::Integer(q) = state["q"] else {
        panic!("expected an integer state")
    };
    u32::try_from(q).unwrap()
}

fn step(code: u32, state: u32) -> u32 {
    (code >> (2 * state)) & 3
}

fn specification(code: u32) -> String {
    // Digit 3 disables the call. Its placeholder assignment is unreachable.
    let [a, b, c] = [0, 1, 2].map(|s| step(code, s));
    format!(
        "system \"Three states\"\nstate\n  q: 0..2 initially 0\naction tick\n  only when if q is 0 then {} else if q is 1 then {} else {}\n  q becomes if q is 0 then {} else if q is 1 then {} else {}\n",
        a != 3,
        b != 3,
        c != 3,
        a.min(2),
        b.min(2),
        c.min(2)
    )
}

fn predicate(mask: u32) -> String {
    let terms = (0..3)
        .filter(|s| mask & (1 << s) != 0)
        .map(|s| format!("q is {s}"))
        .collect::<Vec<_>>();
    if terms.is_empty() {
        "false".into()
    } else {
        terms.join(" or ")
    }
}

#[test]
fn verdicts_match_the_lean_finite_state_oracle() {
    let rows = include_str!("oracles/three-states.csv")
        .lines()
        .skip(1)
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 64);
    for (index, row) in rows.iter().enumerate() {
        let columns: Vec<u32> = row.split(',').map(|v| v.parse().unwrap()).collect();
        let &[code, reachable, closed] = columns.as_slice() else {
            panic!("invalid oracle row {row}")
        };
        assert_eq!(code as usize, index);
        let source = specification(code);
        for mask in 0..8 {
            let goal = predicate(mask);
            let safety = if mask % 2 == 0 {
                format!("never not ({goal})")
            } else {
                format!("always {goal}")
            };
            let run = |property: &str| verify(&parse(&format!("{source}{property}\n")).unwrap());
            let safety_result = run(&safety);
            if reachable & !mask == 0 {
                let proof = check_induction(&safety_result.unwrap()).unwrap();
                assert_eq!(proof.well_typed_states, 3);
                assert_eq!(proof.satisfying_states, mask.count_ones() as usize);
                assert_eq!(
                    proof.holds(),
                    closed & (1 << mask) != 0,
                    "table {code}, {safety}"
                );
                if let Some(witness) = proof.counterexample {
                    let before = position(&witness.state);
                    let after = position(&witness.next.unwrap());
                    assert_eq!(witness.call, "tick");
                    assert_eq!(step(code, before), after);
                    assert_ne!(mask & (1 << before), 0);
                    assert_eq!(mask & (1 << after), 0);
                }
            } else {
                let failure = safety_result.unwrap_err();
                assert_eq!(failure.kind, ErrorKind::Violation);
                let witness = failure.trace.unwrap();
                let mut q = position(&witness.initial);
                assert_eq!(q, 0);
                for edge in witness.steps {
                    assert_eq!(edge.call, "tick");
                    q = step(code, q);
                    assert_eq!(q, position(&edge.state));
                }
                assert_eq!(mask & (1 << q), 0, "table {code}, {safety}");
            }
            // One deterministic call gives a unique maximal run, including deadlock.
            for operator in ["can reach", "must reach"] {
                let verdict = run(&format!("{operator} {goal}"))
                    .map(|_| ())
                    .map_err(|e| e.kind);
                let expected = if reachable & mask == 0 {
                    Err(ErrorKind::Violation)
                } else {
                    Ok(())
                };
                assert_eq!(verdict, expected, "table {code}, {operator} {goal}");
            }
        }
    }
}

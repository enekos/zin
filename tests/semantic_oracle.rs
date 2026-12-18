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

fn competing(code: u32, schedule: usize) -> String {
    let promise = [
        "",
        "  assume each call eventually runs if it stays enabled\n",
        "  assume each call eventually runs if enabled infinitely often\n",
    ];
    let mut source =
        String::from("system \"Competing\"\nstate\n  q: 0..2 initially 0\nmust reach q is 2\n");
    for (i, (name, kind)) in [("left", schedule % 3), ("right", schedule / 3)]
        .into_iter()
        .enumerate()
    {
        let [a, b] = [0, 1].map(|s| step(code, 2 * s + i as u32));
        source.push_str(&format!(
            "action {name}\n{}  only when q < 2\n  only when if q is 0 then {} else {}\n  q becomes if q is 0 then {} else {}\n",
            promise[kind], a != 3, b != 3, a.min(2), b.min(2)
        ));
    }
    source
}

fn replay(code: u32, schedule: usize, trace: zin::Trace) {
    let mut q = position(&trace.initial);
    assert_eq!(q, 0);
    let mut path = Vec::new();
    for edge in trace.steps {
        let call = match edge.call.as_str() {
            "left" => 0,
            "right" => 1,
            _ => panic!("unexpected call"),
        };
        path.push((q, call));
        q = step(code, 2 * q + call);
        assert!(q < 2);
        assert_eq!(position(&edge.state), q);
    }
    if let Some(start) = trace.loop_from {
        let cycle = &path[start..];
        assert_eq!(cycle[0].0, q);
        for (i, kind) in [schedule % 3, schedule / 3].into_iter().enumerate() {
            let call = i as u32;
            if cycle.iter().any(|&(_, taken)| taken == call) {
                continue;
            }
            let disabled = |&(s, _)| step(code, 2 * s + call) == 3;
            match kind {
                1 => assert!(cycle.iter().any(disabled)),
                2 => assert!(cycle.iter().all(disabled)),
                _ => {}
            }
        }
    } else {
        assert_eq!([step(code, 2 * q), step(code, 2 * q + 1)], [3, 3]);
    }
}

#[test]
fn competing_calls_match_lean_and_every_bad_run_replays() {
    let rows = include_str!("oracles/fairness.csv").lines().skip(1);
    assert_eq!(rows.clone().count(), 256);
    for (code, row) in rows.enumerate() {
        let (table, mask) = row.split_once(',').unwrap();
        assert_eq!(table, code.to_string());
        let mask: usize = mask.parse().unwrap();
        for schedule in 0..9 {
            let source = competing(code as u32, schedule);
            let result = verify(&parse(&source).unwrap());
            assert_eq!(result.is_ok(), mask & (1 << schedule) != 0, "{source}");
            if let Err(failure) = result {
                assert_eq!(failure.kind, ErrorKind::Violation);
                replay(code as u32, schedule, failure.trace.unwrap());
            }
        }
    }
}

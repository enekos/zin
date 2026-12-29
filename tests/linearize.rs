use zin::ast::{ActionCall, CallArguments};
use zin::{ErrorKind, Json, Model, Monitor, check_history, check_history_reader, parse, verify};

const REJECT: &str = r#"system "Reject an application"
type recruiter is one of anna, ben
state
  rejected: boolean initially false
  emails: 0..2 initially 0
action reject(r: recruiter)
  only when not rejected
  rejected becomes true
  emails becomes emails + 1
always emails <= 1
"#;

const COUNTER: &str = r#"system "Counter"
state
  n: 0..2 initially 0
action inc
  only when n < 2
  n becomes n + 1
action dec
  only when n > 0
  n becomes n - 1
action reset
  n becomes 0
"#;

fn model(source: &str) -> Model {
    verify(&parse(source).unwrap()).unwrap().model
}

#[test]
fn concurrent_duplicate_acceptance_is_not_linearizable() {
    let history = r#"{"call":1,"action":"reject","args":["anna"]}
{"call":2,"action":"reject","args":["ben"]}
{"return":1,"outcome":"accepted"}
{"return":2,"outcome":"accepted"}
"#;
    let error = check_history(&model(REJECT), history).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Violation);
    assert!(
        error
            .message
            .contains("longest order that agrees (1 of 2 calls)"),
        "{error}"
    );
    assert!(
        error
            .message
            .contains("the implementation accepted it, but the specification rejects it"),
        "{error}"
    );
}

#[test]
fn overlapping_calls_may_take_effect_in_either_order() {
    let history = r#"{"call":1,"action":"reject","args":["anna"]}
{"call":2,"action":"reject","args":["ben"]}
{"return":2,"outcome":"accepted"}
{"return":1,"outcome":"rejected"}
{"final":{"emails":1,"rejected":true}}
"#;
    let report = check_history(&model(REJECT), history).unwrap();
    assert_eq!(
        (report.calls, report.overlapping, report.uncertain),
        (2, 1, 0)
    );
    assert_eq!(
        report.orders,
        [(
            String::new(),
            vec!["reject(ben)".to_string(), "reject(anna)".to_string()]
        )]
    );
}

#[test]
fn real_time_order_is_respected() {
    // Anna's call returned before Ben's started, so it must come first, and
    // the specification would have accepted it then.
    let history = r#"{"call":1,"action":"reject","args":["anna"]}
{"return":1,"outcome":"rejected"}
{"call":2,"action":"reject","args":["ben"]}
{"return":2,"outcome":"accepted"}
"#;
    let error = check_history(&model(REJECT), history).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Violation);
    assert!(error.message.contains("(0 of 2 calls)"), "{error}");
}

#[test]
fn a_call_that_never_returned_may_have_taken_effect() {
    let history = r#"{"call":"a","action":"reject","args":["anna"]}
{"call":"b","action":"reject","args":["ben"]}
{"return":"b","outcome":"rejected"}
{"final":{"emails":1}}
"#;
    let report = check_history(&model(REJECT), history).unwrap();
    assert_eq!(report.uncertain, 1);
    assert_eq!(report.orders[0].1, ["reject(anna)", "reject(ben)"]);

    // And it may not have: nothing happened at all.
    let nothing = r#"{"call":"a","action":"reject","args":["anna"]}
{"final":{"emails":0}}
"#;
    let report = check_history(&model(REJECT), nothing).unwrap();
    assert!(report.orders[0].1.is_empty());
}

#[test]
fn a_final_state_no_order_reaches_is_reported() {
    let history = r#"{"call":1,"action":"inc"}
{"return":1,"outcome":"accepted"}
{"final":{"n":2}}
"#;
    let error = check_history(&model(COUNTER), history).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Violation);
    assert!(
        error.message.contains("final state never matches"),
        "{error}"
    );
    assert!(
        error
            .message
            .contains("n is 2, but the specification says 1"),
        "{error}"
    );
}

#[test]
fn malformed_histories_are_usage_errors() {
    for (history, needle) in [
        (r#"{"return":1}"#, "returns before it starts"),
        (
            "{\"call\":1,\"action\":\"inc\"}\n{\"call\":1,\"action\":\"inc\"}",
            "starts twice",
        ),
        (r#"{"call":1,"action":"fly"}"#, "unknown action"),
        (r#"{"call":1.5,"action":"inc"}"#, "\"call\" must be"),
        (
            "{\"call\":1,\"action\":\"inc\"}\n{\"return\":1,\"outcome\":\"maybe\"}",
            "\"outcome\" must be",
        ),
        (
            "{\"final\":{\"n\":0}}\n{\"call\":1,\"action\":\"inc\"}",
            "must come last",
        ),
        (r#"{"hello":1}"#, "needs \"call\""),
    ] {
        let error = check_history(&model(COUNTER), history).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Usage, "{history}: {error}");
        assert!(error.message.contains(needle), "{history}: {error}");
    }
}

#[test]
fn keys_are_independent_instances() {
    // Two applications, each rejected by two recruiters at once: the first
    // key is fine, the second sent two emails.
    let history = r#"{"call":1,"key":"app-1","action":"reject","args":["anna"]}
{"call":2,"key":"app-1","action":"reject","args":["ben"]}
{"call":3,"key":"app-2","action":"reject","args":["anna"]}
{"call":4,"key":"app-2","action":"reject","args":["ben"]}
{"return":1,"outcome":"accepted"}
{"return":2,"outcome":"rejected"}
{"return":3,"outcome":"accepted"}
{"return":4,"outcome":"accepted"}
"#;
    let error = check_history(&model(REJECT), history).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Violation);
    assert!(error.message.starts_with("key app-2: "), "{error}");

    let fine = history.replace(
        r#"{"return":4,"outcome":"accepted"}"#,
        r#"{"return":4,"outcome":"rejected"}"#,
    );
    let report = check_history(&model(REJECT), &fine).unwrap();
    assert_eq!(report.calls, 4);
    // Calls of different keys never count as overlapping.
    assert_eq!(report.overlapping, 2);
    assert_eq!(report.orders.len(), 2);

    let finals = r#"{"call":1,"key":"a","action":"inc"}
{"return":1,"outcome":"accepted"}
{"final":{"n":1},"key":"a"}
{"final":{"n":0},"key":"b"}
"#;
    check_history(&model(COUNTER), finals).unwrap();
    let twice = "{\"final\":{\"n\":0},\"key\":\"b\"}\n{\"final\":{\"n\":0},\"key\":\"b\"}\n";
    let error = check_history(&model(COUNTER), twice).unwrap_err();
    assert!(
        error.message.contains("one \"final\" line per key"),
        "{error}"
    );
}

#[test]
fn the_search_gives_up_at_its_limit() {
    let mut history = String::new();
    for id in 0..12 {
        history.push_str(&format!("{{\"call\":{id},\"action\":\"reset\"}}\n"));
    }
    let error =
        check_history_reader(&model(COUNTER), history.as_bytes(), u64::MAX, 10).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit, "{error}");
}

#[test]
fn uncertain_calls_still_to_come_do_not_multiply_the_search() {
    // 100 uncertain calls one after another, then a call nothing explains.
    let mut history = String::new();
    for id in 0..100 {
        history.push_str(&format!(
            "{{\"call\":{id},\"action\":\"reset\"}}\n{{\"return\":{id},\"outcome\":\"unknown\"}}\n"
        ));
    }
    let limit = 1000;
    let passes =
        check_history_reader(&model(COUNTER), history.as_bytes(), u64::MAX, limit).unwrap();
    assert_eq!((passes.calls, passes.uncertain), (100, 100));

    history
        .push_str("{\"call\":100,\"action\":\"dec\"}\n{\"return\":100,\"outcome\":\"accepted\"}\n");
    let error =
        check_history_reader(&model(COUNTER), history.as_bytes(), u64::MAX, limit).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Violation, "{error}");
    assert!(error.message.contains("dec [call 100]"), "{error}");
}

// --- differential check against brute force --------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Outcome {
    Accepted,
    Rejected,
    Unknown,
}

struct Op {
    action: &'static str,
    start: usize,
    end: Option<usize>,
    outcome: Outcome,
}

fn random_history(rng: &mut Rng) -> (Vec<Op>, Option<i64>, String) {
    let count = 1 + rng.below(4) as usize;
    let actions = ["inc", "dec", "reset"];
    // Events: (op, is_return) in a random order that keeps each call before
    // its return.
    let mut pending: Vec<(usize, bool)> = (0..count).map(|op| (op, false)).collect();
    let returns: Vec<bool> = (0..count).map(|_| rng.below(5) != 0).collect();
    let mut events = Vec::new();
    while !pending.is_empty() {
        let pick = rng.below(pending.len() as u64) as usize;
        let (op, is_return) = pending.swap_remove(pick);
        events.push((op, is_return));
        if !is_return && returns[op] {
            pending.push((op, true));
        }
    }
    let mut ops: Vec<Op> = (0..count)
        .map(|_| Op {
            action: actions[rng.below(3) as usize],
            start: 0,
            end: None,
            outcome: Outcome::Unknown,
        })
        .collect();
    let mut text = String::new();
    for (position, (op, is_return)) in events.iter().enumerate() {
        if *is_return {
            let outcome = match rng.below(5) {
                0 => Outcome::Unknown,
                1 | 2 => Outcome::Rejected,
                _ => Outcome::Accepted,
            };
            ops[*op].end = Some(position);
            ops[*op].outcome = outcome;
            let word = match outcome {
                Outcome::Accepted => "accepted",
                Outcome::Rejected => "rejected",
                Outcome::Unknown => "unknown",
            };
            text.push_str(&format!("{{\"return\":{op},\"outcome\":\"{word}\"}}\n"));
        } else {
            ops[*op].start = position;
            text.push_str(&format!(
                "{{\"call\":{op},\"action\":\"{}\"}}\n",
                ops[*op].action
            ));
        }
    }
    let final_value = (rng.below(2) == 0).then(|| rng.below(3) as i64);
    if let Some(value) = final_value {
        text.push_str(&format!("{{\"final\":{{\"n\":{value}}}}}\n"));
    }
    (ops, final_value, text)
}

/// Every choice of which uncertain calls took effect, then every order of
/// the chosen calls that respects real time, tried directly.
fn brute_force(model: &Model, ops: &[Op], final_value: Option<i64>) -> bool {
    fn certain(op: &Op) -> bool {
        op.end.is_some() && op.outcome != Outcome::Unknown
    }
    fn search(
        ops: &[Op],
        chosen: &[usize],
        final_value: Option<i64>,
        used: &mut Vec<usize>,
        monitor: &Monitor,
    ) -> bool {
        if used.len() == chosen.len() {
            return final_value.is_none_or(|value| {
                monitor
                    .confirm(&[("n".to_string(), Json::Int(value))])
                    .is_ok()
            });
        }
        for &index in chosen {
            if used.contains(&index) {
                continue;
            }
            let op = &ops[index];
            let blocked = chosen.iter().any(|&other| {
                other != index
                    && !used.contains(&other)
                    && ops[other].end.is_some_and(|end| end < op.start)
            });
            if blocked {
                continue;
            }
            let mut next = monitor.clone();
            let call = ActionCall::new(op.action, CallArguments::Positional(Vec::new()));
            let accepted = op.outcome != Outcome::Rejected;
            if next.record(&call, accepted).is_err() {
                continue;
            }
            used.push(index);
            let found = search(ops, chosen, final_value, used, &next);
            used.pop();
            if found {
                return true;
            }
        }
        false
    }
    let uncertain: Vec<usize> = (0..ops.len()).filter(|&i| !certain(&ops[i])).collect();
    for mask in 0..(1u32 << uncertain.len()) {
        let chosen: Vec<usize> = (0..ops.len())
            .filter(|&i| {
                certain(&ops[i])
                    || uncertain
                        .iter()
                        .position(|&u| u == i)
                        .is_some_and(|bit| mask & (1 << bit) != 0)
            })
            .collect();
        if search(
            ops,
            &chosen,
            final_value,
            &mut Vec::new(),
            &Monitor::new(model.clone()),
        ) {
            return true;
        }
    }
    false
}

#[test]
fn verdicts_agree_with_brute_force_on_random_histories() {
    let model = model(COUNTER);
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let (mut linearizable, mut not) = (0, 0);
    for _ in 0..3000 {
        let (ops, final_value, text) = random_history(&mut rng);
        let expected = brute_force(&model, &ops, final_value);
        let actual = match check_history(&model, &text) {
            Ok(_) => true,
            Err(error) if error.kind == ErrorKind::Violation => false,
            Err(error) => panic!("{text}\n{error}"),
        };
        assert_eq!(actual, expected, "history:\n{text}");
        if expected {
            linearizable += 1;
        } else {
            not += 1;
        }
    }
    // Both verdicts occur often enough for the comparison to mean something.
    assert!(linearizable > 300 && not > 300, "{linearizable} / {not}");
}

//! `or else` defaults for reads that can find no value, and the notes that
//! point at such reads when nothing guards them.

use zin::ast::{BinaryOperator, Expr};
use zin::{ErrorKind, Json, Options, parse, verify, verify_with};

const HEADER: &str = "system \"Reads\"
type worker is one of ann, ben
type message is one of ping, pong
state
  lease: record(holder: worker, left: 0..2) or nothing initially nothing
  last: worker or nothing initially nothing
  queue: list of at most 2 message initially []
  job: one of idle, running(attempt: 1..2), failed initially idle
  seen: 0..3 initially 0
  asked: 1..3 or nothing initially nothing
action acquire(w: worker)
  only when lease is nothing
  lease becomes {holder: w, left: 2}
  last becomes w
action send(m: message)
  only when queue.size() < 2
  queue becomes queue.append(m)
action start
  only when job is idle
  job becomes running(attempt: 1)
";

fn spec(rest: &str) -> String {
    format!("{HEADER}{rest}")
}

fn error(source: &str) -> zin::Error {
    verify(&parse(source).unwrap()).unwrap_err()
}

/// The line and column of each unguarded read, and what it reads.
fn unguarded(source: &str) -> Vec<(usize, usize, String)> {
    verify(&parse(source).unwrap())
        .unwrap()
        .unguarded
        .into_iter()
        .map(|read| {
            let span = read.span.unwrap();
            (span.line, span.column, read.read)
        })
        .collect()
}

fn line_of(source: &str, text: &str) -> usize {
    source.lines().position(|line| line.contains(text)).unwrap() + 1
}

#[test]
fn parenthesized_default_is_an_arithmetic_operand() {
    let spec = parse(&spec(
        "action tick\n  seen becomes (lease.left or else 0) + 1\n",
    ))
    .unwrap();
    let value = &spec.actions.last().unwrap().assignments[0].value;
    let Expr::Binary {
        operator: BinaryOperator::Add,
        left,
        ..
    } = value
    else {
        panic!("{value:?}");
    };
    let Expr::OrElse { value, default } = left.as_ref() else {
        panic!("{left:?}");
    };
    assert!(matches!(value.as_ref(), Expr::Member { name, .. } if name == "left"));
    assert!(matches!(default.as_ref(), Expr::Literal(_)));
}

#[test]
fn or_else_reads_each_kind_of_absent_value() {
    let source = spec(
        "action tick
  seen becomes (lease.left or else 0) + 1
action drop
  queue becomes queue.rest() or else []
action fail
  job becomes failed
  seen becomes job.attempt or else 3
always (queue.first() or else ping) is ping or queue is not []
always (last or else ann) is ann or last is ben
always (lease.holder or else ann) is ann or lease is not nothing
",
    );
    let verification = verify(&parse(&source).unwrap()).unwrap();
    assert!(
        verification.unguarded.is_empty(),
        "{:?}",
        verification.notes
    );
    let seen: Vec<i64> = (0..verification.graph.state_count())
        .filter_map(|state| {
            match verification
                .state(u32::try_from(state).unwrap())
                .get("seen")
            {
                Some(zin::Value::Integer(seen)) => Some(*seen),
                _ => None,
            }
        })
        .collect();
    assert!(seen.contains(&1) && seen.contains(&3), "{seen:?}");
}

#[test]
fn without_or_else_the_same_reads_fault() {
    for (read, fault) in [
        ("seen becomes lease.left", "lease is nothing"),
        ("queue becomes queue.rest()", "queue is empty"),
        (
            "seen becomes job.attempt",
            "job is not running, so it has no attempt",
        ),
    ] {
        let error = error(&spec(&format!("action tick\n  {read}\n")));
        assert_eq!(error.kind, ErrorKind::Model, "{error}");
        assert!(error.message.contains(fault), "{error}");
    }
}

#[test]
fn the_default_is_evaluated_only_when_used() {
    let present = spec("action tick\n  seen becomes lease.left or else (2 / seen)\n").replace(
        "initially nothing\n  last",
        "initially {holder: ann, left: 1}\n  last",
    );
    let present = present.replace("only when lease is nothing\n", "only when false\n");
    verify(&parse(&present).unwrap()).unwrap();
    let absent = spec("action tick\n  seen becomes lease.left or else (2 / seen)\n");
    let error = error(&absent);
    assert!(error.message.contains("division by zero"), "{error}");
}

#[test]
fn or_else_only_catches_absent_values() {
    let error = error(&spec(
        "action tick\n  seen becomes (lease.left + 2) or else 0\n",
    ));
    assert!(error.message.contains("seen would become"), "{error}");
}

#[test]
fn or_else_needs_a_read_that_can_be_absent_and_a_default_of_its_type() {
    let present = error(&spec("action tick\n  seen becomes seen or else 0\n"));
    assert_eq!(present.kind, ErrorKind::Spec);
    assert!(
        present.message.contains("seen is always there"),
        "{present}"
    );
    let mismatch = error(&spec(
        "action tick\n  seen becomes lease.left or else ann\n",
    ));
    assert_eq!(mismatch.code(), "type.mismatch", "{mismatch}");
    assert!(
        mismatch
            .message
            .contains("the default after 'or else' must be a number"),
        "{mismatch}"
    );
}

#[test]
fn or_else_keeps_symmetry_reduction_on() {
    let model = |read: &str| {
        format!(
            "system \"Leases\"
interchangeable type worker is one of ann, ben, cid
state
  left: map from worker to 1..2 or nothing initially map {{each: nothing}}
action take(w: worker)
  only when left[w] is nothing
  left[w] becomes 2
action tick(w: worker)
  only when left[w] is 2
  left[w] becomes 1
always some w in worker satisfies ({read} >= 0)
"
        )
    };
    let unguarded = verify_with(&parse(&model("left[w]")).unwrap(), Options::default());
    let unguarded = unguarded.unwrap_err();
    assert_eq!(unguarded.kind, ErrorKind::Model, "{unguarded}");
    let guarded = verify_with(
        &parse(&model("(left[w] or else 0)")).unwrap(),
        Options::default(),
    )
    .unwrap();
    assert!(guarded.reduced, "{:?}", guarded.notes);
}

#[test]
fn guarded_reads_need_no_note() {
    let source = spec(
        "action a1
  only when lease is not nothing
  seen becomes lease.left
action a2
  only when queue.size() > 0
  queue becomes queue.rest()
action a3
  only when 0 < queue.size() and not queue.size() is 0
  queue becomes [queue.last()]
action a4
  only when job matches running and job.attempt is 2
  job becomes failed
action a5
  only when not job is idle and not job matches failed and job.attempt is 1
  job becomes idle
action a6(w: worker)
  only when last is w
  seen becomes if queue is [] then 0 else if queue.first() is ping then 1 else 2
action a7
  only when ping in queue or queue.size() >= 1
  seen becomes 1
action a8
  only when job is running(attempt: 1)
  seen becomes job.attempt
always job is idle or job matches failed or job.attempt > 0
always ping in queue implies queue.first() is ping or true
always lease is nothing or lease.holder is ann or lease.holder is ben
always not queue is [] implies queue.last() is ping or queue.last() is pong
always if last is nothing then true else last is ann or last is ben
always asked is nothing or asked > 0
",
    );
    assert_eq!(unguarded(&source), Vec::new());
}

#[test]
fn unguarded_reads_each_get_one_note_at_the_read() {
    let source = spec(
        "action u1
  only when seen is 3
  seen becomes lease.left
action u2
  only when seen is 3 and last is ann
  queue becomes [queue.first()]
action u3
  only when job is not idle and seen is 3
  seen becomes job.attempt
action u4(w: worker)
  only when lease is not nothing and last is w
  seen becomes count(v in worker where last is v and seen is lease.left)
action u5
  only when asked is seen
  seen becomes asked - 1
always job is idle or job.attempt > 0 or job matches failed
always seen < 4 or asked > 0
",
    );
    let at = |text: &str, read: &str| {
        let line = line_of(&source, text);
        let column = source.lines().nth(line - 1).unwrap().find(read).unwrap()
            + 1
            + read.find('.').map_or(0, |i| i + 1);
        (line, column, read.to_string())
    };
    let expected = vec![
        at("seen becomes lease.left", "lease.left"),
        at("queue becomes [queue.first()]", "queue.first()"),
        at("seen becomes job.attempt", "job.attempt"),
        at("seen becomes asked - 1", "asked"),
        at("always job is idle or job.attempt", "job.attempt"),
        at("always seen < 4 or asked > 0", "asked"),
    ];
    let found = unguarded(&source);
    assert_eq!(found, expected, "{found:?}");
}

#[test]
fn notes_name_the_guard_and_the_default() {
    let verification = verify(
        &parse(&spec(
            "action u\n  only when seen is 3\n  seen becomes lease.left\n",
        ))
        .unwrap(),
    )
    .unwrap();
    let note = verification.notes.last().unwrap();
    assert!(
        note.ends_with("'lease.left' faults if lease is nothing; no reachable state gets there, but nothing guards it: write 'lease is not nothing and ...' before it, or 'lease.left or else ...'"),
        "{note}"
    );
    assert!(
        note.starts_with(&format!("line {}: ", HEADER.lines().count() + 3)),
        "{note}"
    );
}

#[test]
fn check_json_lists_unguarded_reads() {
    let source = spec("action u\n  only when seen is 3\n  seen becomes lease.left\n");
    let path = std::env::temp_dir().join(format!("zin-unguarded-{}.zin", std::process::id()));
    std::fs::write(&path, &source).unwrap();
    let args = ["check", "--format", "json", path.to_str().unwrap()].map(String::from);
    let output = zin::cli::run(&args);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(output.code, 0, "{}", output.stderr);
    let parsed = Json::parse(output.stdout.trim()).unwrap();
    let Some(Json::Array(results)) = parsed.get("results") else {
        panic!("{}", output.stdout);
    };
    let Some(Json::Array(reads)) = results[0].get("unguarded_reads") else {
        panic!("{}", output.stdout);
    };
    assert_eq!(reads.len(), 1, "{}", output.stdout);
    let read = &reads[0];
    assert_eq!(
        read.get("code").and_then(Json::as_str),
        Some("read.unguarded")
    );
    assert_eq!(read.get("read").and_then(Json::as_str), Some("lease.left"));
    assert_eq!(read.get("subject").and_then(Json::as_str), Some("lease"));
    let span = read.get("span").unwrap();
    assert_eq!(
        span.get("line"),
        Some(&Json::Int(HEADER.lines().count() as i64 + 3))
    );
}

#[test]
fn arithmetic_and_fallback_need_an_explicit_grouping() {
    for expression in ["lease.left or else 0 + 1", "1 + lease.left or else 0"] {
        let source = spec(&format!("action tick\n  seen becomes {expression}\n"));
        assert!(parse(&source).unwrap_err().message.contains("parenthesize"));
    }
}

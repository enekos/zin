use std::io::Write;
use std::process::{Command, Stdio};
use zin::{Json, parse, verify};

fn run(args: &[&str]) -> zin::cli::Output {
    zin::cli::run(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
}

fn audit(source: &str, code: i32) -> Json {
    audit_with(source, &[], code)
}

fn audit_with(source: &str, options: &[&str], code: i32) -> Json {
    let mut child = Command::new(env!("CARGO_BIN_EXE_zin"))
        .args(["audit", "-", "--assumptions", "--format", "json"])
        .args(options)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(source.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(code), "{text}");
    Json::parse(&text).unwrap()
}

fn rows<'a>(item: &'a Json, field: &str) -> &'a [Json] {
    let Some(Json::Array(items)) = item.get(field) else {
        panic!("no {field} in {item:?}")
    };
    items
}

fn comparison(report: &Json, index: usize) -> &Json {
    rows(report, "properties")[index].get("comparison").unwrap()
}

fn expect(item: &Json, field: &str, json: &str) {
    assert_eq!(
        item.get(field),
        Some(&Json::parse(json).unwrap()),
        "{field}"
    );
}

#[test]
fn editor_reports_a_replayable_loop_and_separates_other_claims() {
    let args = [
        "audit",
        "examples/editor.zin",
        "--assumptions",
        "--format",
        "json",
    ];
    let result = run(&args);
    assert_eq!(result.code, 0);
    assert_eq!(result, run(&args));
    let report = Json::parse(&result.stdout).unwrap();
    expect(&report, "zin", r#""assumptions/1""#);
    let clause = &rows(&report, "clauses")[0];
    expect(clause, "calls", r#"["server_ok"]"#);
    let span = clause.get("span").unwrap();
    expect(span, "file", r#""examples/editor.zin""#);
    expect(span, "line", "45");
    expect(&rows(&report, "properties")[0], "kind", r#""safety""#);
    expect(&rows(&report, "properties")[1], "kind", r#""reachability""#);
    assert_eq!(comparison(&report, 0), &Json::Null);
    let progress = comparison(&report, 4);
    expect(progress, "required", "[1]");
    expect(progress, "minimal_sets", "[[1]]");
    let trial = &rows(progress, "trials")[0];
    expect(trial, "removed", "[1]");
    let trace = trial.get("trace").unwrap();
    expect(trace, "loop_from", "2");
    let steps = rows(trace, "steps");
    let calls: Vec<_> = steps
        .iter()
        .map(|s| s.get("call").unwrap().as_str().unwrap())
        .collect();
    assert_eq!(calls, ["increase", "save", "increase", "decrease"]);
    assert_eq!(steps[1].get("state"), steps[3].get("state"));
    for step in &steps[1..] {
        expect(step.get("state").unwrap(), "status", r#""saving""#);
    }
    let text = run(&args[..3]);
    assert!(text.stdout.contains("required: #1 server_ok"));
    assert!(text.stdout.contains("then forever:"));
}

#[test]
fn all_twenty_example_configurations_match_reparsing_without_the_clauses() {
    let mut counts = (0, 0);
    for name in [
        "editor",
        "job",
        "retry",
        "channel",
        "request-reply",
        "agents/approvals",
    ] {
        let path = format!("examples/{name}.zin");
        let source = std::fs::read_to_string(path).unwrap();
        let report = audit(&source, 0);
        let clauses = rows(&report, "clauses");
        let count = 1 << clauses.len();
        let properties = rows(&report, "properties");
        assert!(
            properties
                .iter()
                .any(|p| p.get("kind").unwrap().as_str() == Some("progress"))
        );
        for removed in 0..count {
            let ids: Vec<_> = (0..clauses.len())
                .filter(|i| removed & (1 << i) != 0)
                .map(|i| Json::count(i + 1))
                .collect();
            // The six reference examples have one explicit weak clause per line.
            // Reparse the independent source edit and run normal full verification.
            let mut clause = 0;
            let edited = source
                .lines()
                .filter(|l| {
                    if !l.trim_start().starts_with("assume ") {
                        return true;
                    }
                    clause += 1;
                    !ids.contains(&Json::count(clause))
                })
                .collect::<Vec<_>>()
                .join("\n");
            assert_eq!(clause, clauses.len());
            let spec = parse(&edited).unwrap();
            assert_eq!(spec.properties.len(), properties.len());
            let mut predicted = true;
            for (claim, row) in spec.properties.iter().zip(properties) {
                assert_eq!(row.get("property"), Some(&Json::str(claim.display())));
                if row.get("kind").unwrap().as_str() != Some("progress") || removed == 0 {
                    continue;
                }
                // A complete comparison decides every subset: the property
                // holds exactly when the kept clauses include a minimal set.
                let comparison = row.get("comparison").unwrap();
                expect(comparison, "complete", "true");
                let holds = rows(comparison, "minimal_sets").iter().any(|set| {
                    let Json::Array(set) = set else {
                        panic!("{set:?}")
                    };
                    set.iter().all(|id| !ids.contains(id))
                });
                // A subset that was tried must agree with that verdict.
                let trials = rows(comparison, "trials");
                assert!(trials.len() < count);
                if let Some(trial) = trials.iter().find(|t| rows(t, "removed") == ids) {
                    expect(trial, "holds", if holds { "true" } else { "false" });
                    assert_eq!(trial.get("trace") == Some(&Json::Null), holds);
                }
                // An earlier failure must not mask a wrong verdict on a later property.
                let mut single = spec.clone();
                single.properties = vec![claim.clone()];
                assert_eq!(
                    verify(&single).is_ok(),
                    holds,
                    "{name} {} removed {ids:?}",
                    claim.display()
                );
                predicted &= holds;
            }
            assert_eq!(verify(&spec).is_ok(), predicted, "{name} removed {ids:?}");
            counts.0 += 1;
            counts.1 += usize::from(predicted);
        }
    }
    assert_eq!(counts, (20, 19));
}

const RACE: &str = r#"system "Race"
state
  first: boolean initially false
  second: boolean initially false
action tick
  first becomes first
action left by worker
  assume each call eventually runs if it stays enabled
  first becomes true
action right by worker
  assume each call eventually runs if it stays enabled
  second becomes true
must reach first
must reach second
must reach first or second
must reach first and second
"#;

#[test]
fn one_two_or_alternative_promises_are_distinct_per_property() {
    let r = audit(RACE, 0);
    for (i, required, sets) in [
        (0, "[1]", "[[1]]"),
        (1, "[2]", "[[2]]"),
        (2, "[]", "[[1],[2]]"),
        (3, "[1,2]", "[[1,2]]"),
    ] {
        expect(comparison(&r, i), "required", required);
        expect(comparison(&r, i), "minimal_sets", sets);
    }
    // Fairness of the actor can force either action. It cannot force both.
    let with_actor = format!("{RACE}assume worker eventually acts if it stays enabled\n");
    let r = audit(&with_actor, 0);
    expect(&rows(&r, "clauses")[2], "calls", r#"["left","right"]"#);
    expect(comparison(&r, 2), "minimal_sets", "[[1],[2],[3]]");
    expect(comparison(&r, 3), "minimal_sets", "[[1,2]]");
}

#[test]
fn a_quantified_action_is_removed_as_a_unit() {
    let r = audit(
        r#"system "Pairs"
type token is one of red, blue
state
  seen: set of token initially set {}
action tick
  seen becomes seen
action mark(n: token)
  assume each call eventually runs if it stays enabled
  seen becomes seen.add(n)
must reach seen.size() is 2
"#,
        0,
    );
    assert_eq!(rows(&r, "clauses").len(), 1);
    expect(
        &rows(&r, "clauses")[0],
        "calls",
        r#"["mark(red)","mark(blue)"]"#,
    );
    expect(comparison(&r, 0), "required", "[1]");
}

#[test]
fn an_intermittently_enabled_call_needs_strong_fairness() {
    let weak = include_str!("../examples/broken/stuck-job.zin");
    let err = audit(weak, 1);
    expect(&err, "phase", r#""baseline""#);
    assert!(err.get("properties").is_none());
    let strong = weak.replace(
        "action succeed\n  assume each call eventually runs if it stays enabled",
        "action succeed\n  assume each call eventually runs if enabled infinitely often",
    );
    let r = audit(&strong, 0);
    expect(&rows(&r, "clauses")[1], "fairness", r#""strong""#);
    expect(comparison(&r, 0), "required", "[2]");
    expect(comparison(&r, 0), "minimal_sets", "[[2]]");
}

#[test]
fn known_failures_vacuous_checks_and_limits_are_never_reported_as_independence() {
    let source = include_str!("../examples/broken/stuck-job.zin");
    let known = source.replace(
        "must reach\n  status is succeeded",
        "known violation: must reach status is succeeded\nwhenever false\n  must reach false",
    );
    let r = audit(&known, 0);
    assert_eq!(
        rows(r.get("baseline").unwrap(), "known_violations").len(),
        1
    );
    assert_eq!(rows(&r, "properties").len(), 1);
    expect(&rows(&r, "properties")[0], "kind", r#""vacuous""#);
    assert_eq!(comparison(&r, 0), &Json::Null);
    let err = audit(&format!("{RACE}explore at most 1 states\n"), 2);
    expect(err.get("error").unwrap(), "kind", r#""limit""#);
    // One passing trial without any clause settles every subset.
    let settled = audit_with(
        include_str!("../examples/request-reply.zin"),
        &["--max-subsets", "1"],
        0,
    );
    expect(comparison(&settled, 2), "minimal_sets", "[[]]");
    assert_eq!(rows(comparison(&settled, 2), "trials").len(), 1);
    // A failing one leaves the single omissions open.
    let report = audit_with(RACE, &["--max-subsets", "1"], 2);
    expect(&report, "complete", "false");
    for (i, complete) in [(0, false), (1, false), (2, false), (3, false)] {
        let progress = comparison(&report, i);
        expect(
            progress,
            "complete",
            if complete { "true" } else { "false" },
        );
        expect(progress, "stopped", r#""max-subsets""#);
        expect(progress, "minimal_sets", "null");
        expect(progress, "untested_omissions", "[1,2]");
        assert_eq!(rows(progress, "trials").len(), 1);
    }
    let report = audit_with(RACE, &["--max-subsets", "2"], 2);
    expect(comparison(&report, 0), "required", "[1]");
    expect(comparison(&report, 0), "untested_omissions", "[2]");
    let file = std::env::temp_dir().join(format!("zin-race-{}.zin", std::process::id()));
    std::fs::write(&file, RACE).unwrap();
    let path = file.to_str().unwrap();
    let text = run(&["audit", path, "--assumptions", "--max-subsets", "2"]);
    std::fs::remove_file(&file).unwrap();
    assert_eq!(text.code, 2);
    assert!(
        text.stdout
            .contains("inconclusive: --max-subsets 2 reached after 2 trials\n  single omissions not checked: #2 right\n  required: #1 left"),
        "{}",
        text.stdout
    );
}

#[test]
fn many_clauses_are_decided_within_the_default_budget() {
    // Twelve clauses have 4095 proper subsets. Monotonicity decides them all
    // in at most three trials per clause, and the text shows one loop per
    // smallest removal that breaks the property.
    let mut source = String::from("system \"Many\"\nstate\n");
    for i in 0..12 {
        source += &format!("  f{i}: boolean initially false\n");
    }
    source += "action tick\n  f0 becomes f0\n";
    for i in 0..12 {
        source += &format!(
            "action a{i}\n  assume each call eventually runs if it stays enabled\n  f{i} becomes true\n"
        );
    }
    source += "must reach f0 or not f0\nmust reach f3\nmust reach f1 and f2\nmust reach f4 or f5\n";
    let r = audit(&source, 0);
    expect(&r, "complete", "true");
    for (i, required, sets, trials) in [
        (0, "[]", "[[]]", 1),
        (1, "[4]", "[[4]]", 36),
        (2, "[2,3]", "[[2,3]]", 36),
        (3, "[]", "[[5],[6]]", 36),
    ] {
        expect(comparison(&r, i), "required", required);
        expect(comparison(&r, i), "minimal_sets", sets);
        expect(comparison(&r, i), "stopped", "null");
        expect(comparison(&r, i), "untested_omissions", "[]");
        assert!(rows(comparison(&r, i), "trials").len() <= trials, "{i}");
    }
    let file = std::env::temp_dir().join(format!("zin-many-{}.zin", std::process::id()));
    std::fs::write(&file, &source).unwrap();
    let text = run(&["audit", file.to_str().unwrap(), "--assumptions"]);
    std::fs::remove_file(&file).unwrap();
    assert_eq!(text.code, 0);
    let fails: Vec<_> = text
        .stdout
        .lines()
        .filter(|l| l.starts_with("  fails without"))
        .collect();
    assert_eq!(
        fails,
        [
            "  fails without #4 a3",
            "  fails without #2 a1",
            "  fails without #3 a2",
            "  fails without #5 a4 + #6 a5",
        ]
    );
}

#[test]
fn implicit_delivery_survives_removal_of_the_explicit_override() {
    let source = include_str!("../examples/ledger.zin").replace(
        "receive p from payments",
        "receive p from payments\n  assume each call eventually runs if enabled infinitely often",
    );
    let r = audit(&source, 0);
    expect(&rows(&r, "fixed")[0], "fairness", r#""weak""#);
    expect(&rows(&r, "clauses")[0], "fairness", r#""strong""#);
    expect(comparison(&r, 2), "minimal_sets", "[[]]");
}

#[test]
fn command_options_are_opt_in_and_bounded() {
    let path = "examples/job.zin";
    for args in [
        vec!["audit", path, "--max-subsets", "1"],
        vec!["audit", path, "--format", "json"],
        vec!["audit", path, "--assumptions", "--max-subsets", "0"],
        vec!["audit", path, "--assumptions", "--max-subsets", "4097"],
        vec!["audit", path, "--assumptions", "--format", "xml"],
    ] {
        assert_eq!(run(&args).code, 2);
    }
    let ordinary = run(&["audit", path]);
    assert_eq!(ordinary.code, 0);
    assert!(ordinary.stdout.contains("behavior-changing mutants"));
    let checked = run(&["check", path, "--format", "json"]);
    expect(
        &Json::parse(&checked.stdout).unwrap(),
        "zin",
        r#""check/1""#,
    );
}

#[test]
fn shared_action_keeps_the_other_participants_promise() {
    // When finish is enabled on alternate turns only the strong handler
    // excludes the infinite toggle. Dropping that handler must leave the
    // weak one in force. With a continuously enabled finish either suffices.
    let shared = r#"system "Shared"
share finish between A and B
component A
  state
    done: boolean initially false
    busy: boolean initially false
  action toggle
    busy becomes not busy
  on finish
    assume each call eventually runs if it stays enabled
    only when not busy
    done becomes true
component B
  state
    seen: boolean initially false
  on finish
    assume each call eventually runs if enabled infinitely often
    seen becomes true
must reach A.done
"#;
    let r = audit(shared, 0);
    assert_eq!(rows(&r, "clauses").len(), 2);
    expect(comparison(&r, 0), "minimal_sets", "[[2]]");
    let r = audit(&shared.replace("    only when not busy\n", ""), 0);
    expect(comparison(&r, 0), "minimal_sets", "[[1],[2]]");
}

#[test]
fn too_many_clauses_is_an_explicit_limit_after_a_passing_baseline() {
    let source = format!(
        "{RACE}{}",
        "assume worker eventually acts if it stays enabled\n".repeat(61)
    );
    let err = audit(&source, 2);
    expect(&err, "phase", r#""audit""#);
    expect(err.get("error").unwrap(), "kind", r#""limit""#);
    assert!(err.to_compact().contains("62 explicit clauses"));
}

#[test]
fn zero_clauses_means_the_baseline_already_checked_the_empty_set() {
    let r = audit(
        "system \"Ready\"\nstate\n  ready: boolean initially true\naction wait\n  ready becomes true\nmust reach ready\n",
        0,
    );
    expect(comparison(&r, 0), "minimal_sets", "[[]]");
    expect(comparison(&r, 0), "trials", "[]");
    expect(&r, "complete", "true");
}

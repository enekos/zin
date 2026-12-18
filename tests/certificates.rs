use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use zin::cli::{Output, run};

struct Files(std::path::PathBuf);

impl Files {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "zin-proof-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn file(&self, name: &str) -> String {
        self.0.join(name).display().to_string()
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cli(args: &[&str]) -> Output {
    run(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
}

fn issue(spec: &str, proof: &str) {
    let output = cli(&["check", spec, "--certificate", proof]);
    assert_eq!(output.code, 0, "{}", output.stderr);
    assert!(output.stdout.contains("safety/1"));
}

#[test]
fn certificates_are_portable_deterministic_and_scoped() {
    let f = Files::new();
    for (name, attempts) in [
        ("editor", 180),
        ("account", 264),
        ("job", 30),
        ("delivery", 24),
    ] {
        let spec = format!("examples/{name}.zin");
        let proof = f.file(name);
        let other = f.file(&format!("{name}-copy"));
        issue(&spec, &proof);
        issue(&spec, &other);
        assert_eq!(fs::read(&proof).unwrap(), fs::read(other).unwrap());
        let output = cli(&["verify", &spec, &proof]);
        assert_eq!(output.code, 0, "{}", output.stderr);
        assert!(output.stdout.contains("Only state invariants"));
        assert!(
            output.stdout.contains(&format!("{attempts} calls checked")),
            "{}",
            output.stdout
        );
    }
}

#[test]
fn malformed_changed_and_truncated_artifacts_fail_closed() {
    let f = Files::new();
    let spec = "examples/editor.zin";
    let proof = f.file("proof");
    issue(spec, &proof);
    let text = fs::read_to_string(&proof).unwrap();
    let malformed = [
        text.replace("safety/1", "safety/2"),
        text.replacen('{', "{\"zin\":\"safety/1\",", 1),
        text.replace("[0,0,0,\"idle\"]", "[0,0,0,\"failed\"]"),
        text.replace("[0,0,0,\"idle\"]", "[0,0,0,\"unknown\"]"),
        text.replace("[0,0,0,\"idle\"]", "[0,0,0.0,\"idle\"]"),
        text.replace("[0,0,0,\"idle\"]", "[0,0,0]"),
        text.replace("[0,0,0,\"idle\"]", &"[".repeat(70_000)),
        text.trim_end().into(),
        format!("{text}[]\n"),
        String::new(),
    ];
    for bad in malformed {
        fs::write(&proof, bad).unwrap();
        assert_ne!(cli(&["verify", spec, &proof]).code, 0);
    }
    fs::write(&proof, &text).unwrap();
    let changed = f.file("changed.zin");
    fs::write(
        &changed,
        fs::read_to_string(spec)
            .unwrap()
            .replace("draft < 2", "draft < 1"),
    )
    .unwrap();
    assert_eq!(cli(&["verify", &changed, &proof]).code, 2);
    assert_eq!(cli(&["verify", "-", "-"]).code, 2);
}

#[test]
fn a_rejected_header_says_what_disagrees_without_echoing_the_file() {
    let f = Files::new();
    let spec = "examples/editor.zin";
    let proof = f.file("proof");
    issue(spec, &proof);
    let text = fs::read_to_string(&proof).unwrap();
    let changed = f.file("changed.zin");
    let source = fs::read_to_string(spec).unwrap();
    fs::write(&changed, source.replace("draft < 2", "draft < 1")).unwrap();
    let stale = cli(&["verify", &changed, &proof]);
    assert!(
        stale.stderr.contains("different specification"),
        "{}",
        stale.stderr
    );
    assert!(stale.stderr.contains("--against"));
    let (header, rows) = text.split_once('\n').unwrap();
    let hostile = "\\u001b[2J".repeat(4);
    for (bad, why) in [
        (
            text.replace("safety/1", "safety/2"),
            "unsupported certificate format safety/2",
        ),
        (
            text.replace("safety/1", &hostile),
            "expected a safety/1 certificate",
        ),
        (
            format!("{header}\n{}", rows.split_once('\n').unwrap().1),
            "state count",
        ),
        (format!("{text}[]\n"), "state count"),
        (
            text.replacen("\"fields\":[", "\"fields\":[\"x\",", 1),
            "canonical safety/1 header",
        ),
    ] {
        fs::write(&proof, bad).unwrap();
        let output = cli(&["verify", spec, &proof]);
        assert_eq!(output.code, 2);
        assert!(output.stderr.contains(why), "{why}: {}", output.stderr);
        assert!(!output.stderr.contains('\u{1b}'));
    }
}

#[test]
fn an_occupied_destination_is_refused_before_any_checking() {
    let f = Files::new();
    let proof = f.file("proof");
    fs::write(&proof, "keep me").unwrap();
    // A model that fails its check would report the violation if it ran.
    let broken = cli(&[
        "check",
        "examples/broken/lost-update.zin",
        "--certificate",
        &proof,
    ]);
    assert_eq!(broken.code, 2);
    assert!(
        broken.stderr.contains("already exists"),
        "{}",
        broken.stderr
    );
    let base = f.file("base");
    issue("examples/editor.zin", &base);
    let missing = f.file("missing.zin");
    let reissue = cli(&[
        "verify",
        "examples/editor.zin",
        &base,
        "--against",
        &missing,
        "--out",
        &proof,
    ]);
    assert_eq!(reissue.code, 2);
    assert!(
        reissue.stderr.contains("already exists"),
        "{}",
        reissue.stderr
    );
    assert_eq!(fs::read_to_string(proof).unwrap(), "keep me");
}

#[test]
fn rejected_inputs_never_publish_or_overwrite_a_proof() {
    let f = Files::new();
    let file = f.file("model.zin");
    let proof = f.file("proof");
    let example = "examples/editor.zin";
    for args in [
        vec!["check", example, example, "--certificate", &proof],
        vec!["check", example, "--certificate", &proof, "--fix"],
        vec![
            "check",
            example,
            "--certificate",
            &proof,
            "--symmetry",
            "on",
        ],
        vec![
            "check",
            "examples/broken/lost-update.zin",
            "--certificate",
            &proof,
        ],
        vec!["check", "examples/ledger.zin", "--certificate", &proof],
    ] {
        assert_ne!(cli(&args).code, 0);
        assert!(!std::path::Path::new(&proof).exists());
    }
    fs::write(&file,"system \"No invariant\"\nstate\n  b: boolean initially false\naction set\n  b becomes true\nmust reach b\n").unwrap();
    assert_eq!(cli(&["check", &file, "--certificate", &proof]).code, 2);
    fs::write(&proof, "keep me").unwrap();
    assert_eq!(cli(&["check", example, "--certificate", &proof]).code, 2);
    assert_eq!(fs::read_to_string(proof).unwrap(), "keep me");
}

#[test]
fn scalar_replay_observes_lexical_scope_parallel_updates_and_short_circuiting() {
    let f = Files::new();
    let file = f.file("swap.zin");
    let proof = f.file("swap.proof");
    fs::write(
        &file,
        r#"system "Swap"
type coin is 0..2
state
  a: coin initially 2
  b: coin initially 0
define safe as a + b is 2
always safe
never a < 0
action swap(flag: boolean, n: -1..1)
  only when flag and (n is 0 or 1 / n > 0)
  a becomes b
  b becomes a
"#,
    )
    .unwrap();
    issue(&file, &proof);
    let result = cli(&["verify", &file, &proof]);
    assert_eq!(result.code, 0, "{}", result.stderr);
    assert!(result.stdout.contains("12 calls checked"));
}

fn items<'a>(json: &'a zin::Json, key: &str) -> &'a [zin::Json] {
    let Some(zin::Json::Array(items)) = json.get(key) else {
        panic!("missing array {key}");
    };
    items
}

#[test]
fn revised_proof_can_be_rechecked_without_the_base() {
    let f = Files::new();
    let spec = "examples/account.zin";
    let proof = f.file("base.proof");
    let edited = f.file("revision.zin");
    let updated = f.file("revision.proof");
    let source = fs::read_to_string(spec).unwrap();
    fs::write(
        &edited,
        source.replace("balance + amount <= 20", "balance + amount <= 19"),
    )
    .unwrap();
    issue(spec, &proof);
    let args = [
        "verify",
        spec,
        &proof,
        "--against",
        &edited,
        "--format",
        "json",
    ];
    let result = cli(&args);
    assert_eq!(result.code, 0, "{}", result.stdout);
    assert_eq!(result, cli(&args));
    let json = zin::Json::parse(&result.stdout).unwrap();
    assert_eq!(json.get("zin"), Some(&zin::Json::str("safety-report/1")));
    let rows = items(&json, "results");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].get("checked_calls"), Some(&zin::Json::Int(264)));
    assert_eq!(rows[1].get("checked_calls"), Some(&zin::Json::Int(110)));
    assert_eq!(rows[1].get("reused_calls"), Some(&zin::Json::Int(154)));
    assert!(
        items(&rows[1], "invariants")
            .iter()
            .all(|i| i.get("reused") == Some(&zin::Json::Bool(true)))
    );
    for (i, action) in items(&rows[1], "actions").iter().enumerate() {
        assert_eq!(action.get("reused"), Some(&zin::Json::Bool(i != 0)));
    }
    let args = [
        "verify",
        spec,
        &proof,
        "--against",
        &edited,
        "--out",
        &updated,
    ];
    let result = cli(&args);
    assert_eq!(result.code, 0, "{}", result.stderr);
    assert!(result.stdout.contains("checked deposit"));
    assert_eq!(cli(&args).code, 2);
    fs::remove_file(proof).unwrap();
    // The full check still catches the now-refused last deposit in the scenario.
    let full = cli(&["check", &edited]);
    assert_eq!(full.code, 1);
    assert!(full.stderr.contains("The balance is capped"));
    let replay = cli(&["verify", &edited, &updated]);
    assert_eq!(replay.code, 0, "{}", replay.stderr);
    assert!(replay.stdout.contains("264 calls checked"));
    assert_eq!(cli(&["verify", spec, &updated]).code, 2);
}

const BASE: &str = r#"system "Meter"
type unit is 0..1
state
  n: 0..3 initially 0
define permitted as n < 2
define safe as n <= 2
always safe
action add(k: unit)
  only when permitted
  n becomes n + k
action clear
  n becomes 0
"#;

#[test]
fn changes_to_dependencies_are_checked_before_reissuing() {
    let f = Files::new();
    let model = f.file("base.zin");
    let proof = f.file("base.proof");
    let revision = f.file("candidate.zin");
    let updated = f.file("new.proof");
    fs::write(&model, BASE).unwrap();
    issue(&model, &proof);
    let args = [
        "verify",
        &model,
        &proof,
        "--against",
        &revision,
        "--out",
        &updated,
        "--format",
        "json",
    ];
    for (edited, code) in [
        (BASE.replace("n < 2", "n < 3"), 1),
        (BASE.replace("n <= 2", "n <= 1"), 1),
        (BASE.replace("initially 0", "initially 3"), 1),
        (BASE.replace("0..1", "0..2"), 1),
        (BASE.replace("n + k", "n + 2"), 1),
        (format!("{BASE}action skip\n  n becomes 3\n"), 1),
        (format!("{BASE}always n is 0\n"), 1),
        (BASE.replace("0..3", "0..4"), 2),
        (
            BASE.replace("n: 0", "m: 0")
                .replace("n <", "m <")
                .replace("n becomes", "m becomes")
                .replace("n +", "m +"),
            2,
        ),
        (format!("{BASE}explore at most 2 states\n"), 2),
    ] {
        fs::write(&revision, &edited).unwrap();
        let result = cli(&args);
        assert_eq!(result.code, code, "{edited} {result:?}");
        let json = zin::Json::parse(&result.stdout).unwrap();
        assert_eq!(json.get("ok"), Some(&zin::Json::Bool(false)));
        assert_eq!(json.get("file"), Some(&zin::Json::str(&revision)));
        assert!(json.get("results").is_none());
        assert!(!std::path::Path::new(&updated).exists());
    }
    fs::write(&revision, BASE).unwrap();
    let bad = fs::read_to_string(&proof).unwrap().replace("[2]", "[3]");
    fs::write(&proof, bad).unwrap();
    assert_ne!(cli(&args).code, 0);
    assert!(!std::path::Path::new(&updated).exists());
}

#[test]
fn multiple_revisions_are_compared_to_one_validated_base() {
    let f = Files::new();
    let base = f.file("base.zin");
    let proof = f.file("proof");
    let first = f.file("first.zin");
    let second = f.file("second.zin");
    fs::write(&base, BASE).unwrap();
    issue(&base, &proof);
    fs::write(&first, BASE.replace("n < 2", "n < 1")).unwrap();
    fs::write(&second, BASE.replace("n <= 2", "n < 3")).unwrap();
    let args = [
        "verify",
        &base,
        &proof,
        "--against",
        &first,
        "--against",
        &second,
        "--format",
        "json",
    ];
    let result = cli(&args);
    assert_eq!(result.code, 0, "{result:?}");
    let json = zin::Json::parse(&result.stdout).unwrap();
    let rows = items(&json, "results");
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1].get("checked_calls"), Some(&zin::Json::Int(6)));
    assert_eq!(rows[2].get("checked_calls"), Some(&zin::Json::Int(0)));
    assert_eq!(
        items(&rows[2], "invariants")[0].get("reused"),
        Some(&zin::Json::Bool(false))
    );
    let out = f.file("ambiguous");
    assert_eq!(
        cli(&[
            "verify",
            &base,
            &proof,
            "--against",
            &first,
            "--against",
            &second,
            "--out",
            &out
        ])
        .code,
        2
    );
    assert_eq!(cli(&["verify", &base, &proof, "--out", &out]).code, 2);
    assert!(!std::path::Path::new(&out).exists());
}

#[test]
fn failing_the_old_cover_does_not_assert_a_reachable_violation() {
    let f = Files::new();
    let base = f.file("base.zin");
    let proof = f.file("proof");
    let edited = f.file("revision.zin");
    fs::write(&base, BASE).unwrap();
    issue(&base, &proof);
    // The old cover contains 2. A tighter guard makes it unreachable.
    let safe = BASE.replace("n < 2", "n < 1").replace("n <= 2", "n <= 1");
    fs::write(&edited, safe).unwrap();
    let result = cli(&["verify", &base, &proof, "--against", &edited]);
    assert_eq!(result.code, 1);
    assert!(result.stderr.contains("baseline cover cannot certify"));
    issue(&edited, &f.file("fresh.proof"));
}

#[test]
fn safety_reuse_makes_no_progress_claim() {
    let f = Files::new();
    let base = f.file("base.zin");
    let proof = f.file("proof");
    let edited = f.file("revision.zin");
    fs::write(&base, BASE).unwrap();
    issue(&base, &proof);
    fs::write(&edited, format!("{BASE}must reach n is 3\n")).unwrap();
    assert_eq!(cli(&["check", &edited]).code, 1);
    let result = cli(&[
        "verify",
        &base,
        &proof,
        "--against",
        &edited,
        "--format",
        "json",
    ]);
    assert_eq!(result.code, 0, "{}", result.stdout);
    let json = zin::Json::parse(&result.stdout).unwrap();
    let row = &items(&json, "results")[1];
    assert_eq!(
        row.get("scope"),
        Some(&zin::Json::str("ordinary_state_invariants"))
    );
    assert_eq!(row.get("checked_calls"), Some(&zin::Json::Int(0)));
    assert_eq!(items(row, "invariants").len(), 1);
}

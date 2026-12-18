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

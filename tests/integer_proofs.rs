use std::io::Write;
use std::process::{Command, Output, Stdio};

const TRANSFER: &str = include_str!("../examples/proofs/transfer.zin");

fn run(source: &str, args: &[&str]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_zin"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(source.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn prove_never_silently_falls_back_to_bounded_checking() {
    // Invalid options are rejected before the CLI reads stdin. Piping a
    // model here races the child's exit and can fail with BrokenPipe.
    for (args, message) in [
        (vec!["prove", "-"], "requires --backend lean"),
        (
            vec!["prove", "-", "--backend", "other"],
            "requires --backend lean",
        ),
        (
            vec!["prove", "-", "--backend", "lean", "--format", "json"],
            "supports --format",
        ),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_zin"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains(message));
    }
    let unsupported = run(
        include_str!("../examples/editor.zin"),
        &["prove", "-", "--backend", "lean"],
    );
    assert_eq!(unsupported.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&unsupported.stderr).contains("integer fields"));
}

#[test]
fn missing_lean_is_not_a_proof() {
    let output = Command::new(env!("CARGO_BIN_EXE_zin"))
        .args(["prove", "examples/proofs/transfer.zin", "--backend", "lean"])
        .env("PATH", "")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("could not run Lean"));
}

// The oracle workflow sets this after installing the pinned Lean toolchain.
// Rust-only builds still test translation against the checked Lean file.
#[test]
fn lean_checks_the_actual_cli_and_rejects_weakened_models() {
    if std::env::var_os("ZIN_TEST_LEAN").is_none() {
        return;
    }
    let args = ["prove", "-", "--backend", "lean", "--format", "lean"];
    let result = run(TRANSFER, &args);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(result.stdout, include_bytes!("oracles/Transfer.lean"));
    // A mathematical invariant can also hold while a finite range overflows.
    let counter = "system \"Counter\"\nstate\n  n: 0..1 initially 0\nnever n < 0\naction inc\n  n becomes n + 1\n";
    assert!(run(counter, &args).status.success());
    assert_eq!(run(counter, &["check", "-"]).status.code(), Some(1));
    let finite_only = TRANSFER.replace("  only when amount > 0\n", "");
    assert!(run(&finite_only, &["check", "-"]).status.success());
    for bad in [
        finite_only,
        TRANSFER.replace("left - amount", "left + amount"),
        TRANSFER.replace("initially 8", "initially 7"),
    ] {
        let output = run(&bad, &args);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("unproved"));
    }
}

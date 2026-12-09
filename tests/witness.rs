use zin::{Json, cli};

#[test]
fn cli_reconstructs_quints_counterexample() {
    let args = [
        "witness",
        "import",
        "tests/fixtures/itf/counter.zin",
        "tests/fixtures/itf/counter.itf.json",
    ]
    .map(str::to_owned);
    let out = cli::run(&args);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let event = Json::parse(out.stdout.trim()).unwrap();
    assert_eq!(event.get("action").and_then(Json::as_str), Some("advance"));
    assert_eq!(
        event.get("state").unwrap().get("n"),
        Some(&Json::Int(9007199254740994))
    );
}

#[test]
fn cli_exports_a_finite_violation_and_rejects_lassos() {
    let run = |path| cli::run(&["witness", "export", path].map(str::to_owned));
    assert_eq!(run("examples/broken/lost-update.zin").code, 0);
    let looped = run("examples/broken/stuck-job.zin");
    assert_eq!(looped.code, 2);
    assert!(looped.stderr.contains("loop traces"), "{}", looped.stderr);
}

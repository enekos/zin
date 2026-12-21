use zin::{parse, verify};
const APPROVAL: &str = r#"system "Approval"
state
  approved: boolean initially false
  previous: boolean initially false
define pending as not approved
action wait
  only when pending
action approve
  assume each call eventually runs if it stays enabled
  approved goes from false to true
  previous becomes approved
can reach pending
from any state can reach approved
whenever pending
  must reach approved
may stop only when approved
scenario "Approval is final"
  approve
  expect refusal of approve
  expect not previous
"#;
#[test]
fn progress_fairness_and_atomic_transitions() {
    let v = verify(&parse(APPROVAL).unwrap()).unwrap();
    assert_eq!(v.graph.state_count(), 2);
    let unfair = APPROVAL.replace(
        "  assume each call eventually runs if it stays enabled\n",
        "",
    );
    assert!(verify(&parse(&unfair).unwrap()).is_err());
}
#[test]
fn definitions_are_lexical_and_nonrecursive() {
    let model = r#"system "Names"
state
  phase: one of yes, no initially yes
define ready as phase is yes
action sample(yes: boolean)
  only when ready
scenario "False cannot capture the field"
  sample(yes: false)
"#;
    verify(&parse(model).unwrap()).unwrap();
    let cycle = model.replace("as phase is yes", "as ready");
    assert!(
        verify(&parse(&cycle).unwrap())
            .unwrap_err()
            .to_string()
            .contains("recursive definition")
    );
}

fn check_stdin(model: &str) -> (Option<i32>, String) {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new(env!("CARGO_BIN_EXE_zin"))
        .args(["check", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(model.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn deeply_nested_definitions_are_refused_without_overflowing_the_stack() {
    // Each body stays within the parser's nesting limit, but a chain of 63
    // definitions multiplies it. Run the binary: an overflow aborts.
    let chain = |nots: usize| {
        let mut model =
            String::from("system \"Deep\"\nstate\n  x: 0..1 initially 0\ndefine d0 as x >= 0\n");
        for i in 1..63 {
            model.push_str(&format!(
                "define d{i} as {}d{}\n",
                "not ".repeat(nots),
                i - 1
            ));
        }
        model + "always\n  d62\naction tick\n  x becomes 0\n"
    };
    let (code, stderr) = check_stdin(&chain(60));
    assert_eq!(code, Some(2), "{stderr}");
    assert!(
        stderr.contains("at most 256 levels deep once expanded"),
        "{stderr}"
    );
    // 62 bodies of depth 4 and one of depth 2 fit within 256 levels.
    let (code, stderr) = check_stdin(&chain(3));
    assert_eq!(code, Some(0), "{stderr}");
    let (code, stderr) = check_stdin(&chain(4));
    assert_eq!(code, Some(2), "{stderr}");
}

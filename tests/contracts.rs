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

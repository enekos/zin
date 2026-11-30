use zin::{parse, verify, verify_component};
const SPEC: &str = r#"system "Exchange"
share send(n: 1..2, acknowledged: boolean) between Client and Server
component Client
  state
    active: boolean initially false
  on send(acknowledged)
    active becomes acknowledged
  action reset
    active becomes false
component Server
  state
    active: boolean initially false
  on send(n)
    active becomes n is 2
  action reset
    active becomes false
scenario "Shared inputs and independent resets"
  send(2, true)
  expect Client.active and Server.active
  Client.reset
  expect not Client.active and Server.active
  Server.reset
"#;
#[test]
fn explicit_participants_and_component_projections() {
    let spec = parse(SPEC).unwrap();
    verify(&spec).unwrap();
    for name in ["Client", "Server"] {
        verify_component(&spec, name).unwrap();
    }
    assert!(parse(&SPEC.replace("on send(n)", "action send")).is_err());
    assert!(
        parse(&SPEC.replace(
            "active becomes acknowledged",
            "active becomes Server.active"
        ))
        .is_err()
    );
}

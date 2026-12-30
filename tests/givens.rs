//! Given constants: values a specification reads and no step changes, and
//! the files of data that supply them.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use zin::{ErrorKind, parse, parse_file, verify};

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "zin-givens-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, content: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, content).unwrap();
        path
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cli(args: &[&str]) -> zin::cli::Output {
    let args: Vec<String> = args.iter().map(ToString::to_string).collect();
    zin::cli::run(&args)
}

fn failure(source: &str) -> zin::Error {
    parse(source)
        .and_then(|spec| verify(&spec).map(drop))
        .expect_err(source)
}

const DOOR: &str = "system \"Door\"
type Role is one of guest, staff, admin
given may_open: set of Role
given rank: map from Role to 0..2
given quota: 0..3 is 2
given may_open is set {staff, admin}
given rank is map {each: 0, staff: 1, admin: 2}
state
  last: Role or nothing initially nothing
  pushes: 0..3 initially 0
action push(who: Role)
  only when who in may_open and rank[who] > 0
  only when pushes < quota
  last becomes who
  pushes becomes pushes + 1
never last is guest
always pushes <= quota
always every r in may_open satisfies (rank[r] > 0)
always may_open.size() is 2
can reach last is admin and pushes is quota
";

#[test]
fn rules_read_sets_maps_and_numbers_they_are_given() {
    let checked = verify(&parse(DOOR).unwrap()).unwrap();
    // Given constants take no room in the state: two fields, nothing else.
    assert_eq!(checked.model.fields.len(), 2);
}

#[test]
fn a_counterexample_names_the_data() {
    let open = DOOR.replace("set {staff, admin}", "set {guest, staff}");
    let error = failure(&open);
    assert_eq!(error.kind, ErrorKind::Violation, "{error}");
    let text = error.report().to_string();
    assert!(text.contains("rank[r] > 0"), "{text}");
}

#[test]
fn a_given_cannot_be_assigned() {
    let error = failure(
        "system \"x\"\ngiven k: 0..3 is 1\nstate\n  n: 0..3 initially 0\naction a\n  k becomes 2\n",
    );
    assert_eq!(error.kind, ErrorKind::Spec);
    assert_eq!(error.line, Some(6));
    assert!(error.message.contains("k is given"), "{error}");
}

#[test]
fn a_value_is_a_constant_of_the_declared_type() {
    let reads_state = failure(
        "system \"x\"\ngiven k: 0..3 is n\nstate\n  n: 0..3 initially 0\naction a\n  n becomes k\n",
    );
    assert!(
        reads_state.message.contains("must be a constant"),
        "{reads_state}"
    );

    let outside = failure(
        "system \"x\"\ngiven k: 0..3 is 7\nstate\n  n: 0..3 initially 0\naction a\n  n becomes k\n",
    );
    assert_eq!(outside.code(), "given.value");
    assert_eq!(outside.line, Some(2));

    let wrong_kind = failure(
        "system \"x\"\ngiven k: 0..3 is set {}\nstate\n  n: 0..3 initially 0\naction a\n  n becomes k\n",
    );
    assert_eq!(wrong_kind.code(), "type.mismatch");

    let unknown_member = failure(
        "system \"x\"\ntype T is one of a, b\ngiven s: set of T is set {a, c}\nstate\n  n: 0..1 initially 0\naction x\n  only when a in s\n  n becomes 1\n",
    );
    assert_eq!(unknown_member.code(), "name.unknown");
    assert_eq!(unknown_member.line, Some(3));
}

#[test]
fn both_halves_are_needed_and_neither_twice() {
    let no_value = failure(
        "system \"x\"\ngiven k: 0..3\nstate\n  n: 0..3 initially 0\naction a\n  n becomes k\n",
    );
    assert_eq!(no_value.code(), "given.missing");
    assert_eq!(no_value.line, Some(2));

    let no_type = failure(
        "system \"x\"\ngiven k is 1\nstate\n  n: 0..3 initially 0\naction a\n  n becomes k\n",
    );
    assert_eq!(no_type.code(), "given.missing");
    assert_eq!(no_type.line, Some(6));

    let twice = parse("system \"x\"\ngiven k: 0..3 is 1\ngiven k is 2\n").unwrap_err();
    assert_eq!(twice.line, Some(3));
    assert!(twice.message.contains("given twice"), "{twice}");

    // Data nothing asks for is for another specification.
    verify(
        &parse(
            "system \"x\"\ngiven spare is 9\nstate\n  n: 0..1 initially 0\naction a\n  n becomes 1\n",
        )
        .unwrap(),
    )
    .unwrap();
}

#[test]
fn a_later_value_reads_an_earlier_one() {
    verify(
        &parse(
            "system \"x\"\ngiven low: 0..3 is 1\ngiven high: 0..3 is low + 1\nstate\n  n: 0..3 initially low\naction a\n  only when n < high\n  n becomes n + 1\nalways n <= high\n",
        )
        .unwrap(),
    )
    .unwrap();
}

#[test]
fn a_file_of_data_needs_no_heading_and_is_part_of_the_fingerprint() {
    let p = Project::new();
    let rules = "system \"Door\"\ngiven may_open: set of Role\nstate\n  last: Role or nothing initially nothing\naction push(who: Role)\n  only when who in may_open\n  last becomes who\nnever last is guest\n";
    let entry = p.write("door.zin", &format!("include \"roles.zin\"\n{rules}"));
    p.write(
        "roles.zin",
        "type Role is one of guest, staff, admin\ngiven may_open is set {staff, admin}\n",
    );
    let spec = parse_file(&entry).unwrap();
    verify(&spec).unwrap();
    assert!(spec.sources.contains_key("roles.zin"));
    let before = spec.fingerprint.clone();

    p.write(
        "roles.zin",
        "type Role is one of guest, staff, admin\ngiven may_open is set {guest, staff}\n",
    );
    let changed = parse_file(&entry).unwrap();
    assert_ne!(changed.fingerprint, before);
    let error = verify(&changed).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Violation);
    assert!(
        error.report().to_string().contains("push(guest)"),
        "{error}"
    );

    // The other way round: the data names the rules it instantiates.
    p.write("rules.zin", rules);
    let site = p.write(
        "site.zin",
        "include \"rules.zin\"\ntype Role is one of guest, staff, admin\ngiven may_open is set {admin}\n",
    );
    verify(&parse_file(&site).unwrap()).unwrap();

    // A value outside the data's own type is located in the data file.
    p.write(
        "roles.zin",
        "type Role is one of guest, staff, admin\ngiven may_open is set {staff, visitor}\n",
    );
    let error = parse_file(&entry)
        .and_then(|spec| verify(&spec).map(drop))
        .unwrap_err();
    assert_eq!(error.code(), "name.unknown");
    let at = error.source_span().unwrap();
    assert!(at.file.ends_with("roles.zin"), "{}", at.file);
    assert_eq!(at.line, 2);
}

#[test]
fn components_read_what_the_system_is_given() {
    let source = "system \"Pair\"
type Var is one of a, b
given blocked: set of Var is set {a}
share send(v: Var) between Sender, Receiver
component Sender
  state
    sent: 0..1 initially 0
  on send(v)
    only when v not in blocked
    sent becomes 1
component Receiver
  state
    got: Var or nothing initially nothing
  on send(v)
    got becomes v
never Receiver.got is a
can reach Receiver.got is b
";
    let spec = parse(source).unwrap();
    verify(&spec).unwrap();
    let p = Project::new();
    let file = p.write("pair.zin", source).display().to_string();
    let plan = cli(&["plan", &file, "--component", "Sender"]);
    assert_eq!(plan.code, 0, "{}", plan.stderr);
}

#[test]
fn the_example_sites_get_both_verdicts() {
    let berlin = cli(&["check", "examples/given/berlin.zin"]);
    assert_eq!(berlin.code, 0, "{}", berlin.stderr);
    let bilbao = cli(&["check", "examples/given/bilbao.zin"]);
    assert_eq!(bilbao.code, 1, "{}", bilbao.stderr);
    assert!(bilbao.stderr.contains("push(guest)"), "{}", bilbao.stderr);
}

#[test]
fn a_certificate_covers_a_scalar_given() {
    let p = Project::new();
    let spec = p.write(
        "limit.zin",
        "system \"Limit\"\ngiven limit: 0..3 is 2\nstate\n  n: 0..3 initially 0\naction up\n  only when n < limit\n  n becomes n + 1\nalways n <= limit\n",
    );
    let proof = p.0.join("limit.proof");
    let spec = spec.display().to_string();
    let proof = proof.display().to_string();
    let made = cli(&["check", &spec, "--certificate", &proof]);
    assert_eq!(made.code, 0, "{}", made.stderr);
    let verified = cli(&["verify", &spec, &proof]);
    assert_eq!(verified.code, 0, "{}", verified.stderr);
}

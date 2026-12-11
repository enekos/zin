use zin::conform::{Adapter, Args, Outcome, check};
use zin::{Json, PlanOptions, State, Value, check_trace, parse, verify};

struct Observer(State);
impl Adapter for Observer {
    fn call(&mut self, _: &str, _: &Args) -> Outcome {
        Outcome::Accepted
    }
    fn observe(&self) -> Option<State> {
        Some(self.0.clone())
    }
}

fn value(json: &Json) -> Value {
    match json {
        Json::Int(n) => Value::Integer(*n),
        Json::Bool(b) => Value::Boolean(*b),
        Json::Str(s) => Value::Symbol(s.clone()),
        Json::Object(_) => Value::Map(state(json)),
        Json::Null => Value::Nothing,
        Json::Array(items) => Value::List(items.iter().map(value).collect()),
        _ => panic!("unexpected fixture value {json:?}"),
    }
}

fn state(json: &Json) -> State {
    let Json::Object(entries) = json else {
        panic!("expected state object")
    };
    entries
        .iter()
        .map(|(key, item)| (key.clone(), value(item)))
        .collect()
}

/// The declared type of a fixture value. Objects become records, which match
/// observations the way maps do: every key, and nothing else.
fn kind(item: &Value) -> String {
    match item {
        Value::Boolean(_) => "boolean".into(),
        Value::Integer(_) => "0..2".into(),
        Value::Nothing => "0..2 or nothing".into(),
        Value::Tagged { .. } => unreachable!("fixtures write cases as objects"),
        Value::List(items) => {
            let symbols: Vec<String> = items
                .iter()
                .filter_map(|item| match item {
                    Value::Symbol(_) => Some(item.source()),
                    _ => None,
                })
                .collect();
            let element = match items.first() {
                Some(Value::Symbol(_)) => format!("one of {}, other", symbols.join(", ")),
                Some(item) => kind(item),
                None => "0..2".into(),
            };
            format!("list of at most 3 {element}")
        }
        Value::Symbol(_) => format!("one of {}, other", item.source()),
        Value::Map(entries) => format!(
            "record({})",
            entries
                .iter()
                .map(|(member, value)| format!("{member}: {}", kind(value)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn model(expected: &State) -> String {
    let fields = expected
        .iter()
        .map(|(name, item)| format!("  {name}: {} initially {}\n", kind(item), item.source()))
        .collect::<String>();
    format!("system \"Observer\"\nstate\n{fields}action tick\n  only when true\n")
}

#[test]
fn rust_and_trace_replay_share_the_runner_observation_contract() {
    let Json::Array(cases) = Json::parse(include_str!(
        "../bindings/fixtures/contract/observations.json"
    ))
    .unwrap() else {
        panic!("expected fixture array");
    };
    for case in cases {
        let src = model(&state(case.get("expected").unwrap()));
        let observed = case.get("observed").unwrap();
        let matches = case.get("matches") == Some(&Json::Bool(true));
        let report = check(&src, &PlanOptions::default(), || Observer(state(observed)));
        assert_eq!(report.is_ok(), matches, "{case:?}: {report:?}");
        let checked = verify(&parse(&src).unwrap()).unwrap();
        let trace = format!(
            "{{\"action\":\"tick\",\"state\":{}}}",
            observed.to_compact()
        );
        assert_eq!(
            check_trace(&checked.model, &trace).is_ok(),
            matches,
            "{case:?}"
        );
    }
}

#[test]
fn a_set_observation_holds_each_member_once() {
    let src = "system \"Rooms\"\ntype person is one of ann, ben\nstate\n  inside: set of person initially set {}\naction enter(p: person)\n  only when p not in inside\n  inside becomes inside.add(p)\n";
    let checked = verify(&parse(src).unwrap()).unwrap();
    let run = |second: &str| {
        let trace = format!(
            "{{\"action\":\"enter\",\"args\":[\"ann\"],\"state\":{{\"inside\":[\"ann\"]}}}}\n\
             {{\"action\":\"enter\",\"args\":[\"ben\"],\"state\":{{\"inside\":{second}}}}}\n"
        );
        check_trace(&checked.model, &trace)
    };
    assert!(run("[\"ben\",\"ann\"]").is_ok());
    assert!(run("[\"ann\",\"ann\"]").is_err());
}

#[test]
fn an_observed_key_given_twice_never_matches() {
    let src = "system \"Scores\"\ntype person is one of ann, ben\nstate\n  score: map from person to 0..2 initially map {each: 0}\n  best: record(who: person, points: 0..2) initially {who: ann, points: 0}\naction tick\n  only when true\n";
    let checked = verify(&parse(src).unwrap()).unwrap();
    let trace = |state: &str| {
        check_trace(
            &checked.model,
            &format!("{{\"action\":\"tick\",\"state\":{state}}}"),
        )
    };
    assert!(trace("{\"score\":{\"ann\":0,\"ben\":0}}").is_ok());
    assert!(trace("{\"score\":{\"ann\":0,\"ann\":0}}").is_err());
    assert!(trace("{\"best\":{\"who\":\"ann\",\"points\":0}}").is_ok());
    assert!(trace("{\"best\":{\"who\":\"ann\",\"who\":\"ann\",\"points\":0}}").is_err());
    assert!(trace("{\"best\":{\"who\":\"ann\",\"points\":0.5}}").is_err());
}

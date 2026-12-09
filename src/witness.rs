//! Finite ITF witnesses over scalars and symbol-keyed maps of supported values.
use crate::model::{Domain, FieldType, index32};
use crate::{Error, ErrorKind, Json, Model, Result, Spec, State, Value, value_json, verify};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

fn malformed(message: impl std::fmt::Display) -> Error {
    Error::usage(format!("ITF witness: {message}"))
}

fn mismatch(message: impl std::fmt::Display) -> Error {
    Error::of(
        ErrorKind::Violation,
        None,
        format!("ITF witness: {message}"),
    )
}

fn supported(kind: &FieldType) -> bool {
    match kind {
        FieldType::Scalar(_) => true,
        FieldType::Map {
            keys: Domain::Enum(_),
            value,
            ..
        } => supported(value),
        _ => false,
    }
}

fn model(spec: &Spec) -> Result<Model> {
    let model = Model::compile(spec)?;
    if let Some(field) = model.fields.iter().find(|f| !supported(&f.kind)) {
        return Err(malformed(format!(
            "unsupported field type for {}",
            field.name
        )));
    }
    Ok(model)
}

fn encode(value: &Value) -> Result<Json> {
    match value {
        Value::Integer(n) => Ok(Json::object([("#bigint", Json::str(n.to_string()))])),
        Value::Symbol(_) | Value::Boolean(_) => Ok(value_json(value)),
        Value::Map(map) => {
            let entries = map
                .iter()
                .map(|(key, v)| Ok(Json::Array(vec![Json::str(key), encode(v)?])))
                .collect::<Result<Vec<_>>>()?;
            Ok(Json::object([("#map", Json::Array(entries))]))
        }
        _ => Err(malformed("unsupported Zin value")),
    }
}

fn decode(value: &Json) -> Result<Value> {
    match value {
        Json::Bool(b) => Ok(Value::Boolean(*b)),
        Json::Str(s) => Ok(Value::Symbol(s.clone())),
        Json::Object(entries) => match entries.as_slice() {
            [(tag, Json::Str(n))] if tag == "#bigint" => n
                .parse::<i64>()
                .map(Value::Integer)
                .map_err(|_| malformed("expected a signed 64-bit #bigint")),
            [(tag, Json::Array(pairs))] if tag == "#map" => {
                let mut map = BTreeMap::new();
                for pair in pairs {
                    let Json::Array(items) = pair else {
                        return Err(malformed("expected a #map pair"));
                    };
                    let [Json::Str(key), item] = items.as_slice() else {
                        return Err(malformed("expected a string key and a value"));
                    };
                    if map.insert(key.clone(), decode(item)?).is_some() {
                        return Err(malformed("duplicate #map key"));
                    }
                }
                Ok(Value::Map(map))
            }
            _ => Err(malformed("unsupported tagged value")),
        },
        _ => Err(malformed("expected a boolean, string, #bigint or #map")),
    }
}

fn unique_keys(json: &Json) -> Result<()> {
    match json {
        Json::Object(fields) => {
            let mut keys = BTreeSet::new();
            for (key, v) in fields {
                if !keys.insert(key) {
                    return Err(malformed(format!("duplicate key {key}")));
                }
                unique_keys(v)?;
            }
        }
        Json::Array(values) => {
            for v in values {
                unique_keys(v)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn variables(model: &Model) -> BTreeSet<&str> {
    model.fields.iter().map(|f| f.name.as_str()).collect()
}

fn state(state: &Json, names: &BTreeSet<&str>) -> Result<State> {
    let Json::Object(fields) = state else {
        return Err(malformed("expected a state object"));
    };
    let mut result = State::new();
    for (name, value) in fields {
        if name == "#meta" {
            continue;
        }
        if !names.contains(name.as_str()) {
            return Err(malformed(format!("unknown state variable {name}")));
        }
        result.insert(name.clone(), decode(value)?);
    }
    if result.len() != names.len() {
        return Err(malformed("a state omits model variables"));
    }
    Ok(result)
}

struct Label<'a> {
    call: &'a str,
    actor: Option<&'a str>,
    accepted: bool,
}

fn label(state: &Json) -> Result<Option<Label<'_>>> {
    let Some(meta) = state.get("#meta") else {
        return Ok(None);
    };
    if !matches!(meta, Json::Object(_)) {
        return Err(malformed("expected a #meta object"));
    }
    let Some(zin) = meta.get("zin") else {
        return Ok(None);
    };
    let Json::Object(fields) = zin else {
        return Err(malformed("expected a #meta.zin object"));
    };
    if fields
        .iter()
        .any(|(k, _)| !matches!(k.as_str(), "call" | "actor" | "outcome"))
    {
        return Err(malformed("unknown #meta.zin field"));
    }
    let call = zin
        .get("call")
        .and_then(Json::as_str)
        .ok_or_else(|| malformed("expected #meta.zin.call"))?;
    let actor = zin
        .get("actor")
        .map(|v| {
            v.as_str()
                .ok_or_else(|| malformed("expected an actor name"))
        })
        .transpose()?;
    let accepted = match zin.get("outcome") {
        None => true,
        Some(v) if v.as_str() == Some("accepted") => true,
        Some(v) if v.as_str() == Some("rejected") => false,
        _ => return Err(malformed("expected accepted or rejected outcome")),
    };
    Ok(Some(Label {
        call,
        actor,
        accepted,
    }))
}

pub(crate) fn import(spec: &Spec, doc: &Json) -> Result<String> {
    replay(&model(spec)?, doc)
}

fn replay(model: &Model, doc: &Json) -> Result<String> {
    unique_keys(doc)?;
    if doc
        .get("#meta")
        .is_some_and(|meta| !matches!(meta, Json::Object(_)))
    {
        return Err(malformed("expected trace metadata to be an object"));
    }
    if doc.get("loop").is_some() {
        return Err(malformed("loop traces are unsupported"));
    }
    if let Some(params) = doc.get("params")
        && !matches!(params, Json::Array(p) if p.is_empty())
    {
        return Err(malformed("trace parameters are unsupported"));
    }
    let names = variables(model);
    let Some(Json::Array(vars)) = doc.get("vars") else {
        return Err(malformed("expected vars"));
    };
    if vars.len() != names.len()
        || vars
            .iter()
            .filter_map(Json::as_str)
            .collect::<BTreeSet<_>>()
            != names
    {
        return Err(malformed("vars must list every model field once"));
    }
    let Some(Json::Array(states)) = doc.get("states") else {
        return Err(malformed("expected states"));
    };
    let (first, rest) = states
        .split_first()
        .ok_or_else(|| malformed("empty trace"))?;
    if label(first)?.is_some() {
        return Err(malformed("the initial state has no incoming call"));
    }
    let mut current = model.initial.clone();
    if state(first, &names)? != model.decode(&current) {
        return Err(mismatch("initial state differs"));
    }
    let mut locals = model.new_locals();
    let mut events = String::new();
    if rest.len().saturating_mul(model.call_count()) > crate::explore::MAX_TRANSITIONS {
        return Err(Error::of(
            ErrorKind::Limit,
            None,
            "ITF reconstruction exceeds the call budget",
        ));
    }
    for (offset, item) in rest.iter().enumerate() {
        let index = offset + 1;
        let wanted = state(item, &names)?;
        let label = label(item)?;
        let accepted = label.as_ref().is_none_or(|l| l.accepted);
        let mut found = None;
        for (i, call) in model.calls.iter().enumerate() {
            let id = index32(i);
            let action = &model.actions[call.action];
            if let Some(l) = &label
                && (l.call != model.call_text(id)
                    || l.actor.is_some_and(|a| Some(a) != action.actor.as_deref()))
            {
                continue;
            }
            let next = model.step(id, &current, &mut locals);
            let candidate = match next {
                Ok(Some(next)) if accepted => next,
                Ok(None) if !accepted => current.clone(),
                Err(fault) if label.is_some() => {
                    return Err(mismatch(format!("state {index}: {}", fault.message)));
                }
                _ => continue,
            };
            if model.decode(&candidate) != wanted {
                continue;
            }
            if found.is_some() {
                return Err(mismatch(format!(
                    "ambiguous call into state {index}; supply #meta.zin.call"
                )));
            }
            found = Some((id, candidate, action));
        }
        let (id, next, action) =
            found.ok_or_else(|| mismatch(format!("no matching call into state {index}")))?;
        current = next;
        let mut event = vec![
            ("action".into(), Json::str(&action.name)),
            (
                "args".into(),
                Json::Array(model.call_values(id).iter().map(value_json).collect()),
            ),
            (
                "outcome".into(),
                Json::str(if accepted { "accepted" } else { "rejected" }),
            ),
            ("state".into(), crate::plan::state_json(&wanted)),
        ];
        if let Some(actor) = &action.actor {
            event.push(("actor".into(), Json::str(actor)));
        }
        let _ = writeln!(events, "{}", Json::Object(event).to_compact());
    }
    Ok(events)
}

pub(crate) fn export(spec: &Spec) -> Result<Json> {
    let model = model(spec)?;
    let error = verify(spec)
        .err()
        .ok_or_else(|| malformed("the checker found no violation"))?;
    if error.kind != ErrorKind::Violation {
        return Err(error);
    }
    if error
        .detail
        .as_ref()
        .is_some_and(|detail| detail.scenario_failure)
    {
        return Err(malformed(format!(
            "cannot export a failed scenario as a state witness: {}",
            error.message
        )));
    }
    let trace = error
        .trace
        .as_ref()
        .ok_or_else(|| malformed("the violation has no execution witness"))?;
    if trace.loop_from.is_some() {
        return Err(malformed("loop traces are unsupported"));
    }
    let actors: BTreeMap<_, _> = model
        .calls
        .iter()
        .enumerate()
        .filter_map(|(i, call)| {
            model.actions[call.action]
                .actor
                .as_ref()
                .map(|name| (model.call_text(index32(i)), name))
        })
        .collect();
    let mut states = Vec::new();
    let mut add = |value: &State, call: Option<&str>| -> Result<()> {
        let mut fields = value
            .iter()
            .map(|(k, v)| Ok((k.clone(), encode(v)?)))
            .collect::<Result<Vec<_>>>()?;
        if let Some(call) = call {
            let mut label = vec![("call".into(), Json::str(call))];
            if let Some(actor) = actors.get(call) {
                label.push(("actor".into(), Json::str((*actor).clone())));
            }
            fields.push(("#meta".into(), Json::object([("zin", Json::Object(label))])));
        }
        states.push(Json::Object(fields));
        Ok(())
    };
    add(&trace.initial, None)?;
    for step in &trace.steps {
        add(&step.state, Some(&step.call))?;
    }
    let doc = Json::object([
        (
            "vars",
            Json::Array(variables(&model).into_iter().map(Json::str).collect()),
        ),
        ("states", Json::Array(states)),
    ]);
    // Keep only witnesses whose concrete calls and state values actually replay.
    if doc.to_compact().len() > crate::source::MAX_SPEC_BYTES {
        return Err(Error::of(
            ErrorKind::Limit,
            None,
            "exported ITF witness exceeds 4 MiB",
        ));
    }
    replay(&model, &doc)?;
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{check_trace, parse};

    #[test]
    fn large_integers_and_maps_round_trip_without_float_conversion() {
        let spec = parse(
            r#"system "Tagged integers"
type key is one of first, second
state
  counts: map from key to 9007199254740993..9007199254740994 initially map {each: 9007199254740993}
always
  counts[first] is 9007199254740993
action advance(k: key)
  counts[k] becomes 9007199254740994
"#,
        )
        .unwrap();
        let doc = export(&spec).unwrap();
        assert!(
            doc.to_compact()
                .contains(r##""#bigint":"9007199254740994""##)
        );
        assert!(doc.to_compact().contains(r##""#map""##));
        let replay = import(&spec, &doc).unwrap();
        let report = check_trace(&model(&spec).unwrap(), &replay).unwrap();
        assert_eq!(report.events, 1);
        assert!(replay.contains(r#""args":["first"]"#));
    }

    #[test]
    fn ambiguous_steps_require_a_valid_call_actor_and_outcome() {
        let spec = parse(
            r#"system "Labels"
state
  on: boolean initially false
action first by human
  only when not on
  on becomes true
action second by worker
  on becomes true
"#,
        )
        .unwrap();
        let doc = |states: &str| {
            Json::parse(&format!(
                r#"{{"vars":["on"],"states":[{{"on":false}},{states}]}}"#
            ))
            .unwrap()
        };
        assert!(
            import(&spec, &doc(r#"{"on":true}"#))
                .unwrap_err()
                .message
                .contains("ambiguous")
        );
        let labeled = r##"{"on":true,"#meta":{"zin":{"call":"first","actor":"human"}}}"##;
        let refusal = r##"{"on":true,"#meta":{"zin":{"call":"first","actor":"human","outcome":"rejected"}}}"##;
        let replay = import(&spec, &doc(&format!("{labeled},{refusal}"))).unwrap();
        assert_eq!(
            check_trace(&model(&spec).unwrap(), &replay).unwrap().events,
            2
        );
        assert!(import(&spec, &doc(&labeled.replace("human", "worker"))).is_err());
        assert!(import(&spec, &doc(r#"{"on":false}"#)).is_err());
    }

    #[test]
    fn scenario_prefix_cannot_stand_in_for_the_failed_instruction() {
        let model = "system \"Lamp\"\nstate\n  lit: boolean initially false\naction pulse\n  only when not lit\n  lit becomes true\n";
        for steps in [
            "expect refusal of pulse",
            "pulse\n  pulse",
            "pulse\n  expect not lit",
        ] {
            let spec = parse(&format!("{model}scenario \"Refusal\"\n  {steps}\n")).unwrap();
            let error = export(&spec).unwrap_err();
            assert!(
                error.message.contains("cannot export a failed scenario"),
                "{error}"
            );
        }
    }

    #[test]
    fn rejects_loops_partial_states_and_duplicate_keys() {
        let spec = parse(include_str!("../tests/fixtures/itf/counter.zin")).unwrap();
        for bad in [
            r#"{"vars":["n"],"states":[{}]}"#,
            r##"{"vars":["n"],"states":[{"n":{"#bigint":"9007199254740993"}}],"loop":0}"##,
            r#"{"vars":[],"vars":["n"],"states":[{}]}"#,
            r#"{"vars":["n"],"states":[{"n":9007199254740993}]}"#,
        ] {
            assert!(import(&spec, &Json::parse(bad).unwrap()).is_err());
        }
    }
}

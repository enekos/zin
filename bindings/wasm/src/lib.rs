//! The Zin runtime monitor behind a one-function WebAssembly interface.
//!
//! The host writes a JSON request into memory it got from [`zin_alloc`],
//! calls [`zin_call`], reads the JSON response and frees both buffers with
//! [`zin_free`]. Requests name an `op`:
//!
//! | op | request | response |
//! | --- | --- | --- |
//! | `open` | `source`, or `entry` and `files` | `monitor`, `system`, `actions`, `fields` |
//! | `allows` | `monitor`, `action`, `args` | `allowed`, `reason` |
//! | `record` | `monitor`, `action`, `args`, `accepted` | `state`, or `divergence` |
//! | `allowed` | `monitor`, `actor` | `calls` |
//! | `confirm` | `monitor`, `state` | `divergence` when a field differs |
//! | `state` | `monitor` | `state` |
//! | `reset` | `monitor` | `state` |
//! | `close` | `monitor` | |
//!
//! Every response carries `ok`; a failed request has `ok: false`, `kind` and
//! `error`. A divergence is an answer, not a failure: `ok` stays true.
//!
//! The protocol is pure Rust over strings ([`handle`]) so it is tested
//! natively; only the three exports touch raw memory.

use std::cell::RefCell;
use std::collections::BTreeMap;
use zin::ast::{ActionCall, Value};
use zin::{ErrorKind, Json, Model, Monitor, arguments_from_json};

thread_local! {
    static MONITORS: RefCell<Vec<Option<Monitor>>> = const { RefCell::new(Vec::new()) };
}

type Reply = Result<Vec<(&'static str, Json)>, zin::Error>;

/// Answers one JSON request with one JSON response.
#[must_use]
pub fn handle(request: &str) -> String {
    let response = Json::parse(request)
        .map_err(|message| zin::Error::usage(format!("request: {message}")))
        .and_then(|request| dispatch(&request));
    let object = match response {
        Ok(mut fields) => {
            fields.insert(0, ("ok", Json::Bool(true)));
            fields
        }
        Err(error) => vec![
            ("ok", Json::Bool(false)),
            ("kind", Json::str(error.kind.label())),
            ("error", Json::str(error.report().to_string())),
        ],
    };
    Json::Object(object.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()).to_compact()
}

fn dispatch(request: &Json) -> Reply {
    let op = text(request, "op")?;
    if op == "open" {
        return open(request);
    }
    let id = request
        .get("monitor")
        .and_then(|id| match id {
            Json::Int(id) => usize::try_from(*id).ok(),
            _ => None,
        })
        .ok_or_else(|| zin::Error::usage("'monitor' must be the id open returned"))?;
    MONITORS.with_borrow_mut(|monitors| {
        let slot = monitors
            .get_mut(id)
            .ok_or_else(|| zin::Error::usage(format!("no open monitor {id}")))?;
        if op == "close" {
            *slot = None;
            return Ok(Vec::new());
        }
        let monitor = slot
            .as_mut()
            .ok_or_else(|| zin::Error::usage(format!("monitor {id} is closed")))?;
        run(op, monitor, request)
    })
}

fn open(request: &Json) -> Reply {
    let spec = match (request.get("source"), request.get("files")) {
        (Some(Json::Str(source)), None) => zin::parse(source)?,
        (None, Some(Json::Object(files))) => {
            let files: BTreeMap<String, String> = files
                .iter()
                .map(|(path, text)| match text {
                    Json::Str(text) => Ok((path.clone(), text.clone())),
                    _ => Err(zin::Error::usage(format!("file {path} must be a string"))),
                })
                .collect::<Result<_, _>>()?;
            zin::parse_sources(text(request, "entry")?, &files)?
        }
        _ => {
            return Err(zin::Error::usage(
                "open takes 'source', or 'entry' and 'files'",
            ));
        }
    };
    let model = Model::compile(&spec)?;
    let actions = model
        .actions
        .iter()
        .map(|action| {
            let mut entries = vec![
                ("name".to_owned(), Json::str(action.name.clone())),
                (
                    "params".to_owned(),
                    Json::Array(
                        action
                            .params
                            .iter()
                            .map(|p| Json::str(p.name.clone()))
                            .collect(),
                    ),
                ),
            ];
            if let Some(actor) = &action.actor {
                entries.push(("actor".to_owned(), Json::str(actor.clone())));
            }
            Json::Object(entries)
        })
        .collect();
    let fields = model
        .fields
        .iter()
        .map(|f| Json::str(f.name.clone()))
        .collect();
    let system = Json::str(model.name.clone());
    let id = MONITORS.with_borrow_mut(|monitors| {
        monitors.push(Some(Monitor::new(model)));
        monitors.len() - 1
    });
    Ok(vec![
        ("monitor", Json::Int(i64::try_from(id).unwrap_or(i64::MAX))),
        ("system", system),
        ("actions", Json::Array(actions)),
        ("fields", Json::Array(fields)),
    ])
}

fn run(op: &str, monitor: &mut Monitor, request: &Json) -> Reply {
    match op {
        "allows" => {
            let call = call(request)?;
            let allowed = monitor.allows(&call)?;
            let mut reply = vec![("allowed", Json::Bool(allowed))];
            if !allowed {
                reply.push((
                    "reason",
                    Json::str(format!(
                        "the specification refuses {} in state {}",
                        monitor.describe(&call)?,
                        zin::display_state(&monitor.state())
                    )),
                ));
            }
            Ok(reply)
        }
        "record" => {
            let accepted = match request.get("accepted") {
                None => true,
                Some(Json::Bool(flag)) => *flag,
                Some(_) => return Err(zin::Error::usage("'accepted' must be a boolean")),
            };
            match monitor.record(&call(request)?, accepted) {
                Ok(()) => Ok(vec![("state", state(monitor))]),
                Err(error) if error.kind == ErrorKind::Violation => divergence(error),
                Err(error) => Err(error),
            }
        }
        "allowed" => {
            let actor = match request.get("actor") {
                None | Some(Json::Null) => None,
                Some(Json::Str(actor)) => Some(actor.as_str()),
                Some(_) => return Err(zin::Error::usage("'actor' must be a string")),
            };
            let calls = monitor
                .allowed(actor)?
                .into_iter()
                .map(|allowed| {
                    Json::Object(vec![
                        ("action".to_owned(), Json::str(allowed.action)),
                        (
                            "args".to_owned(),
                            Json::Array(allowed.args.iter().map(value).collect()),
                        ),
                        ("text".to_owned(), Json::str(allowed.text)),
                    ])
                })
                .collect();
            Ok(vec![("calls", Json::Array(calls))])
        }
        "confirm" => {
            let Some(Json::Object(observed)) = request.get("state") else {
                return Err(zin::Error::usage("'state' must be an object"));
            };
            match monitor.confirm(observed) {
                Ok(()) => Ok(Vec::new()),
                Err(error) if error.kind == ErrorKind::Violation => divergence(error),
                Err(error) => Err(error),
            }
        }
        "state" => Ok(vec![("state", state(monitor))]),
        "reset" => {
            monitor.reset();
            Ok(vec![("state", state(monitor))])
        }
        other => Err(zin::Error::usage(format!("unknown op {other}"))),
    }
}

fn divergence(error: zin::Error) -> Reply {
    Ok(vec![("divergence", Json::str(error.message))])
}

fn text<'a>(request: &'a Json, key: &str) -> Result<&'a str, zin::Error> {
    request
        .get(key)
        .and_then(Json::as_str)
        .ok_or_else(|| zin::Error::usage(format!("'{key}' must be a string")))
}

fn call(request: &Json) -> Result<ActionCall, zin::Error> {
    let arguments = arguments_from_json(request.get("args")).map_err(zin::Error::usage)?;
    Ok(ActionCall::new(text(request, "action")?, arguments))
}

fn state(monitor: &Monitor) -> Json {
    Json::Object(
        monitor
            .state()
            .iter()
            .map(|(name, item)| (name.clone(), value(item)))
            .collect(),
    )
}

fn value(item: &Value) -> Json {
    zin::value_json(item)
}

// The WebAssembly boundary. Buffers are `Vec<u8>` allocations of exactly the
// requested length, handed out and taken back whole.

/// Reserves `len` bytes for the host to write a request into.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn zin_alloc(len: usize) -> *mut u8 {
    let mut buffer = std::mem::ManuallyDrop::new(vec![0u8; len]);
    buffer.as_mut_ptr()
}

/// Releases a buffer from [`zin_alloc`] or a response from [`zin_call`].
///
/// # Safety
///
/// `ptr` and `len` must describe one live buffer this module handed out.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zin_free(ptr: *mut u8, len: usize) {
    // SAFETY: the caller returns a buffer allocated here with this length.
    drop(unsafe { Vec::from_raw_parts(ptr, len, len) });
}

/// Answers the request in `ptr[..len]`. The response's address is in the
/// high 32 bits of the result and its length in the low 32 bits.
///
/// # Safety
///
/// `ptr[..len]` must be a buffer from [`zin_alloc`] holding UTF-8 JSON.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zin_call(ptr: *const u8, len: usize) -> u64 {
    // SAFETY: the caller wrote `len` bytes at `ptr`, which this module allocated.
    let request = unsafe { std::slice::from_raw_parts(ptr, len) };
    let response = match std::str::from_utf8(request) {
        Ok(request) => handle(request),
        Err(_) => handle("not json"),
    };
    let mut bytes = std::mem::ManuallyDrop::new(response.into_bytes().into_boxed_slice());
    let (address, length) = (bytes.as_mut_ptr() as u64, bytes.len() as u64);
    (address << 32) | length
}

#[cfg(test)]
mod tests {
    use super::handle;

    const SPEC: &str = "system \"Switch\"\nstate\n  on: boolean initially false\naction flip by agent\n  on becomes not on\naction lock by operator\n  only when on\n  on becomes on\n";

    fn ask(request: &str) -> zin::Json {
        zin::Json::parse(&handle(request)).unwrap()
    }

    fn open() -> i64 {
        let request = format!(
            "{{\"op\":\"open\",\"source\":{}}}",
            zin::Json::str(SPEC).to_compact()
        );
        match ask(&request).get("monitor") {
            Some(zin::Json::Int(id)) => *id,
            other => panic!("no monitor: {other:?}"),
        }
    }

    #[test]
    fn answers_records_and_reports_divergence() {
        let id = open();
        let lock = format!("{{\"op\":\"allows\",\"monitor\":{id},\"action\":\"lock\"}}");
        assert_eq!(ask(&lock).get("allowed"), Some(&zin::Json::Bool(false)));
        let flip = format!("{{\"op\":\"record\",\"monitor\":{id},\"action\":\"flip\"}}");
        assert!(ask(&flip).get("divergence").is_none());
        assert_eq!(ask(&lock).get("allowed"), Some(&zin::Json::Bool(true)));
        let refused = format!(
            "{{\"op\":\"record\",\"monitor\":{id},\"action\":\"lock\",\"accepted\":false}}"
        );
        let reply = ask(&refused);
        assert_eq!(reply.get("ok"), Some(&zin::Json::Bool(true)));
        assert!(reply.get("divergence").is_some());
        let agent = format!("{{\"op\":\"allowed\",\"monitor\":{id},\"actor\":\"operator\"}}");
        assert!(handle(&agent).contains("\"text\":\"lock\""));
    }

    #[test]
    fn failures_carry_their_kind() {
        let reply = ask("{\"op\":\"allows\",\"monitor\":9999,\"action\":\"flip\"}");
        assert_eq!(reply.get("kind").and_then(zin::Json::as_str), Some("usage"));
        let reply = ask("{\"op\":\"open\",\"source\":\"system \\\"x\\\"\\nnonsense\"}");
        assert_eq!(reply.get("kind").and_then(zin::Json::as_str), Some("spec"));
        let id = open();
        let closed = format!("{{\"op\":\"close\",\"monitor\":{id}}}");
        assert_eq!(ask(&closed).get("ok"), Some(&zin::Json::Bool(true)));
        let after = format!("{{\"op\":\"state\",\"monitor\":{id}}}");
        assert!(handle(&after).contains("is closed"));
    }
}

use super::Output;
use super::input::{Arguments, load_spec, read};
use super::json::error_json;
use crate::{Error, Json, Result, certificate};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Refuse an occupied destination before spending the check on it. `save`
/// still decides atomically, since the path can appear in the meantime.
pub(super) fn vacant(path: &str) -> Result<()> {
    if Path::new(path).symlink_metadata().is_ok() {
        return Err(Error::usage(format!(
            "cannot create certificate {path}: it already exists, choose a new path"
        )));
    }
    Ok(())
}

/// Publish only a complete file, without replacing an input or prior proof.
pub(super) fn save(path: &str, data: &str) -> Result<()> {
    let path = Path::new(path);
    let fail = |e| Error::usage(format!("cannot create certificate {}: {e}", path.display()));
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let temp = path.with_file_name(format!(
        ".zin-proof-{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = fs::File::create_new(&temp).map_err(fail)?;
    let result = (|| {
        file.write_all(data.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::hard_link(&temp, path)
    })();
    let _ = fs::remove_file(temp);
    result.map_err(fail)
}

pub(super) fn verify(args: &[String]) -> Result<Output> {
    let arguments = Arguments::parse(args, &["against", "format", "out"])?;
    let [path, proof] = arguments.positional.as_slice() else {
        return Err(Error::usage(
            "verify needs a specification and a safety certificate",
        ));
    };
    let revisions = arguments
        .options
        .iter()
        .filter(|(k, _)| k == "against")
        .map(|(_, v)| v)
        .collect::<Vec<_>>();
    let out = arguments.option("out");
    if let Some(output) = out
        && (output.is_empty()
            || output == "-"
            || revisions.len() != 1
            || arguments.options.iter().filter(|(k, _)| k == "out").count() != 1)
    {
        return Err(Error::usage(
            "--out needs one new file and exactly one --against revision",
        ));
    }
    if let Some(output) = out {
        vacant(output)?;
    }
    if [path, proof]
        .into_iter()
        .chain(revisions.iter().copied())
        .filter(|p| p.as_str() == "-")
        .count()
        > 1
    {
        return Err(Error::usage("only one input may use standard input"));
    }
    let json = match arguments.option("format") {
        Some("json") => true,
        Some("text") | None => false,
        _ => {
            return Err(Error::usage(
                "verify supports --format text or --format json",
            ));
        }
    };
    let mut current = path;
    let result: Result<Output> = (|| {
        let spec = load_spec(path)?;
        let text = read(proof, certificate::MAX_BYTES)?;
        let session = certificate::verify(&spec, &text)?;
        let mut stdout = String::new();
        let mut results = Vec::new();
        let mut record = |file: &str, summary: certificate::Summary<'_>| {
            if json {
                results.push(summary.json(file));
            } else {
                stdout.push_str(&summary.text());
            }
        };
        record(path, session.summary());
        for revision in revisions {
            current = revision;
            let candidate = load_spec(revision)?;
            let (summary, updated) = session.compare(&candidate, out.is_some()).map_err(|mut err| {
                if err.kind == crate::ErrorKind::Violation {
                    err.message = format!(
                        "the baseline cover cannot certify {revision}: {}. Run zin check on the revision to test reachability",
                        err.message
                    );
                }
                err
            })?;
            if let (Some(destination), Some(data)) = (out, updated) {
                save(destination, &data)?;
            }
            record(revision, summary);
        }
        if json {
            stdout = Json::object([
                ("zin", Json::str("safety-report/1")),
                ("ok", Json::Bool(true)),
                ("results", Json::Array(results)),
            ])
            .to_compact()
                + "\n";
        } else {
            stdout.push_str("Only state invariants are certified. Other properties and scenarios are outside this proof.\n");
        }
        Ok(Output::ok(stdout))
    })();
    match result {
        Err(err) if json => Ok(Output {
            code: err.kind.exit_code(),
            stdout: Json::object([
                ("zin", Json::str("safety-report/1")),
                ("ok", Json::Bool(false)),
                ("file", Json::str(current)),
                ("error", error_json(&err)),
            ])
            .to_compact()
                + "\n",
            stderr: String::new(),
        }),
        other => other,
    }
}

pub(super) fn prove(args: &[String]) -> Result<Output> {
    use std::process::{Command, Stdio};
    let arguments = Arguments::parse(args, &["backend", "format"])?;
    if arguments.option("backend") != Some("lean") {
        return Err(Error::usage("prove requires --backend lean"));
    }
    let emit = match arguments.option("format") {
        Some("lean") => true,
        Some("text") | None => false,
        _ => {
            return Err(Error::usage(
                "prove supports --format text or --format lean",
            ));
        }
    };
    let spec = load_spec(arguments.one("specification")?)?;
    let source = certificate::lean::generate(&spec)?;
    let failure = |err| Error::usage(format!("could not run Lean 4: {err}"));
    let mut child = Command::new("lean")
        .args([
            "--stdin",
            "-DwarningAsError=true",
            "-j1",
            "-M1024",
            "-T500000",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failure)?;
    let mut input = child
        .stdin
        .take()
        .ok_or_else(|| Error::usage("missing Lean input pipe"))?;
    // Feed Lean from another thread so that neither side can block on a full
    // pipe, and so that an early exit reports Lean's message, not ours.
    let (written, result) = std::thread::scope(|scope| {
        let bytes = source.as_bytes();
        let writer = scope.spawn(move || input.write_all(bytes));
        let result = child.wait_with_output();
        (writer.join(), result)
    });
    let result = result.map_err(failure)?;
    let stdout = String::from_utf8_lossy(&result.stdout);
    if !matches!(written, Ok(Ok(())))
        || !result.status.success()
        || !stdout
            .lines()
            .any(|line| line.starts_with("ZinProof.safety "))
    {
        let detail = format!("{stdout}{}", String::from_utf8_lossy(&result.stderr));
        return Err(Error::usage(format!(
            "unproved: Lean did not confirm the unbounded invariant\n{}",
            detail.chars().take(4000).collect::<String>()
        )));
    }
    if emit {
        return Ok(Output::ok(source));
    }
    Ok(Output::ok(format!(
        "Lean proved preservation and initial safety for {} over mathematical integers.\nAll field and parameter bounds are dropped. Only ordinary always/never claims are covered.\nRun zin check separately for finite ranges, arithmetic faults and other properties.\n",
        spec.name
    )))
}

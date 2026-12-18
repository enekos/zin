use super::{Arguments, Output, load_spec, ok, read};
use crate::{Error, Result, certificate};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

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
    let arguments = Arguments::parse(args, &[])?;
    let [path, proof] = arguments.positional.as_slice() else {
        return Err(Error::usage(
            "verify needs a specification and a safety certificate",
        ));
    };
    if path == "-" && proof == "-" {
        return Err(Error::usage(
            "the specification and certificate cannot both use standard input",
        ));
    }
    let spec = load_spec(path)?;
    let text = read(proof, certificate::MAX_BYTES)?;
    Ok(ok(certificate::verify(&spec, &text)?))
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
    let write = child
        .stdin
        .take()
        .ok_or_else(|| Error::usage("missing Lean input pipe"))?
        .write_all(source.as_bytes());
    let result = child.wait_with_output().map_err(failure)?;
    write.map_err(failure)?;
    let stdout = String::from_utf8_lossy(&result.stdout);
    if !result.status.success()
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
        return Ok(ok(source));
    }
    Ok(ok(format!(
        "Lean proved preservation and initial safety for {} over mathematical integers.\nAll field and parameter bounds are dropped. Only ordinary always/never claims are covered.\nRun zin check separately for finite ranges, arithmetic faults and other properties.\n",
        spec.name
    )))
}

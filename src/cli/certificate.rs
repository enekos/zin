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

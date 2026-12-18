//! Logs of one JSON object per line: `zin trace` events and `zin linearize`
//! histories.

use crate::json::Json;
use crate::{Error, Result};
use std::io::{BufRead, Read as _};

/// One event or call. Without it a log with no line breaks is buffered whole.
const MAX_LINE_BYTES: u64 = 16 * 1024 * 1024;

/// A usage error on line `line` of a log named `what` ("trace", "history").
pub(crate) fn malformed(what: &str, line: usize, message: impl AsRef<str>) -> Error {
    Error::usage(format!("{what} line {line}: {}", message.as_ref()))
}

/// Calls `handle` with each line's number and object, skipping blank lines.
/// The byte limit applies to the whole input, blank lines included; one
/// extra byte tells the end of the input from a truncated last line.
pub(crate) fn each_object(
    reader: impl BufRead,
    limit: u64,
    what: &str,
    mut handle: impl FnMut(usize, Json) -> Result<()>,
) -> Result<()> {
    let mut reader = reader.take(limit.saturating_add(1));
    let mut consumed = 0u64;
    let mut line = 0;
    let mut text = String::new();
    loop {
        line += 1;
        text.clear();
        let bytes = (&mut reader)
            .take(MAX_LINE_BYTES + 1)
            .read_line(&mut text)
            .map_err(|e| malformed(what, line, e.to_string()))?;
        if bytes == 0 {
            return Ok(());
        }
        if bytes as u64 > MAX_LINE_BYTES {
            return Err(malformed(
                what,
                line,
                format!("longer than {MAX_LINE_BYTES} bytes"),
            ));
        }
        consumed += bytes as u64;
        if consumed > limit {
            return Err(Error::usage(format!("{what} is larger than {limit} bytes")));
        }
        if text.trim().is_empty() {
            continue;
        }
        let event = Json::parse(&text).map_err(|message| malformed(what, line, message))?;
        if !matches!(event, Json::Object(_)) {
            return Err(malformed(what, line, "each line must be a JSON object"));
        }
        handle(line, event)?;
    }
}

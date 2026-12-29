//! Command-line arguments, and the files they name.
use crate::check::{Options, Verification, verify};
use crate::{Error, Result, Spec, parse, parse_file};
use std::io::{BufRead, BufReader, Read as _};

pub(super) const MAX_SPEC_BYTES: u64 = crate::source::MAX_SPEC_BYTES as u64;

pub(super) struct Arguments {
    pub(super) positional: Vec<String>,
    pub(super) options: Vec<(String, String)>,
    flags: Vec<String>,
}

impl Arguments {
    pub(super) fn parse(args: &[String], valued: &[&str]) -> Result<Self> {
        Self::parse_with_flags(args, valued, &[])
    }

    /// As [`Arguments::parse`], where the options in `flags` take no value.
    pub(super) fn parse_with_flags(
        args: &[String],
        valued: &[&str],
        flags: &[&str],
    ) -> Result<Self> {
        let mut parsed = Self {
            positional: Vec::new(),
            options: Vec::new(),
            flags: Vec::new(),
        };
        let mut rest = args.iter();
        while let Some(argument) = rest.next() {
            if let Some(name) = argument.strip_prefix("--") {
                if flags.contains(&name) {
                    parsed.flags.push(name.to_string());
                    continue;
                }
                if !valued.contains(&name) {
                    return Err(Error::usage(format!("unknown option --{name}")));
                }
                let value = rest
                    .next()
                    .ok_or_else(|| Error::usage(format!("--{name} needs a value")))?;
                parsed.options.push((name.to_string(), value.clone()));
            } else {
                parsed.positional.push(argument.clone());
            }
        }
        Ok(parsed)
    }

    pub(super) fn option(&self, name: &str) -> Option<&str> {
        self.options
            .iter()
            .rev()
            .find(|(option, _)| option == name)
            .map(|(_, value)| value.as_str())
    }

    pub(super) fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|flag| flag == name)
    }

    pub(super) fn one(&self, what: &str) -> Result<&str> {
        match self.positional.as_slice() {
            [only] => Ok(only),
            _ => Err(Error::usage(format!("expected exactly one {what}"))),
        }
    }

    /// The value of a numeric option, which must be at least 1.
    pub(super) fn positive(&self, name: &str) -> Result<Option<usize>> {
        let Some(value) = self.option(name) else {
            return Ok(None);
        };
        match value.parse() {
            Ok(number) if number > 0 => Ok(Some(number)),
            _ => Err(Error::usage(format!("--{name} needs a positive integer"))),
        }
    }

    /// Whether `--format` asks for JSON rather than text.
    pub(super) fn json(&self) -> Result<bool> {
        match self.option("format") {
            None | Some("text") => Ok(false),
            Some("json") => Ok(true),
            Some(other) => Err(Error::usage(format!("unknown format '{other}'"))),
        }
    }

    /// With symmetry reduction unless `--symmetry off`.
    pub(super) fn verify_options(&self) -> Result<Options> {
        let symmetry = match self.option("symmetry") {
            None | Some("on") => true,
            Some("off") => false,
            Some(other) => {
                return Err(Error::usage(format!(
                    "--symmetry is on or off, not '{other}'"
                )));
            }
        };
        Ok(Options { symmetry })
    }

    /// The whole specification, or the one part `--component` names.
    pub(super) fn verify_component(&self, spec: &Spec) -> Result<Verification> {
        match self.option("component") {
            Some(name) => crate::verify_component(spec, name),
            None => verify(spec),
        }
    }
}

/// The file at `path`, or standard input for `-`.
pub(super) fn open(path: &str) -> Result<Box<dyn BufRead>> {
    if path == "-" {
        return Ok(Box::new(std::io::stdin().lock()));
    }
    let file = std::fs::File::open(path)
        .map_err(|error| Error::usage(format!("cannot read {path}: {error}")))?;
    Ok(Box::new(BufReader::new(file)))
}

/// The text of the file at `path`, or of standard input, up to `limit` bytes.
pub(super) fn read(path: &str, limit: u64) -> Result<String> {
    let mut text = String::new();
    open(path)?
        .take(limit + 1)
        .read_to_string(&mut text)
        .map_err(|error| Error::usage(format!("cannot read {path}: {error}")))?;
    if u64::try_from(text.len()).unwrap_or(u64::MAX) > limit {
        return Err(Error::usage(format!("{path} is larger than {limit} bytes")));
    }
    Ok(text)
}

/// A file with its includes, or a self-contained specification on standard input.
pub(super) fn load_spec(path: &str) -> Result<Spec> {
    if path == "-" {
        parse(&read(path, MAX_SPEC_BYTES)?)
    } else {
        parse_file(path)
    }
}

pub(super) fn load(path: &str) -> Result<Verification> {
    verify(&load_spec(path)?)
}

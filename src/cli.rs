//! The `zin` command line, as a library function so it can be tested.

use crate::audit::{MutantFate, audit};
use crate::check::{Options, verify_with};
use crate::induction::check_induction;
use crate::json::Json;
use crate::linearize::{DEFAULT_SEARCH_LIMIT, check_history_reader};
use crate::mermaid::{sequence_diagram, state_diagram};
use crate::observe::adequacy;
use crate::plan::{Cover, Plan, PlanOptions, TestKind};
use crate::report::render_markdown;
use crate::scaffold::{Framework, scaffold};
use crate::trace::check_trace_reader;
use crate::{Error, ErrorKind, Result};
use std::fmt::Write as _;

mod assumptions;
mod certificate;
mod input;
mod json;
mod text;

use input::{Arguments, MAX_SPEC_BYTES, load, load_spec, open, read};
use json::check_json;
use text::{induction_text, known_text};

const MAX_TRACE_BYTES: u64 = 1024 * 1024 * 1024;

pub const USAGE: &str = "\
zin - specifications you can prove, then run against your code

usage:
  zin help [command]                    show all commands or one command's usage
  zin check <spec>... [--format json] [--symmetry on|off] [--inductive | --require-inductive] [--fix]
                                        prove every property over every reachable state;
                                        --inductive also asks whether every call from any
                                        state satisfying the always/never properties keeps them;
                                        --require-inductive requires a nonempty inductive invariant;
                                        --fix applies each fix a diagnostic is sure of
  zin check <spec> --certificate FILE   create a new safety/1 proof of ordinary always/never claims
  zin prove <spec> --backend lean [--format text|lean]
                                        prove integer invariants with all numeric bounds removed
  zin verify <spec> <certificate> [--against REVISION]... [--out FILE] [--format text|json]
                                        check a finite proof and reuse unchanged safety obligations
  zin refine <abstract> <concrete> [--field abstract=concrete] [--action abstract=concrete] [--max-pairs N]
                                        compare visible state and accepted or refused calls
  zin plan <spec> [--out FILE] [--cover transitions|states|actions|scenarios|pairs] [--max-steps N] [--step-budget N] [--pair-limit N]
           [--component NAME] [--observe FIELDS] [--restore]
                                        derive the conformance test plan (JSON);
                                        --component NAME tests one block of a composition;
                                        --observe a,b adds tests that confirm each state
                                        reached when observe() returns only those fields;
                                        --restore starts tours at the states they cover,
                                        for runners whose adapter has restore() (plan/2)
  zin observe <spec> [--fields a,b] [--component NAME]
                                        which states a test run can tell apart when observe()
                                        returns those fields (none: accepted/rejected only)
  zin trace <spec> <events.jsonl|-> [--symmetry on|off]
                                        check a recorded execution against the specification
  zin linearize <spec> <history.jsonl|-> [--search-limit N] [--symmetry on|off]
                                        check a concurrent history (calls that overlap in time)
                                        for an order the specification accepts
  zin audit <spec>                      mutate the specification; list changes nothing notices
  zin audit <spec> --assumptions [--max-subsets N] [--format text|json]
                                        show which fairness promises each property needs
  zin types <spec>                      emit TypeScript declarations for an adapter
  zin doctor <spec> --binding FILE      diagnose a Playwright adapter exported by FILE
                                        (exit 1: findings, 2: setup problem)
  zin init <framework> <spec> [--url URL]
                                        print a test skeleton; --url inspects a page (playwright)
                                        (pytest, unittest, jest, vitest, node, playwright,
                                        testing-library, go, rust)
  zin report <spec>                     Markdown report with Mermaid diagrams
  zin diagram <spec> [scenario]         Mermaid state diagram, or one scenario's sequence diagram
  zin explain [code]                    what a diagnostic code means and how to fix it;
                                        without a code, list them

exit codes: 0 ok, 1 the specification or implementation is wrong, 2 the input could not be used";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub code: u8,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    fn new(code: u8, stdout: String) -> Self {
        Self {
            code,
            stdout,
            stderr: String::new(),
        }
    }

    fn ok(stdout: String) -> Self {
        Self::new(0, stdout)
    }

    /// A report that exits 1 when it `found` something wrong.
    fn finding(found: bool, stdout: String) -> Self {
        Self::new(u8::from(found), stdout)
    }
}

fn check(args: &[String]) -> Result<Output> {
    let arguments = Arguments::parse_with_flags(
        args,
        &["format", "symmetry", "certificate"],
        &["inductive", "require-inductive", "fix"],
    )?;
    let require_inductive = arguments.flag("require-inductive");
    let inductive = require_inductive || arguments.flag("inductive");
    let fix = arguments.flag("fix");
    let json = arguments.json()?;
    let mut options = arguments.verify_options()?;
    let proof = arguments.option("certificate");
    if let Some(output) = proof {
        arguments.one("specification for --certificate")?;
        if output.is_empty()
            || output == "-"
            || fix
            || arguments.option("symmetry") == Some("on")
            || arguments
                .options
                .iter()
                .filter(|(k, _)| k == "certificate")
                .count()
                != 1
        {
            return Err(Error::usage(
                "--certificate needs one new file and cannot use --fix or --symmetry on",
            ));
        }
        certificate::vacant(output)?;
        options.symmetry = false;
    }
    if arguments.positional.is_empty() {
        return Err(Error::usage("check needs at least one specification file"));
    }
    let mut output = Output::ok(String::new());
    let mut results = Vec::new();
    for path in &arguments.positional {
        if fix {
            // Standard output is one JSON document when --format json asks for it.
            let log = if json {
                &mut output.stderr
            } else {
                &mut output.stdout
            };
            apply_fixes(path, options, log)?;
        }
        let spec = load_spec(path);
        let mut induction = None;
        let result = spec.as_ref().map_err(Clone::clone).and_then(|source| {
            let verification = verify_with(source, options)?;
            if inductive {
                let checked = induction.insert(check_induction(&verification)?);
                if require_inductive && checked.properties == 0 {
                    return Err(Error::of(
                        ErrorKind::Violation,
                        None,
                        "induction requires at least one ordinary always or never property",
                    ));
                }
                if require_inductive && !checked.holds() {
                    return Err(Error::of(
                        ErrorKind::Violation,
                        None,
                        "the safety properties hold on reachable states but are not inductive",
                    ));
                }
            }
            if let Some(path) = proof {
                certificate::save(path, &crate::certificate::issue(source, &verification)?)?;
            }
            Ok(verification)
        });
        if let Err(error) = &result {
            output.code = output.code.max(error.kind.exit_code());
        }
        if json {
            results.push(check_json(
                path,
                spec.as_ref().ok(),
                &result,
                induction.as_ref(),
            ));
            continue;
        }
        match &result {
            Ok(verification) => {
                let _ = writeln!(output.stdout, "ok {}", verification.summary());
                output.stdout.push_str(&known_text(verification));
                if proof.is_some() {
                    output.stdout.push_str(
                        "wrote safety/1 certificate for ordinary always/never claims only\n",
                    );
                }
                for note in &verification.notes {
                    let _ = writeln!(output.stdout, "  note: {note}");
                }
            }
            Err(error)
                if error
                    .source_span()
                    .is_some_and(|span| !span.file.is_empty()) =>
            {
                let _ = writeln!(output.stderr, "{}: {}", error.kind.label(), error.report());
            }
            Err(error) => {
                let _ = writeln!(
                    output.stderr,
                    "{path}: {}: {}",
                    error.kind.label(),
                    error.report()
                );
            }
        }
        if let Some(induction) = &induction {
            let stream = if result.is_ok() {
                &mut output.stdout
            } else {
                &mut output.stderr
            };
            stream.push_str(&induction_text(spec.as_ref().ok(), induction));
        }
    }
    if json {
        let _ = writeln!(
            output.stdout,
            "{}",
            Json::object([
                ("zin", Json::str("check/1")),
                ("results", Json::Array(results)),
            ])
            .to_compact()
        );
    }
    Ok(output)
}

/// The most fixes `check --fix` applies to one specification.
const MAX_FIXES: usize = 64;

/// Apply the fix of each error that has exactly one, checking again after
/// each, until the specification checks or an error has no single fix.
fn apply_fixes(path: &str, options: Options, log: &mut String) -> Result<()> {
    if path == "-" {
        return Err(Error::usage("--fix needs files, not standard input"));
    }
    for _ in 0..MAX_FIXES {
        let Err(error) = load_spec(path).and_then(|spec| verify_with(&spec, options)) else {
            return Ok(());
        };
        let mut fixes = error.fixes();
        let (Some(fix), None) = (fixes.next(), fixes.next()) else {
            return Ok(());
        };
        let original = replace_span(fix)?;
        let _ = writeln!(
            log,
            "fixed {}:{}:{}: {original} -> {}",
            fix.span.file, fix.span.line, fix.span.column, fix.replacement
        );
    }
    Ok(())
}

/// Write `fix` into its file and return the text it replaced.
fn replace_span(fix: &crate::Fix) -> Result<String> {
    let span = &fix.span;
    let text = read(&span.file, MAX_SPEC_BYTES)?;
    let mut lines: Vec<&str> = text.split_inclusive('\n').collect();
    let unusable = || {
        Error::usage(format!(
            "cannot apply the fix at {}:{}",
            span.file, span.line
        ))
    };
    let line = lines
        .get_mut(span.line.wrapping_sub(1))
        .ok_or_else(unusable)?;
    let chars: Vec<char> = line.chars().collect();
    let (start, end) = (span.column.wrapping_sub(1), span.end_column.wrapping_sub(1));
    let original: String = chars.get(start..end).ok_or_else(unusable)?.iter().collect();
    if original == fix.replacement {
        return Err(unusable());
    }
    let fixed: String = chars[..start]
        .iter()
        .chain(fix.replacement.chars().collect::<Vec<_>>().iter())
        .chain(&chars[end..])
        .collect();
    *line = &fixed;
    std::fs::write(&span.file, lines.concat())
        .map_err(|e| Error::usage(format!("cannot write {}: {e}", span.file)))?;
    Ok(original)
}

fn explain(args: &[String]) -> Result<Output> {
    let arguments = Arguments::parse(args, &[])?;
    let Some(code) = arguments.positional.first() else {
        let mut out = String::new();
        for explanation in crate::explanations() {
            let _ = writeln!(out, "{:<30}{}", explanation.code, explanation.summary);
        }
        return Ok(Output::ok(out));
    };
    let explanation = crate::explanation(code).ok_or_else(|| {
        Error::usage(format!("unknown code '{code}'; zin explain lists them")).suggest_closest(
            code,
            crate::explanations()
                .iter()
                .map(|explanation| explanation.code),
        )
    })?;
    Ok(Output::ok(format!(
        "{}: {}\n{}",
        explanation.code,
        explanation.summary,
        explanation.body()
    )))
}

fn plan(args: &[String]) -> Result<Output> {
    let arguments = Arguments::parse_with_flags(
        args,
        &[
            "out",
            "cover",
            "max-steps",
            "step-budget",
            "pair-limit",
            "component",
            "observe",
        ],
        &["restore"],
    )?;
    let mut options = PlanOptions {
        restore: arguments.flag("restore"),
        ..PlanOptions::default()
    };
    if let Some(cover) = arguments.option("cover") {
        options.cover = Cover::parse(cover)?;
    }
    options.max_steps = arguments
        .positive("max-steps")?
        .unwrap_or(options.max_steps);
    options.step_budget = arguments
        .positive("step-budget")?
        .unwrap_or(options.step_budget);
    if let Some(limit) = arguments.positive("pair-limit")? {
        let Cover::Pairs { .. } = options.cover else {
            return Err(Error::usage("--pair-limit needs --cover pairs"));
        };
        options.cover = Cover::Pairs { limit: Some(limit) };
    }
    let spec = load_spec(arguments.one("specification file")?)?;
    let verification = arguments.verify_component(&spec)?;
    let plan = match arguments.option("observe") {
        Some(fields) => Plan::build_observing(&verification, &options, &field_list(fields))?,
        None => Plan::build(&verification, &options)?,
    };
    let blind = plan
        .identification
        .as_ref()
        .map_or(0, |identification| identification.blind_states);
    let stderr = if blind > 0 {
        format!(
            "warning: {} cannot be told from another under this observation; run zin observe\n",
            crate::counted(blind, "state", "states")
        )
    } else {
        String::new()
    };
    let entry = std::path::Path::new(arguments.one("specification file")?);
    let base = entry.parent().unwrap_or(std::path::Path::new(""));
    let locations = verification
        .model
        .actions
        .iter()
        .filter_map(|action| {
            let span = spec.statement_span(action.line)?;
            let file = std::path::Path::new(&span.file).strip_prefix(base).ok()?;
            Some((
                action.name.clone(),
                Json::object([
                    ("file", Json::str(file.to_string_lossy().replace('\\', "/"))),
                    ("line", Json::count(span.line)),
                    ("column", Json::count(span.column)),
                ]),
            ))
        })
        .collect();
    let mut json = plan.to_json(&verification);
    if let Json::Object(entries) = &mut json {
        entries.push(("action_locations".to_string(), Json::Object(locations)));
    }
    let mut text = json.to_compact();
    text.push('\n');
    let stdout = match arguments.option("out") {
        Some(path) => {
            std::fs::write(path, text)
                .map_err(|error| Error::usage(format!("cannot write {path}: {error}")))?;
            format!(
                "ok {}\nplan: {} -> {path}\n",
                verification.summary(),
                plan.summary()
            )
        }
        None => text,
    };
    Ok(Output {
        stderr,
        ..Output::ok(stdout)
    })
}

/// The names in a comma-separated option value; an empty value names none.
fn field_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

fn observe(args: &[String]) -> Result<Output> {
    let arguments = Arguments::parse(args, &["fields", "component"])?;
    let fields = field_list(arguments.option("fields").unwrap_or(""));
    let spec = load_spec(arguments.one("specification file")?)?;
    let verification = arguments.verify_component(&spec)?;
    let adequacy = adequacy(&verification, &fields)?;
    let mut stdout = String::new();
    let _ = writeln!(stdout, "ok {}", verification.summary());
    let observing = if adequacy.fields.is_empty() {
        "no fields (accepted and rejected calls only)".to_string()
    } else {
        adequacy.fields.join(", ")
    };
    let _ = writeln!(
        stdout,
        "observing {observing}: {} show {}",
        crate::counted(adequacy.states, "state", "states"),
        crate::counted(
            adequacy.observations,
            "distinct observation",
            "distinct observations"
        )
    );
    if let Some(hardest) = &adequacy.hardest {
        let _ = writeln!(
            stdout,
            "states that look alike are told apart by at most {}, for example",
            crate::counted(adequacy.depth, "further call", "further calls")
        );
        let _ = writeln!(stdout, "  {}", crate::display_state(&hardest.first));
        let _ = writeln!(stdout, "  {}", crate::display_state(&hardest.second));
        let _ = writeln!(stdout, "  by: {}", hardest.calls.join(", "));
    }
    for group in &adequacy.blind {
        let _ = writeln!(
            stdout,
            "BLIND {} that no sequence of calls tells apart, for example",
            crate::counted(group.states, "state", "states")
        );
        for state in &group.examples {
            let _ = writeln!(stdout, "  {}", crate::display_state(state));
        }
        let it = if group.differ.len() == 1 {
            "it"
        } else {
            "them"
        };
        let _ = writeln!(
            stdout,
            "  they differ in {}: observe {it}, or the specification does not need {it}",
            group.differ.join(", ")
        );
    }
    if adequacy.blind_groups > adequacy.blind.len() {
        let _ = writeln!(
            stdout,
            "... and {} more blind groups",
            adequacy.blind_groups - adequacy.blind.len()
        );
    }
    let flag = if adequacy.fields.is_empty() {
        "--observe ''".to_string()
    } else {
        format!("--observe {}", adequacy.fields.join(","))
    };
    match Plan::build_observing(&verification, &PlanOptions::default(), &fields) {
        Ok(plan) => {
            if let Some(identification) = &plan.identification {
                let steps: usize = plan
                    .tests
                    .iter()
                    .filter(|test| test.kind == TestKind::Identify)
                    .map(|test| test.steps.len())
                    .sum();
                let _ = writeln!(
                    stdout,
                    "default plan: {} of {} transitions could reach a look-alike state unnoticed; zin plan {flag} adds {} ({steps} steps)",
                    identification.unconfirmed,
                    identification.transitions,
                    crate::counted(identification.tests, "test", "tests"),
                );
            }
        }
        Err(error) if error.kind == ErrorKind::Limit => {
            let _ = writeln!(stdout, "note: zin plan {flag} is not feasible: {error}");
        }
        Err(error) => return Err(error),
    }
    if adequacy.adequate() {
        let _ = writeln!(stdout, "every state can be told apart");
    } else {
        let _ = writeln!(
            stdout,
            "{} in {} cannot be told apart",
            crate::counted(adequacy.blind_states, "state", "states"),
            crate::counted(adequacy.blind_groups, "blind group", "blind groups")
        );
    }
    Ok(Output::finding(!adequacy.adequate(), stdout))
}

fn trace(args: &[String]) -> Result<Output> {
    let arguments = Arguments::parse(args, &["symmetry"])?;
    let [spec, events] = arguments.positional.as_slice() else {
        return Err(Error::usage(
            "trace needs a specification file and an events file (or - for stdin)",
        ));
    };
    // Replay steps the model directly, so it needs the same proof as check, not the full graph.
    let verification = verify_with(&load_spec(spec)?, arguments.verify_options()?)?;
    let report = check_trace_reader(&verification.model, open(events)?, MAX_TRACE_BYTES)?;
    if report.events == 0 {
        return Err(Error::usage(format!(
            "{events} holds no events, so nothing was checked"
        )));
    }
    Ok(Output::ok(format!(
        "ok {}: {} events in {} run(s) conform to the specification\n",
        verification.model.name, report.events, report.runs
    )))
}

fn linearize(args: &[String]) -> Result<Output> {
    let arguments = Arguments::parse(args, &["symmetry", "search-limit"])?;
    let [spec, events] = arguments.positional.as_slice() else {
        return Err(Error::usage(
            "linearize needs a specification file and a history file (or - for stdin)",
        ));
    };
    let search_limit = arguments
        .positive("search-limit")?
        .unwrap_or(DEFAULT_SEARCH_LIMIT);
    let verification = verify_with(&load_spec(spec)?, arguments.verify_options()?)?;
    let report = check_history_reader(
        &verification.model,
        open(events)?,
        MAX_TRACE_BYTES,
        search_limit,
    )?;
    if report.calls == 0 {
        return Err(Error::usage(format!(
            "{events} holds no calls to linearize"
        )));
    }
    let mut text = format!(
        "ok {}: {} ({}, {}) agree with the specification\n",
        verification.model.name,
        crate::counted(report.calls, "call", "calls"),
        crate::counted(report.overlapping, "overlapping pair", "overlapping pairs"),
        crate::counted(report.uncertain, "uncertain call", "uncertain calls"),
    );
    const SHOWN: usize = 5;
    for (key, order) in report
        .orders
        .iter()
        .filter(|(_, order)| !order.is_empty())
        .take(SHOWN)
    {
        let label = if key.is_empty() {
            String::new()
        } else {
            format!(" for {key}")
        };
        let _ = writeln!(text, "  one order{label}: {}", order.join(", "));
    }
    if report.orders.len() > SHOWN {
        let _ = writeln!(text, "  ({} keys in all)", report.orders.len());
    }
    Ok(Output::ok(text))
}

fn run_audit(args: &[String]) -> Result<Output> {
    if args.iter().any(|arg| arg == "--assumptions") {
        return assumptions::run(args);
    }
    let arguments = Arguments::parse(args, &[])?;
    let path = arguments.one("specification file")?;
    let audit = audit(&load_spec(path)?)?;
    let mut stdout = String::new();
    let survivors = audit.survivors();
    for mutant in &audit.mutants {
        let (mark, detail) = match &mutant.fate {
            MutantFate::Caught(by) => ("caught  ", by.as_str()),
            MutantFate::Survived => ("SURVIVED", "no property or scenario notices"),
            MutantFate::Equivalent => ("same    ", "reachable behavior is unchanged"),
            MutantFate::Invalid => ("skipped ", "does not type-check"),
            MutantFate::Inconclusive => ("skipped ", "exceeds an exploration limit"),
        };
        let _ = writeln!(
            stdout,
            "{mark} line {}: {} ({detail})",
            mutant.line, mutant.description
        );
        if let Some(witness) = &mutant.witness {
            let outcome = |state: &Option<crate::State>| {
                state.as_ref().map_or_else(
                    || "rejected".to_string(),
                    |state| format!("accepted, {}", crate::display_state(state)),
                )
            };
            for call in &witness.prefix {
                let _ = writeln!(stdout, "  {call}");
            }
            let _ = writeln!(
                stdout,
                "  {} → original {}, mutant {}",
                witness.call,
                outcome(&witness.original),
                outcome(&witness.mutated)
            );
        }
    }
    if audit.truncated {
        let _ = writeln!(
            stdout,
            "note: only the first {} mutants were tried",
            audit.mutants.len()
        );
    }
    let _ = writeln!(stdout, "{}", audit.summary());
    Ok(Output::finding(!survivors.is_empty(), stdout))
}

fn browser_tool(command: &str, spec: &str, argument: &str) -> Result<Output> {
    // Exit 1 is reserved for doctor's findings: every setup problem exits 2.
    let script = "Promise.resolve().then(() => require('zin-verify/browser-tools').main(process.argv.slice(1))).catch(e => { console.error(e?.code === 'MODULE_NOT_FOUND' ? 'zin ' + process.argv[1] + ' needs zin-verify and @playwright/test installed in this project: ' + e.message.split('\\n')[0] : (e?.message ?? String(e))); process.exitCode = 2 })";
    let mut node = std::process::Command::new("node");
    if std::env::var_os("ZIN_BIN").is_none() {
        node.env(
            "ZIN_BIN",
            std::env::current_exe().map_err(|e| Error::usage(e.to_string()))?,
        );
    }
    let result = node
        .args(["-e", script, "--", command, spec, argument])
        .output()
        .map_err(|e| Error::usage(format!("the browser tools require Node.js: {e}")))?;
    Ok(Output {
        code: result
            .status
            .code()
            .and_then(|n| u8::try_from(n).ok())
            .unwrap_or(2),
        stdout: String::from_utf8_lossy(&result.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&result.stderr).into_owned(),
    })
}

fn init(args: &[String]) -> Result<Output> {
    let arguments = Arguments::parse(args, &["url"])?;
    let [framework, spec] = arguments.positional.as_slice() else {
        return Err(Error::usage(format!(
            "init needs a framework ({}) and a specification file",
            Framework::NAMES
        )));
    };
    let framework = Framework::parse(framework)?;
    if let Some(url) = arguments.option("url") {
        if framework != Framework::Playwright {
            return Err(Error::usage("--url needs the playwright framework"));
        }
        return browser_tool("init", spec, url);
    }
    let verification = load(spec)?;
    let file = std::path::Path::new(spec)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(spec);
    crate::scaffold::check(&verification.model)?;
    Ok(Output::ok(scaffold(&verification.model, file, framework)))
}

fn diagram(args: &[String]) -> Result<Output> {
    let arguments = Arguments::parse(args, &[])?;
    let (spec, scenario) = match arguments.positional.as_slice() {
        [spec] => (spec, None),
        [spec, scenario] => (spec, Some(scenario)),
        _ => {
            return Err(Error::usage(
                "diagram needs a specification file and optionally a scenario name",
            ));
        }
    };
    let verification = load(spec)?;
    let Some(name) = scenario else {
        return Ok(Output::ok(state_diagram(&verification)));
    };
    let run = verification
        .scenarios
        .iter()
        .find(|run| &run.name == name)
        .ok_or_else(|| Error::usage(format!("no scenario named \"{name}\"")))?;
    Ok(Output::ok(sequence_diagram(&verification, run)))
}

fn refinement(args: &[String]) -> Result<Output> {
    let arguments = Arguments::parse(args, &["field", "action", "max-pairs"])?;
    let [contract, concrete] = arguments.positional.as_slice() else {
        return Err(Error::usage(
            "refine needs an abstract and a concrete specification",
        ));
    };
    if contract == "-" && concrete == "-" {
        return Err(Error::usage("only one specification can come from stdin"));
    }
    let mut options = crate::RefinementOptions::default();
    let mut limited = false;
    for (flag, value) in &arguments.options {
        if flag == "max-pairs" {
            if std::mem::replace(&mut limited, true) {
                return Err(Error::usage("give --max-pairs only once"));
            }
            continue;
        }
        let (from, to) = value
            .split_once('=')
            .filter(|(a, b)| !a.is_empty() && !b.is_empty() && !b.contains('='))
            .ok_or_else(|| Error::usage(format!("--{flag} needs abstract=concrete")))?;
        let table = if flag == "action" {
            &mut options.actions
        } else {
            &mut options.fields
        };
        if table.insert(from.to_owned(), to.to_owned()).is_some() {
            return Err(Error::usage(format!(
                "duplicate --{flag} mapping for {from}"
            )));
        }
    }
    options.max_pairs = arguments
        .positive("max-pairs")?
        .unwrap_or(options.max_pairs);
    let checked = crate::refine(&load_spec(contract)?, &load_spec(concrete)?, &options)?;
    Ok(Output::ok(format!(
        "ok {concrete} refines {contract}: {}\n",
        crate::counted(
            checked.state_pairs,
            "reachable state pair",
            "reachable state pairs"
        )
    )))
}

/// The usage entries of one command, with their indented explanations.
fn command_usage(command: &str) -> Option<String> {
    let mut text = String::new();
    let mut inside = false;
    for line in USAGE.lines() {
        if let Some(entry) = line.strip_prefix("  zin ") {
            inside = entry.split_whitespace().next() == Some(command);
        } else if !line.starts_with("   ") {
            inside = false;
        }
        if inside {
            text.push_str(line);
            text.push('\n');
        }
    }
    let codes = USAGE.lines().last().unwrap_or_default();
    (!text.is_empty()).then(|| format!("usage:\n{text}\n{codes}\n"))
}

fn dispatch(args: &[String]) -> Result<Output> {
    let Some((command, rest)) = args.split_first() else {
        return Err(Error::usage(USAGE));
    };
    if rest.iter().any(|a| a == "--help" || a == "-h")
        && let Some(usage) = command_usage(command)
    {
        return Ok(Output::ok(usage));
    }
    if command == "help" && !rest.is_empty() {
        let [topic] = rest else {
            return Err(Error::usage("help takes at most one command"));
        };
        return command_usage(topic)
            .map(Output::ok)
            .ok_or_else(|| Error::usage(format!("unknown command '{topic}'\n\n{USAGE}")));
    }
    match command.as_str() {
        "check" => check(rest),
        "verify" => certificate::verify(rest),
        "prove" => certificate::prove(rest),
        "plan" => plan(rest),
        "trace" => trace(rest),
        "linearize" => linearize(rest),
        "audit" => run_audit(rest),
        "observe" => observe(rest),
        "types" => {
            let arguments = Arguments::parse(rest, &[])?;
            let spec = load_spec(arguments.one("specification file")?)?;
            let model = crate::Model::compile(&spec)?;
            Ok(Output::ok(crate::typescript::declarations(&model)))
        }
        "init" => init(rest),
        "doctor" => {
            let args = Arguments::parse(rest, &["binding"])?;
            let binding = args
                .option("binding")
                .ok_or_else(|| Error::usage("doctor needs --binding FILE"))?;
            browser_tool("doctor", args.one("specification file")?, binding)
        }
        "report" => {
            let arguments = Arguments::parse(rest, &[])?;
            Ok(Output::ok(render_markdown(&load(
                arguments.one("specification file")?,
            )?)))
        }
        "refine" => refinement(rest),
        "diagram" => diagram(rest),
        "explain" => explain(rest),
        "--version" | "-V" | "version" => {
            Ok(Output::ok(format!("zin {}\n", env!("CARGO_PKG_VERSION"))))
        }
        "--help" | "-h" | "help" => Ok(Output::ok(format!("{USAGE}\n"))),
        other => Err(Error::usage(format!(
            "unknown command '{other}'\n\n{USAGE}"
        ))),
    }
}

/// Runs the command line. `args` excludes the program name.
#[must_use]
pub fn run(args: &[String]) -> Output {
    match dispatch(args) {
        Ok(output) => output,
        Err(error) => Output {
            code: error.kind.exit_code(),
            stdout: String::new(),
            stderr: if error.kind == ErrorKind::Usage {
                format!("{}\n", error.report())
            } else {
                format!("{}: {}\n", error.kind.label(), error.report())
            },
        },
    }
}

//! Generated models over sets, optional values and maps of records:
//! symmetry reduction must reach the same verdict as full exploration, and a
//! reduced counterexample must replay on the real state space. Absent
//! optionals keep filler values that relabeling must not disturb.

use zin::{ErrorKind, Options, Trace, Value, check_trace, parse, verify, verify_with};

const MODELS: u64 = 200;

struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % bound as u64).unwrap()
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

struct Generator {
    rng: Rng,
    fresh: usize,
}

impl Generator {
    fn var(&mut self) -> String {
        self.fresh += 1;
        format!("v{}", self.fresh)
    }

    fn worker(&mut self, vars: &[String]) -> String {
        vars[self.rng.below(vars.len())].clone()
    }

    fn int(&mut self, depth: usize, vars: &[String]) -> String {
        let choices = if vars.is_empty() { 3 } else { 5 };
        match self.rng.below(if depth == 0 {
            choices.min(3)
        } else {
            choices + 1
        }) {
            0 => self.rng.below(3).to_string(),
            1 => ["crew.size()", "log.size()"][self.rng.below(2)].into(),
            2 => "(if spare is nothing then 0 else spare.n)".into(),
            3 if !vars.is_empty() => format!("task[{}].n", self.worker(vars)),
            4 if !vars.is_empty() => format!("(task[{}].n + 1)", self.worker(vars)),
            _ => {
                let v = self.var();
                let mut inner = vars.to_vec();
                inner.push(v.clone());
                let body = self.boolean(depth.saturating_sub(1), &inner);
                format!("count({v} in crew where {body})")
            }
        }
    }

    fn atom(&mut self, depth: usize, vars: &[String]) -> String {
        let bound = if vars.is_empty() { 7 } else { 17 };
        match self.rng.below(bound) {
            0 => format!("({} is {})", self.int(depth, vars), self.rng.below(3)),
            1 => "(boss is nothing)".into(),
            2 => "(crew is set {})".into(),
            3 => "(spare is nothing)".into(),
            5 => "(log is [])".into(),
            6 => "(mode matches on)".into(),
            // Unguarded: faults when the spare is nothing.
            4 => format!("(spare.n is {})", self.rng.below(3)),
            11 => format!("({} in crew)", self.worker(vars)),
            12 => format!("({} in log)", self.worker(vars)),
            // Unguarded: faults when the log is empty.
            13 => format!("(log.first() is {})", self.worker(vars)),
            // Unguarded: faults when the mode is off.
            14 => format!("(mode.by is {})", self.worker(vars)),
            15 => format!("(mode is on(by: {}))", self.worker(vars)),
            16 => format!("(boss is {})", self.worker(vars)),
            7 => format!(
                "(task[{}].stage is {})",
                self.worker(vars),
                self.rng.pick(&["idle", "busy", "done"])
            ),
            8 => format!(
                "(spare is not nothing and spare.who is {})",
                self.worker(vars)
            ),
            9 => format!(
                "(task[{}] is {{stage: idle, n: {}}})",
                self.worker(vars),
                self.rng.below(3)
            ),
            _ => format!("({} < {})", self.int(depth, vars), self.int(depth, vars)),
        }
    }

    fn boolean(&mut self, depth: usize, vars: &[String]) -> String {
        if depth == 0 || self.rng.below(3) == 0 {
            return self.atom(depth, vars);
        }
        match self.rng.below(5) {
            0 => format!(
                "({} and {})",
                self.boolean(depth - 1, vars),
                self.boolean(depth - 1, vars)
            ),
            1 => format!(
                "({} or {})",
                self.boolean(depth - 1, vars),
                self.boolean(depth - 1, vars)
            ),
            2 => format!("(not {})", self.boolean(depth - 1, vars)),
            quantifier => {
                let v = self.var();
                let mut inner = vars.to_vec();
                inner.push(v.clone());
                let body = self.boolean(depth - 1, &inner);
                let (word, domain) = if quantifier == 3 {
                    ("some", self.rng.pick(&["worker", "crew", "log"]))
                } else {
                    ("every", self.rng.pick(&["worker", "crew", "log"]))
                };
                format!("({word} {v} in {domain} satisfies ({body}))")
            }
        }
    }

    fn model(&mut self, seed: u64) -> String {
        let workers = ["ann, ben", "ann, ben, cid"][self.rng.below(2)];
        let w = ["w".to_string()];
        let property = self.boolean(3, &[]);
        let join_guard = self.boolean(1, &w);
        let work_guard = self.boolean(1, &w);
        let work_n = self.int(1, &w);
        let stage = self.rng.pick(&["busy", "done"]);
        let stash_who = self.rng.pick(&["boss", "w", "nothing"]);
        let stash_n = self.int(1, &w);
        let word = self
            .rng
            .pick(&["always", "never", "can reach", "from any state can reach"]);
        format!(
            r#"system "Compound {seed}"
interchangeable type worker is one of {workers}
type stage is one of idle, busy, done
state
  crew: set of worker initially set {{}}
  boss: worker or nothing initially nothing
  task: map from worker to record(stage: stage, n: 0..2) initially map {{each: {{stage: idle, n: 0}}}}
  spare: record(who: worker or nothing, n: 0..2) or nothing initially nothing
  log: list of at most 2 worker initially []
  mode: one of off, on(by: worker) initially off
{word} {property}
action join(w: worker)
  only when w not in crew and {join_guard}
  crew becomes crew.add(w)
action quit(w: worker)
  only when w in crew
  crew becomes crew.remove(w)
  boss becomes if boss is w then nothing else boss
action promote(w: worker)
  only when w in crew and boss is nothing
  boss becomes w
action work(w: worker)
  only when {work_guard}
  task[w] becomes {{stage: {stage}, n: {work_n}}}
action stash(w: worker)
  only when boss is not nothing and spare is nothing
  spare becomes {{who: {stash_who}, n: {stash_n}}}
action drop
  only when spare is not nothing
  spare becomes nothing
action note(w: worker)
  only when log.size() < 2
  log becomes log.remove_all(w).append(w)
action forget
  only when log is not []
  log becomes log.rest()
action switch(w: worker)
  only when mode is off
  mode becomes on(by: w)
action stop
  only when mode matches on
  mode becomes off
"#
        )
    }
}

fn json(value: &Value) -> String {
    match value {
        Value::Integer(n) => n.to_string(),
        Value::Boolean(b) => b.to_string(),
        Value::Symbol(s) => format!("\"{s}\""),
        Value::Nothing => "null".to_string(),
        Value::List(items) => format!("[{}]", items.iter().map(json).collect::<Vec<_>>().join(",")),
        Value::Tagged { tag, members } => {
            format!("{{\"{tag}\":{}}}", json(&Value::Map(members.clone())))
        }
        Value::Map(entries) => format!(
            "{{{}}}",
            entries
                .iter()
                .map(|(k, v)| format!("\"{k}\":{}", json(v)))
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

fn replay(trace: &Trace) -> String {
    trace
        .steps
        .iter()
        .map(|step| {
            let (action, args) = step.call.split_once('(').unwrap_or((&step.call, ")"));
            let args: Vec<String> = args
                .trim_end_matches(')')
                .split(", ")
                .filter(|a| !a.is_empty())
                .map(|a| format!("\"{a}\""))
                .collect();
            let state: Vec<String> = step
                .state
                .iter()
                .map(|(k, v)| format!("\"{k}\":{}", json(v)))
                .collect();
            format!(
                "{{\"action\":\"{action}\",\"args\":[{}],\"state\":{{{}}}}}\n",
                args.join(","),
                state.join(",")
            )
        })
        .collect()
}

#[test]
fn reduction_agrees_with_full_exploration_on_compound_models() {
    let mut generator = Generator {
        rng: Rng(0x2545_F491_4F6C_DD1D),
        fresh: 0,
    };
    let (mut reduced, mut failing, mut checked) = (0, 0, 0);
    for seed in 0..MODELS {
        let source = generator.model(seed);
        let spec = parse(&source).unwrap_or_else(|e| panic!("{e}\n{source}"));
        let full = verify(&spec);
        let symmetric = verify_with(&spec, Options::default());
        let class = |result: &zin::Result<zin::Verification>| match result {
            Ok(_) => None,
            Err(e) if matches!(e.kind, ErrorKind::Violation | ErrorKind::Model) => {
                Some(ErrorKind::Violation)
            }
            Err(e) => Some(e.kind),
        };
        assert_eq!(
            class(&symmetric),
            class(&full),
            "verdicts differ\n{source}\nreduced: {symmetric:?}\nfull: {full:?}"
        );
        if let Err(error) = &full {
            assert_ne!(error.kind, ErrorKind::Spec, "{error}\n{source}");
        }
        checked += 1;
        match symmetric {
            Ok(verification) => {
                reduced += usize::from(verification.reduced);
                assert!(verification.graph.state_count() <= full.unwrap().graph.state_count());
            }
            Err(error) => {
                failing += 1;
                // An unreachable `sometimes` has no run to show.
                let Some(trace) = error.trace.as_ref() else {
                    assert!(
                        error.message.contains("no reachable state"),
                        "{error}\n{source}"
                    );
                    continue;
                };
                let model = zin::Model::compile(&spec).unwrap();
                let steps = if error.kind == ErrorKind::Model {
                    trace.steps.len().saturating_sub(1)
                } else {
                    trace.steps.len()
                };
                let prefix = Trace {
                    steps: trace.steps[..steps].to_vec(),
                    ..trace.clone()
                };
                check_trace(&model, &replay(&prefix))
                    .unwrap_or_else(|e| panic!("{e}\n{error}\n{source}"));
            }
        }
    }
    assert_eq!(checked, MODELS as usize);
    assert!(
        reduced > MODELS as usize / 8,
        "only {reduced} models were reduced"
    );
    assert!(
        failing > 20 && failing < checked,
        "{failing} of {checked} failed"
    );
}

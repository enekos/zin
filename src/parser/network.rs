//! Resolve explicit component agreements before building the synchronized product.
use super::{Line, Token, Tokens, after_keyword, body, parse_action, split_at_word};
use crate::ast::{Action, Expr, PropertyScope, ScenarioStep, Spec, TypeExpr};
use crate::explain::Code;
use crate::{Error, Result};
use std::collections::{BTreeMap, BTreeSet};

struct Agreement {
    signature: Action,
    participants: BTreeSet<String>,
    handlers: BTreeSet<String>,
}

fn agreement(line: &Line, text: &str) -> Result<Agreement> {
    let (signature, names) = split_at_word(text, "between").ok_or_else(|| {
        Error::at(
            line.number,
            "expected share <signature> between <components>",
        )
    })?;
    let signature = parse_action(signature, line.at(signature))?;
    let mut tokens = Tokens::new(names, line.at(names))?;
    let mut participants = BTreeSet::new();
    loop {
        let (name, span) = tokens.take_word()?;
        if !participants.insert(name.clone()) {
            return Err(
                Error::at(line.number, format!("duplicate participant {name}")).spanned(span),
            );
        }
        if !tokens.eat(&Token::Comma) && !tokens.eat_word("and") {
            break;
        }
    }
    tokens.finish()?;
    if participants.len() < 2 {
        return Err(Error::at(
            line.number,
            "a shared action needs two or more participants",
        ));
    }
    Ok(Agreement {
        signature,
        participants,
        handlers: BTreeSet::new(),
    })
}

fn handler(
    line: &Line,
    text: &str,
    owner: &str,
    agreements: &mut BTreeMap<String, Agreement>,
) -> Result<Action> {
    let mut tokens = Tokens::new(text, line.at(text))?;
    let (name, span) = tokens.take_word()?;
    let share = agreements
        .get_mut(&name)
        .ok_or_else(|| Error::at(line.number, format!("{name} has no share declaration")))?;
    if !share.participants.contains(owner) || !share.handlers.insert(owner.to_owned()) {
        return Err(Error::at(
            line.number,
            format!("unexpected or repeated handler for {name} in {owner}"),
        ));
    }
    let mut action = share.signature.clone();
    action.line = line.number;
    action.span = span;
    action.params.clear();
    if tokens.eat(&Token::LeftParen) && !tokens.eat(&Token::RightParen) {
        loop {
            let (name, span) = tokens.take_word()?;
            let field = share
                .signature
                .params
                .iter()
                .find(|p| p.name == name)
                .ok_or_else(|| {
                    Error::at(line.number, format!("unknown shared parameter {name}"))
                        .coded(Code::ComponentParameterConflict)
                        .spanned(span)
                        .related(share.signature.span)
                })?;
            if action.params.iter().any(|p| p.name == name) {
                return Err(Error::at(
                    line.number,
                    format!("duplicate parameter {name}"),
                ));
            }
            action.params.push(field.clone());
            if !tokens.eat(&Token::Comma) {
                break;
            }
        }
        tokens.expect(&Token::RightParen)?;
    }
    tokens.finish()?;
    Ok(action)
}

pub(super) fn parse(lines: Vec<Line>) -> Result<Spec> {
    let mut root = Vec::new();
    let mut components = Vec::new();
    let mut shares = BTreeMap::new();
    let mut lines = lines.into_iter().peekable();
    while let Some(line) = lines.next() {
        if line.indent == 0
            && let Some(text) = after_keyword(&line.content, "share")
        {
            let share = agreement(&line, text)?;
            if shares.insert(share.signature.name.clone(), share).is_some() {
                return Err(Error::at(line.number, "duplicate shared action"));
            }
        } else if line.indent == 0
            && let Some(name) = after_keyword(&line.content, "component")
        {
            let mut tokens = Tokens::new(name, line.at(name))?;
            let (name, _) = tokens.take_word()?;
            tokens.finish()?;
            let indent = lines.peek().map_or(0, |l| l.indent);
            if indent == 0 {
                return Err(Error::at(line.number, "a component needs an indented body"));
            }
            let mut children = Vec::new();
            while lines.peek().is_some_and(|l| l.indent > 0) {
                if let Some(mut child) = lines.next() {
                    child.indent = child.indent.checked_sub(indent).ok_or_else(|| {
                        Error::at(child.number, "inconsistent component indentation")
                    })?;
                    children.push(child);
                }
            }
            components.push((name, children));
        } else {
            root.push(line);
        }
    }
    let mut root = body(root, true, None, &mut BTreeMap::new())?;
    let mut parts = Vec::new();
    for (name, lines) in components {
        let mut handlers = BTreeMap::new();
        for line in &lines {
            if line.indent == 0
                && let Some(text) = after_keyword(&line.content, "on")
            {
                handlers.insert(line.number, handler(line, text, &name, &mut shares)?);
            }
        }
        parts.push(body(lines, true, Some(name), &mut handlers)?);
    }
    for share in shares.values() {
        if let Some(missing) = share.participants.difference(&share.handlers).next() {
            return Err(Error::at(
                share.signature.line,
                format!("{missing} must handle {}", share.signature.name),
            ));
        }
    }
    if !root.state.is_empty() || !root.actions.is_empty() {
        return Err(Error::new(
            "declare state and actions inside a component of the system",
        ));
    }
    for part in &parts {
        let mut names = BTreeMap::new();
        for action in &part.actions {
            if let Some(first) = names.insert(&action.name, action.span) {
                return Err(Error::at(
                    action.line,
                    format!("duplicate action {} in {}", action.name, part.name),
                )
                .coded(Code::ComponentDuplicateAction)
                .spanned(action.span)
                .related(first));
            }
        }
    }
    let mut originals = parts.clone();
    let names = Names::new(&root, &parts, &shares);
    for part in &mut parts {
        names.resolve(part, false)?;
    }
    names.resolve(&mut root, true)?;
    // No component can be called this, so one may share the system's name.
    let system = std::mem::replace(&mut root.name, "the system".to_owned());
    parts.insert(0, root);
    let mut spec = crate::compose::compose(parts)?;
    spec.name = system;
    spec.components = originals.iter().map(|p| p.name.clone()).collect();
    for part in &mut originals {
        part.local_actions = names
            .actions
            .get(&part.name)
            .into_iter()
            .flatten()
            .map(|(local, wire)| (wire.clone(), local.clone()))
            .collect();
        // Given constants belong to the system, and a component reads them.
        part.givens.clone_from(&spec.givens);
        // The whole system has checked these and projects its worked scenarios below.
        part.properties.clear();
        part.terminal = None;
        part.scenarios.clear();
        Names::local(part).resolve(part, false)?;
    }
    spec.component_specs = originals.into();
    for action in &mut spec.actions {
        if let Some(share) = shares.get(&action.name) {
            action.params = share.signature.params.clone();
        }
    }
    Ok(spec)
}

// Unambiguous names keep compact adapter keys. Qualify collisions in the whole-system plan.
// A projected component always retains its own local names.
type Namespace = BTreeMap<String, BTreeMap<String, String>>;
struct Names {
    /// Each component's fields and definitions, by local name.
    fields: Namespace,
    /// Each component's actions, by local name.
    actions: Namespace,
    /// What the system defines outside any component. It is no component's to read,
    /// and it is kept apart so a component may share the system's name.
    system: BTreeSet<String>,
    /// Every enum case in the system. A bare case never names another component's field.
    cases: BTreeSet<String>,
}

/// Collects the enum cases a type introduces, however deeply nested.
fn cases(kind: &TypeExpr, into: &mut BTreeSet<String>) {
    match kind {
        TypeExpr::Enum { values } => into.extend(values.iter().cloned()),
        TypeExpr::Variant(variants) => {
            for (case, members) in variants {
                into.insert(case.clone());
                for member in members {
                    cases(&member.kind, into);
                }
            }
        }
        TypeExpr::Record(members) => {
            for member in members {
                cases(&member.kind, into);
            }
        }
        TypeExpr::Map { value: inner, .. }
        | TypeExpr::Optional(inner)
        | TypeExpr::List { element: inner, .. } => cases(inner, into),
        TypeExpr::Integer { .. } | TypeExpr::Boolean | TypeExpr::Named(_) | TypeExpr::Set(_) => {}
    }
}

impl Names {
    /// The names of one component on its own, where nothing needs qualifying.
    fn local(part: &Spec) -> Self {
        Self::new(&Spec::empty(), std::slice::from_ref(part), &BTreeMap::new())
    }

    fn new(root: &Spec, parts: &[Spec], shares: &BTreeMap<String, Agreement>) -> Self {
        let mut fields = Namespace::new();
        let mut actions = Namespace::new();
        let mut all_cases = BTreeSet::new();
        for spec in parts.iter().chain([root]) {
            let kinds = spec.types.iter().map(|t| &t.kind);
            let kinds = kinds.chain(spec.state.iter().map(|f| &f.kind));
            let params = spec.actions.iter().flat_map(|a| &a.params);
            for kind in kinds.chain(params.map(|p| &p.kind)) {
                cases(kind, &mut all_cases);
            }
        }
        for param in shares.values().flat_map(|s| &s.signature.params) {
            cases(&param.kind, &mut all_cases);
        }
        for part in parts {
            for name in part
                .state
                .iter()
                .map(|f| &f.name)
                .chain(part.definitions.keys())
            {
                fields
                    .entry(part.name.clone())
                    .or_default()
                    .insert(name.clone(), name.clone());
            }
            for action in &part.actions {
                actions
                    .entry(part.name.clone())
                    .or_default()
                    .insert(action.name.clone(), action.name.clone());
            }
        }
        // A field named like an enum case is qualified too, so the bare word stays the case.
        let cases_taken: BTreeMap<String, usize> =
            all_cases.iter().map(|case| (case.clone(), 1)).collect();
        for (namespace, mut counts) in [(&mut fields, cases_taken), (&mut actions, BTreeMap::new())]
        {
            for entries in namespace.values() {
                for name in entries.keys() {
                    *counts.entry(name.clone()).or_insert(0) += 1;
                }
            }
            for (owner, entries) in namespace {
                for (local, wire) in entries {
                    if counts[local] > 1 {
                        *wire = format!("{owner}.{local}");
                    }
                }
            }
        }
        for (name, share) in shares {
            for participant in &share.participants {
                if let Some(wire) = actions.get_mut(participant).and_then(|ns| ns.get_mut(name)) {
                    wire.clone_from(name);
                }
            }
        }
        Self {
            fields,
            actions,
            system: root.definitions.keys().cloned().collect(),
            cases: all_cases,
        }
    }

    /// Rewrites one component to whole-system names, or the system's own body when
    /// `root`. The system owns no names: it reads every component's through its name.
    fn resolve(&self, part: &mut Spec, root: bool) -> Result<()> {
        let owner = (!root).then(|| part.name.clone());
        let owner = owner.as_deref();
        let own_fields = owner.and_then(|owner| self.fields.get(owner));
        let own_actions = owner.and_then(|owner| self.actions.get(owner));
        let mut bindings = Vec::new();
        let field_name = |s: &mut String| {
            if let Some(name) = own_fields.and_then(|ns| ns.get(s)) {
                s.clone_from(name);
            }
        };
        for field in &mut part.state {
            field_name(&mut field.name);
        }
        let definitions = std::mem::take(&mut part.definitions);
        for (mut name, mut definition) in definitions {
            field_name(&mut name);
            self.expr(&mut definition.expr, owner, &mut bindings, root)?;
            part.definitions.insert(name, definition);
        }
        for init in &mut part.initially {
            self.expr(&mut init.place, owner, &mut bindings, root)?;
            self.expr(&mut init.value, owner, &mut bindings, root)?;
        }
        for promise in &mut part.action_promises {
            if let Some(name) = own_actions.and_then(|ns| ns.get(&promise.name)) {
                promise.name.clone_from(name);
            }
        }
        for action in &mut part.actions {
            if let Some(name) = own_actions.and_then(|ns| ns.get(&action.name)) {
                action.name.clone_from(name);
            }
            bindings.extend(action.params.iter().map(|p| p.name.clone()));
            for guard in &mut action.requires {
                self.expr(&mut guard.expr, owner, &mut bindings, root)?;
            }
            for assignment in &mut action.assignments {
                self.expr(&mut assignment.place, owner, &mut bindings, root)?;
                self.expr(&mut assignment.value, owner, &mut bindings, root)?;
            }
            bindings.clear();
        }
        for property in &mut part.properties {
            // A local action can share its spelling with a synchronized
            // action elsewhere. Resolve selectors just like scenario calls.
            if let PropertyScope::Only(actions) | PropertyScope::Except(actions) =
                &mut property.scope
            {
                for action in actions {
                    if let Some(name) = own_actions.and_then(|ns| ns.get(action)) {
                        action.clone_from(name);
                    }
                }
            }
            for condition in property.premise.iter_mut().chain([&mut property.condition]) {
                self.expr(&mut condition.expr, owner, &mut bindings, true)?;
            }
        }
        if let Some(condition) = &mut part.terminal {
            self.expr(&mut condition.expr, owner, &mut bindings, true)?;
        }
        for scenario in &mut part.scenarios {
            for step in &mut scenario.steps {
                match step {
                    ScenarioStep::Expect(c) => {
                        self.expr(&mut c.expr, owner, &mut bindings, true)?
                    }
                    ScenarioStep::Call(c) | ScenarioStep::Reject(c) => {
                        if let Some((who, local)) = c.name.split_once('.') {
                            c.name = self
                                .actions
                                .get(who)
                                .and_then(|ns| ns.get(local))
                                .ok_or_else(|| {
                                    Error::at(c.line, format!("unknown action {}", c.name))
                                })?
                                .clone();
                        } else if let Some(name) = own_actions.and_then(|ns| ns.get(&c.name)) {
                            c.name.clone_from(name);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn expr(
        &self,
        expr: &mut Expr,
        owner: Option<&str>,
        bindings: &mut Vec<String>,
        public: bool,
    ) -> Result<()> {
        let own = owner.and_then(|owner| self.fields.get(owner));
        let reader = owner.unwrap_or("the system");
        if let Expr::Member { base, name, span } = expr
            && let Expr::Name { name: who, .. } = base.as_ref()
            && !bindings.contains(who)
            && let Some(fields) = self.fields.get(who)
        {
            if !public && Some(who.as_str()) != owner {
                return Err(
                    Error::at(span.line, format!("{reader} cannot access {who}.{name}"))
                        .coded(Code::ComponentForeignField)
                        .spanned(*span),
                );
            }
            let name = fields
                .get(name)
                .ok_or_else(|| {
                    Error::at(span.line, format!("{who} has no field {name}")).spanned(*span)
                })?
                .clone();
            *expr = Expr::Name { name, span: *span };
            return Ok(());
        }
        if let Expr::Name { name, .. } = expr
            && !bindings.contains(name)
            && let Some(wire) = own.and_then(|ns| ns.get(name))
        {
            name.clone_from(wire);
        } else if !public
            && let Expr::Name { name, span } = expr
            && !bindings.contains(name)
            && !self.cases.contains(name)
        {
            let foreign = self
                .fields
                .iter()
                .find(|(other, ns)| Some(other.as_str()) != owner && ns.contains_key(name))
                .map(|(other, _)| format!("{other}.{name}"))
                .or_else(|| {
                    self.system
                        .contains(name)
                        .then(|| format!("{name}, which the system defines outside it"))
                });
            if let Some(foreign) = foreign {
                return Err(
                    Error::at(span.line, format!("{reader} cannot access {foreign}"))
                        .coded(Code::ComponentForeignField)
                        .spanned(*span),
                );
            }
        }
        if let Expr::Quantified {
            variable,
            domain,
            body,
            ..
        } = expr
        {
            if let Some(wire) = own.and_then(|ns| ns.get(domain)) {
                domain.clone_from(wire);
            }
            bindings.push(variable.clone());
            let result = self.expr(body, owner, bindings, public);
            bindings.pop();
            return result;
        }
        for child in expr.children_mut() {
            self.expr(child, owner, bindings, public)?;
        }
        Ok(())
    }
}

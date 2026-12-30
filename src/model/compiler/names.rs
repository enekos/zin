//! Reading names, and paths of members, keys and methods from them.
use crate::ast::{Expr, Method, Span};
use crate::explain::Code;
use crate::model::collections::{list_append, list_property, list_remove, set_size};
use crate::model::compiler::declarations::MAX_SLOTS;
use crate::model::compiler::{Compiler, Operand, Place, StepReads};
use crate::model::eval::key_slot;
use crate::model::ir::{Ir, KeyStep, and, choose, is_raw, not, or, parts, select, tuple};
use crate::model::types::{Ty, assignable, split_variant, unwrap};
use crate::model::{Absence, Domain, FieldType, PartialRead, at};
use crate::{Error, Result};

/// The name that starts the read `expr`, if it is one.
pub(super) fn read_span(expr: &Expr) -> Option<Span> {
    match expr {
        Expr::Name { span, .. } | Expr::Member { span, .. } | Expr::Call { span, .. } => {
            Some(*span)
        }
        Expr::Subscript { base, .. } | Expr::Previous { value: base, .. } => read_span(base),
        _ => None,
    }
}

/// How a fault message names the value `expr` reads.
pub(crate) fn describe_expr(expr: &Expr) -> String {
    match expr {
        Expr::Name { name, .. } => name.clone(),
        Expr::Member { base, name, .. } => format!("{}.{name}", describe_base(base)),
        Expr::Call {
            base,
            method,
            argument,
            ..
        } => format!(
            "{}.{}({})",
            describe_base(base),
            method.name(),
            argument.as_deref().map(describe_expr).unwrap_or_default()
        ),
        Expr::Subscript { base, key } => format!("{}[{}]", describe_base(base), describe_expr(key)),
        Expr::Literal(value) => value.source(),
        Expr::OrElse { value, default } => {
            format!(
                "{} or else {}",
                describe_expr(value),
                describe_expr(default)
            )
        }
        Expr::Previous { value, .. } => format!("previous {}", describe_expr(value)),
        _ => "a value".to_string(),
    }
}

/// As [`describe_expr`], for the base of a path: `previous m[k]` reads both
/// `m` and `k` before the step, so `(previous m)[k]` keeps its parentheses.
pub(super) fn describe_base(expr: &Expr) -> String {
    let text = describe_expr(expr);
    if matches!(expr, Expr::Previous { .. }) {
        format!("({text})")
    } else {
        text
    }
}

impl Compiler<'_> {
    pub(super) fn key(
        &mut self,
        key: &Expr,
        keys: &Domain,
        field: &str,
        line: usize,
    ) -> Result<Ir> {
        let (ir, ty) = self.expr(key, line)?;
        if !assignable(&ty, &FieldType::Scalar(keys.clone())) {
            return Err(Error::at(
                line,
                format!(
                    "{field} is keyed by {}, but the key here is {}",
                    self.describe(keys),
                    self.describe_ty(&ty)
                ),
            )
            .coded(Code::TypeMismatch));
        }
        Ok(ir)
    }

    /// A read of a scalar state field named by `expr`, without building a
    /// place: the common case, kept as cheap as before compound types.
    pub(super) fn scalar_field(&self, expr: &Expr) -> Option<(Ir, Ty)> {
        if self.constant_only {
            return None;
        }
        self.scalar_field_at(expr)
    }

    /// The slot and type of the scalar state field named by `expr`.
    pub(super) fn scalar_field_at(&self, expr: &Expr) -> Option<(Ir, Ty)> {
        let Expr::Name { name, .. } = expr else {
            return None;
        };
        if self.scope.iter().any(|(local, _)| local == name) {
            return None;
        }
        let field = self.fields.get(*self.field_ids.get(name)?)?;
        let FieldType::Scalar(domain) = &field.kind else {
            return None;
        };
        Some((Ir::Slot(field.offset), Ty::of(domain)))
    }

    pub(super) fn slot_kind(&self, slot: usize) -> FieldType {
        FieldType::Scalar(
            self.slots
                .get(slot)
                .map_or(Domain::Boolean, |slot| slot.domain.clone()),
        )
    }

    pub(super) fn read(&self, place: &Place, line: usize) -> Result<(Ir, Ty)> {
        if place.every.is_some() {
            return Err(Error::at(
                line,
                "'[each]' names all entries at once, so it can only be assigned",
            ));
        }
        if place.given {
            let read = (0..place.kind.width())
                .map(|position| self.given_value(place.offset + position, &place.steps))
                .collect();
            return Ok((tuple(read), Ty::of_kind(&place.kind)));
        }
        if self.constant_only {
            return Err(Error::at(
                line,
                format!("{}, but this reads {}", self.constants, place.label),
            ));
        }
        let read = (0..place.kind.width())
            .map(|position| {
                let offset = place.offset + position;
                if place.steps.is_empty() {
                    Ir::Slot(offset)
                } else {
                    Ir::Index {
                        offset,
                        steps: place.steps.clone().into(),
                    }
                }
            })
            .collect();
        Ok((tuple(read), Ty::of_kind(&place.kind)))
    }

    pub(super) fn name(&mut self, name: &str, line: usize) -> Result<Operand> {
        if let Some(local) = self.scope.iter().rposition(|(local, _)| local == name) {
            if let Some((position, (_, item, ty))) = self
                .views
                .iter()
                .enumerate()
                .rev()
                .find(|(_, (at, ..))| *at == local)
            {
                if let StepReads::Before { outer_views } = self.step
                    && position < outer_views
                {
                    return Err(Error::at(
                        line,
                        format!(
                            "{name} is an item of the list after the step, so 'previous' cannot read it; quantify inside 'previous' instead"
                        ),
                    ));
                }
                return Ok(Operand::Value(item.clone(), ty.clone()));
            }
            let ty = self.scope.get(local).map_or(Ty::Int, |(_, ty)| ty.clone());
            return Ok(Operand::Value(Ir::Local(local), ty));
        }
        if let Some(definition) = self.spec.definitions.get(name) {
            if self.expanding.iter().any(|n| n == name) {
                return Err(Error::at(line, format!("recursive definition {name}")));
            }
            if self.expanding.len() >= 64 || self.definition_budget == 0 {
                return Err(Error::at(line, "definition expansion limit exceeded"));
            }
            self.definition_budget -= 1;
            self.expanding.push(name.to_owned());
            // Keep slot numbers for outer locals, but hide their names in this lexical scope.
            let names: Vec<_> = self
                .scope
                .iter_mut()
                .map(|(n, _)| std::mem::take(n))
                .collect();
            let result = self.expr(&definition.expr, definition.line);
            for ((n, _), saved) in self.scope.iter_mut().zip(names) {
                *n = saved;
            }
            self.expanding.pop();
            let (ir, ty) = result?;
            return Ok(Operand::Value(ir, ty));
        }
        if let Some(place) = self.field(name).or_else(|| self.given(name)) {
            return Ok(Operand::Place(place));
        }
        if let Some(id) = self.symbol_ids.get(name).copied() {
            let (ir, ty) = self.symbol(id, line)?;
            return Ok(Operand::Value(ir, ty));
        }
        if self.spec.givens.contains_key(name) {
            return Err(Error::at(
                line,
                format!(
                    "{name} is given a value and no type, or its value is written below this line; declare 'given {name}: <type>' above the value that reads it"
                ),
            )
            .coded(Code::GivenMissing));
        }
        Err(Error::at(
            line,
            format!("unknown name {name}; declare it or use a quoted enum value"),
        )
        .coded(Code::NameUnknown))
    }

    /// Suggest names close to `name` that could stand where a value of type
    /// `want` is needed.
    pub(super) fn suggest_name(&self, error: Error, name: &str, want: Option<&Ty>) -> Error {
        if error.code() != Code::NameUnknown.name() {
            return error;
        }
        let fits = |ty: &Ty| want.is_none_or(|want| want.join(ty).is_some());
        let locals = self
            .scope
            .iter()
            .filter(|(_, ty)| fits(ty))
            .map(|(local, _)| local.as_str());
        let fields = self
            .fields
            .iter()
            .filter(|field| fits(&Ty::of_kind(&field.kind)))
            .map(|field| field.name.as_str());
        let literals = match want {
            None => ["true", "false", "nothing"].as_slice(),
            Some(Ty::Bool) => ["true", "false"].as_slice(),
            Some(Ty::Optional(_)) => ["nothing"].as_slice(),
            Some(_) => [].as_slice(),
        };
        let candidates = locals
            .chain(fields)
            .chain(self.symbol_candidates(want))
            .chain(literals.iter().copied());
        error.suggest_closest(name, candidates.collect::<Vec<_>>())
    }

    /// The enum values a specification may name where a value of type
    /// `want` is needed: not interchangeable ones.
    pub(super) fn symbol_candidates(&self, want: Option<&Ty>) -> Vec<&str> {
        let allowed = |id: u32| match want {
            None => true,
            Some(Ty::Enum(ids)) => ids.contains(&id),
            Some(Ty::Variant(cases)) => cases.iter().any(|(tag, _)| *tag == id),
            Some(_) => false,
        };
        self.symbol_ids
            .iter()
            .filter(|(_, id)| !self.unnamed.contains_key(id) && allowed(**id))
            .map(|(name, _)| name.as_str())
            .collect()
    }

    /// Named integer, boolean and enum types, which quantifiers, sets and
    /// map keys range over.
    pub(super) fn scalar_types(&self) -> impl Iterator<Item = &str> {
        self.types
            .iter()
            .filter(|(_, kind)| matches!(kind, FieldType::Scalar(_)))
            .map(|(name, _)| name.as_str())
    }

    /// The given value at `offset`, moved by the keys in `steps`: a constant
    /// when every key is one, and otherwise a choice among the constants a
    /// key can reach.
    fn given_value(&self, offset: usize, steps: &[KeyStep]) -> Ir {
        let Some((step, rest)) = steps.split_first() else {
            return Ir::Const(self.given_values.get(offset).copied().unwrap_or(0));
        };
        let options = (0..step.keys.size())
            .map(|position| {
                self.given_value(
                    offset.saturating_add(position.saturating_mul(step.stride)),
                    rest,
                )
            })
            .collect();
        let what = format!("a key of {}", step.field);
        select(step.key.clone(), &step.keys, options, what)
    }

    /// The given constant `name`, as a place that can be read and indexed.
    pub(super) fn given(&self, name: &str) -> Option<Place> {
        let (kind, offset) = self.givens.get(name)?;
        Some(Place {
            offset: *offset,
            steps: Vec::new(),
            every: None,
            kind: kind.clone(),
            label: name.to_owned(),
            given: true,
        })
    }

    pub(super) fn field(&self, name: &str) -> Option<Place> {
        let field = self
            .field_ids
            .get(name)
            .and_then(|index| self.fields.get(*index))?;
        Some(Place {
            offset: field.offset,
            steps: Vec::new(),
            every: None,
            kind: field.kind.clone(),
            label: field.name.clone(),
            given: false,
        })
    }

    /// `base.name`: the member `name` of a record or of a case. A record that
    /// may be nothing is read first; reading a member of nothing is a fault.
    pub(super) fn access(&mut self, name: &str, base: &Expr, line: usize) -> Result<Operand> {
        let subject = self.subject(base);
        let operand = match self.operand(base, None, line)? {
            Operand::Place(place)
                if matches!(
                    place.kind,
                    FieldType::Optional(_)
                        | FieldType::Set { .. }
                        | FieldType::List { .. }
                        | FieldType::Variant { .. }
                ) =>
            {
                let (ir, ty) = self.read(&place, line)?;
                Operand::Value(ir, ty)
            }
            operand => operand,
        };
        let operand = match operand {
            Operand::Value(ir, ty @ Ty::Optional(_)) => {
                self.partial(&subject, Absence::Nothing);
                let (ir, ty) = unwrap(ir, ty, &format!("{subject} is nothing"));
                Operand::Value(ir, ty)
            }
            operand => operand,
        };
        let missing = || {
            let call = Method::named(name)
                .map(|method| format!("; a method is called as {subject}.{}", method.usage()))
                .unwrap_or_default();
            Error::at(line, format!("{subject} has no member {name}{call}"))
                .coded(Code::NameUnknown)
        };
        match operand {
            Operand::Place(place) => {
                let member = place.member(name).ok_or_else(|| {
                    if let FieldType::Record(members) = &place.kind {
                        missing().suggest_closest(name, members.iter().map(|(m, _)| m.as_str()))
                    } else {
                        missing()
                    }
                })?;
                Ok(Operand::Place(member))
            }
            Operand::Value(ir, ty) => {
                if let Some(result) = self.case_member(name, &ir, &ty, &subject, line) {
                    let (ir, value) = result?;
                    if let Some(absence) = self.missing_member(name, &ty) {
                        self.partial(&subject, absence);
                    }
                    return Ok(Operand::Value(ir, value));
                }
                let (offset, member) = ty.member(name).ok_or_else(missing)?;
                let slice = parts(ir)
                    .into_iter()
                    .skip(offset)
                    .take(member.width())
                    .collect();
                Ok(Operand::Value(tuple(slice), member.clone()))
            }
        }
    }

    /// The entry `key` of the map at `place`.
    pub(super) fn index(&mut self, place: Place, key: &Expr, line: usize) -> Result<Place> {
        let FieldType::Map { keys, value, .. } = &place.kind else {
            return Err(Error::at(line, format!("{} is not a map", place.label)));
        };
        let stride = value.width();
        let mut entry = Place {
            kind: value.as_ref().clone(),
            ..place.clone()
        };
        if matches!(key, Expr::Each) {
            if place.every.is_some() || !place.steps.is_empty() {
                return Err(Error::at(
                    line,
                    "'[each]' cannot follow a key that is not a constant, or another '[each]'",
                ));
            }
            entry.every = Some((keys.size(), stride));
            return Ok(entry);
        }
        match self.key(key, keys, &place.label, line)? {
            Ir::Const(raw) => {
                entry.offset = key_slot(place.offset, keys, stride, raw, &place.label)
                    .map_err(|message| Error::at(line, message))?;
            }
            key => {
                if place.every.is_some() {
                    return Err(Error::at(
                        line,
                        "after '[each]', every key must be a constant",
                    ));
                }
                entry.steps.push(KeyStep {
                    key,
                    keys: keys.clone(),
                    stride,
                    field: place.label.clone(),
                });
            }
        }
        Ok(entry)
    }

    /// `base.method(argument)`: an operation on a set or a list. One that
    /// may be nothing is read first; calling a method of nothing is a fault.
    pub(super) fn call(
        &mut self,
        base: &Expr,
        method: Method,
        argument: Option<&Expr>,
        line: usize,
    ) -> Result<(Ir, Ty)> {
        let subject = self.subject(base);
        let (mut ir, mut ty) = self.expr_as(base, None, line)?;
        if matches!(ty, Ty::Optional(_)) {
            self.partial(&subject, Absence::Nothing);
            (ir, ty) = unwrap(ir, ty, &format!("{subject} is nothing"));
        }
        match (&ty, method, argument) {
            (Ty::Set(_), Method::Size, None) => Ok((set_size(ir), Ty::Int)),
            (
                Ty::List { capacity, element },
                Method::Size | Method::First | Method::Last | Method::Rest,
                None,
            ) => {
                if method != Method::Size {
                    self.partial(&subject, Absence::Empty);
                }
                Ok(list_property(method, ir, *capacity, element, &subject))
            }
            (Ty::Set(elements), Method::Add | Method::Remove, Some(member)) => {
                let member = self.element(member, elements, line)?;
                let add = method == Method::Add;
                let held = parts(ir)
                    .into_iter()
                    .zip(elements.raws())
                    .map(|(mine, raw)| match (is_raw(&member, raw), add) {
                        (Ir::Const(0), _) => mine,
                        (Ir::Const(_), true) => Ir::Const(1),
                        (Ir::Const(_), false) => Ir::Const(0),
                        (hit, true) => or(hit, mine),
                        (hit, false) => and(not(hit), mine),
                    })
                    .collect();
                Ok((tuple(held), ty))
            }
            (Ty::Set(_), Method::Union | Method::Difference, Some(other)) => {
                let (other, other_ty) = self.expr_as(other, Some(&ty), line)?;
                if other_ty != ty {
                    return Err(Error::at(
                        line,
                        format!(
                            "{} combines {} with another like it, not with {}",
                            method.name(),
                            self.describe_ty(&ty),
                            self.describe_ty(&other_ty)
                        ),
                    )
                    .coded(Code::TypeMismatch));
                }
                let union = method == Method::Union;
                let held = parts(ir)
                    .into_iter()
                    .zip(parts(other))
                    .map(|(mine, theirs)| {
                        if union {
                            or(mine, theirs)
                        } else {
                            and(mine, not(theirs))
                        }
                    })
                    .collect();
                Ok((tuple(held), ty))
            }
            (Ty::List { capacity, element }, Method::Append, Some(item)) => {
                let item = self.item(item, element, line)?;
                Ok((list_append(ir, *capacity, element, item, &subject), ty))
            }
            (Ty::List { capacity, element }, Method::Remove | Method::RemoveAll, Some(item)) => {
                if capacity
                    .saturating_mul(*capacity)
                    .saturating_mul(element.width())
                    > MAX_SLOTS
                {
                    return Err(Error::at(
                        line,
                        format!("{} needs a smaller list than {subject}", method.name()),
                    ));
                }
                let item = self.item(item, element, line)?;
                let every = method == Method::RemoveAll;
                Ok((list_remove(ir, *capacity, element, &item, every), ty))
            }
            _ => Err(Error::at(line, no_method(&subject, &ty, method)).coded(Code::TypeMismatch)),
        }
    }

    /// `attempts of phase`: a member of the case `phase` holds. Reading it
    /// while `phase` holds a case without that member is a fault.
    pub(super) fn case_member(
        &self,
        name: &str,
        ir: &Ir,
        ty: &Ty,
        what: &str,
        line: usize,
    ) -> Option<Result<(Ir, Ty)>> {
        let Ty::Variant(cases) = ty else {
            return None;
        };
        let (tag, payloads) = split_variant(parts(ir.clone()), cases);
        let mut holders = Vec::new();
        let mut member_ty: Option<Ty> = None;
        for ((case, members), payload) in cases.iter().zip(&payloads) {
            let record = Ty::Record(members.clone());
            let Some((offset, member)) = record.member(name) else {
                continue;
            };
            member_ty = match member_ty {
                None => Some(member.clone()),
                Some(seen) => match seen.join(member) {
                    Some(joined) => Some(joined),
                    None => {
                        return Some(Err(Error::at(
                            line,
                            format!("{name} has a different type in different cases of {what}"),
                        )));
                    }
                },
            };
            let slice: Vec<Ir> = payload
                .iter()
                .skip(offset)
                .take(member.width())
                .cloned()
                .collect();
            holders.push((*case, slice));
        }
        let Some(member_ty) = member_ty else {
            return Some(Err(Error::at(
                line,
                format!("no value of {what} has a member {name}"),
            )));
        };
        let names: Vec<String> = holders
            .iter()
            .map(|(case, _)| self.symbols.get(at(*case)).cloned().unwrap_or_default())
            .collect();
        let missing = Ir::Absent(format!(
            "{what} is not {}, so it has no {name}",
            names.join(" or ")
        ));
        let read = (0..member_ty.width())
            .map(|part| {
                holders
                    .iter()
                    .rev()
                    .fold(missing.clone(), |otherwise, (case, slice)| {
                        choose(
                            is_raw(&tag, i64::from(*case)),
                            slice.get(part).cloned().unwrap_or(Ir::Const(0)),
                            otherwise,
                        )
                    })
            })
            .collect();
        Some(Ok((tuple(read), member_ty)))
    }

    /// The cases of `ty` that lack the member `name`, when some do.
    pub(super) fn missing_member(&self, name: &str, ty: &Ty) -> Option<Absence> {
        let Ty::Variant(cases) = ty else {
            return None;
        };
        let (holders, others): (Vec<_>, Vec<_>) = cases
            .iter()
            .partition(|(_, members)| members.iter().any(|(member, _)| member == name));
        let names = |cases: Vec<&(u32, Vec<(String, Ty)>)>| -> Vec<String> {
            cases
                .into_iter()
                .map(|(case, _)| self.symbols.get(at(*case)).cloned().unwrap_or_default())
                .collect()
        };
        (!others.is_empty()).then(|| Absence::Case {
            holders: names(holders),
            others: names(others),
        })
    }

    /// Records that the read being compiled faults when `subject` is absent.
    /// How messages name the value `expr` reads, in the state it is read from.
    pub(super) fn subject(&self, expr: &Expr) -> String {
        let text = describe_expr(expr);
        match self.step {
            StepReads::Before { .. } => format!("previous {text}"),
            StepReads::One | StepReads::After => text,
        }
    }

    pub(super) fn partial(&mut self, subject: &str, absence: Absence) {
        if let Some(span) = self.reading {
            self.partial_reads.push(PartialRead {
                span,
                subject: subject.to_string(),
                absence,
            });
        }
    }
}

/// Why `subject`, a value of type `ty`, cannot take `method`.
pub(super) fn no_method(subject: &str, ty: &Ty, method: Method) -> String {
    let offered = |on_sets: bool| {
        Method::ALL
            .into_iter()
            .filter(|method| method.applies_to(on_sets))
            .map(Method::usage)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let name = method.name();
    match ty {
        Ty::Set(_) => format!("a set has no {name}; its methods are {}", offered(true)),
        Ty::List { .. } => format!("a list has no {name}; its methods are {}", offered(false)),
        _ => format!(
            "{subject} is {}, and only sets and lists have methods",
            ty.noun()
        ),
    }
}

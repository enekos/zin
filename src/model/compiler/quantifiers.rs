//! `every`, `some` and `count` over a type, a set or a list.
use crate::ast::{BinaryOperator, Expr, Quantifier};
use crate::explain::Code;
use crate::model::collections::{positions, split_list};
use crate::model::compiler::{Compiler, Place};
use crate::model::ir::{Ir, and, binary, implies, parts, select, tuple};
use crate::model::types::{Ty, expect};
use crate::model::{Domain, FieldType};
use crate::{Error, Result};

pub(super) const MAX_QUANTIFIER_VALUES: usize = 10_000;

pub(super) const MAX_NESTED_QUANTIFIER_VALUES: usize = 10_000_000;

/// What a quantifier variable ranges over.
pub(super) struct Range {
    /// The values the variable's local takes.
    pub(super) values: Domain,
    pub(super) ty: Ty,
    /// Whether the current value takes part: the set holds it, or the list
    /// is that long. `None` when every value does.
    pub(super) guard: Option<Ir>,
    /// For a list, the item at the position the local holds.
    pub(super) item: Option<Ir>,
}

impl Compiler<'_> {
    /// `every x in s satisfies ...` over the members of the set field `s`.
    pub(super) fn over_set(
        &mut self,
        quantifier: Quantifier,
        variable: &str,
        place: &Place,
        body: &Expr,
        line: usize,
    ) -> Result<(Ir, Ty)> {
        let FieldType::Set { elements, .. } = &place.kind else {
            return Err(Error::at(
                line,
                format!(
                    "a quantifier ranges over a type or a set, and {} is neither",
                    place.label
                ),
            ));
        };
        let elements = elements.clone();
        let (held, _) = self.read(place, line)?;
        let what = format!("one of {}", self.describe(&elements));
        let member = Ir::Local(self.scope.len());
        let range = Range {
            ty: Ty::of(&elements),
            guard: Some(select(member, &elements, parts(held), what)),
            item: None,
            values: elements,
        };
        self.quantify(quantifier, variable, range, body, line)
    }

    /// `every m in l satisfies ...` over the items of the list field `l`.
    pub(super) fn over_list(
        &mut self,
        quantifier: Quantifier,
        variable: &str,
        place: &Place,
        body: &Expr,
        line: usize,
    ) -> Result<(Ir, Ty)> {
        let FieldType::List { capacity, element } = &place.kind else {
            return Err(Error::at(line, "internal error: not a list"));
        };
        let (capacity, element) = (*capacity, Ty::of_kind(element));
        let (list, _) = self.read(place, line)?;
        let (length, items) = split_list(list, element.width());
        let local = self.scope.len();
        let at = positions(capacity);
        let item = (0..element.width())
            .map(|part| {
                select(
                    Ir::Local(local),
                    &at,
                    items.iter().map(|item| item[part].clone()).collect(),
                    format!("a position in {}", place.label),
                )
            })
            .collect();
        let range = Range {
            ty: element,
            guard: Some(binary(BinaryOperator::Greater, length, Ir::Local(local))),
            item: Some(tuple(item)),
            values: at,
        };
        self.quantify(quantifier, variable, range, body, line)
    }

    pub(super) fn quantified(
        &mut self,
        quantifier: Quantifier,
        variable: &str,
        domain: &str,
        body: &Expr,
        line: usize,
    ) -> Result<(Ir, Ty)> {
        if !self.types.contains_key(domain)
            && let Some(place) = self.field(domain).or_else(|| self.given(domain))
        {
            if matches!(place.kind, FieldType::List { .. }) {
                return self.over_list(quantifier, variable, &place, body, line);
            }
            return self.over_set(quantifier, variable, &place, body, line);
        }
        let domain = match self.types.get(domain) {
            Some(FieldType::Scalar(domain)) => domain.clone(),
            Some(_) => {
                return Err(Error::at(
                    line,
                    format!(
                        "a quantifier ranges over integers, booleans or enums, and {domain} is not one"
                    ),
                ));
            }
            None => {
                let collections = self.fields.iter().filter(|field| {
                    matches!(field.kind, FieldType::Set { .. } | FieldType::List { .. })
                });
                return Err(Error::at(
                    line,
                    format!("unknown type {domain}; declare it in a types block"),
                )
                .coded(Code::NameUnknown)
                .suggest_closest(
                    domain,
                    self.scalar_types()
                        .chain(collections.map(|field| field.name.as_str())),
                ));
            }
        };
        let range = Range {
            ty: Ty::of(&domain),
            guard: None,
            item: None,
            values: domain,
        };
        self.quantify(quantifier, variable, range, body, line)
    }

    /// Compiles `body` with `variable` ranging over `range`. Every quantifier
    /// ends here, so the limits hold whatever it ranges over.
    pub(super) fn quantify(
        &mut self,
        quantifier: Quantifier,
        variable: &str,
        range: Range,
        body: &Expr,
        line: usize,
    ) -> Result<(Ir, Ty)> {
        let Range {
            values,
            ty,
            guard,
            item,
        } = range;
        if values.size() > MAX_QUANTIFIER_VALUES {
            return Err(Error::at(
                line,
                format!("a quantifier may range over at most {MAX_QUANTIFIER_VALUES} values"),
            ));
        }
        if self.field_ids.contains_key(variable) {
            return Err(Error::at(
                line,
                format!("{variable} has the same name as a state field"),
            ));
        }
        // Each quantifier is bounded, but nesting multiplies the work of
        // one evaluation, which happens in every state.
        let outer = self.quantified;
        self.quantified = outer.saturating_mul(values.size().max(1));
        if self.quantified > MAX_NESTED_QUANTIFIER_VALUES {
            return Err(Error::at(
                line,
                format!(
                    "nested quantifiers may visit at most {MAX_NESTED_QUANTIFIER_VALUES} \
                     combinations of values"
                ),
            ));
        }
        let local = self.scope.len();
        let views = self.views.len();
        if let Some(item) = item {
            self.views.push((local, item, ty.clone()));
        }
        self.scope.push((variable.to_string(), ty));
        self.locals = self.locals.max(self.scope.len());
        let body = self.expr(body, line);
        self.scope.pop();
        self.views.truncate(views);
        self.quantified = outer;
        let (body, body_ty) = body?;
        expect(&body_ty, &Ty::Bool, "the condition of a quantifier", line)?;
        let body = match (guard, quantifier) {
            (None, _) => body,
            (Some(guard), Quantifier::Every) => implies(guard, body),
            (Some(guard), Quantifier::Some | Quantifier::Count) => and(guard, body),
        };
        let ty = match quantifier {
            Quantifier::Count => Ty::Int,
            Quantifier::Every | Quantifier::Some => Ty::Bool,
        };
        Ok((
            Ir::Quantified {
                quantifier,
                local,
                values: values.raws(),
                body: Box::new(body),
            },
            ty,
        ))
    }
}

//! Literals and operators.
use crate::ast::{BinaryOperator, Expr, UnaryOperator, Value};
use crate::explain::{self, Code};
use crate::model::collections::{longer, split_list};
use crate::model::compiler::names::{describe_expr, read_span};
use crate::model::compiler::{Compiler, Operand};
use crate::model::ir::{
    Ir, and, binary, can_be_absent, choose, equal, is_raw, not, or, parts, select, tuple,
};
use crate::model::types::{Ty, assignable, bare_tags, coerce, equal_as, expect, unwrap};
use crate::model::{Absence, Domain, FieldType};
use crate::{Error, Result};

/// Bound the active compiler path, including the use site, definitions and
/// left-associated operators that did not recurse while being parsed.
pub(super) const MAX_OPERAND_DEPTH: usize = 64;

/// Whether `expr` is a literal that takes its type from the other side.
pub(super) fn record_literal(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Record(_)
            | Expr::Case { .. }
            | Expr::Map { .. }
            | Expr::Set(_)
            | Expr::List(_)
            | Expr::Literal(Value::Nothing)
    )
}

impl Compiler<'_> {
    /// Compiles `expr` where an integer, boolean or enum is needed: the value
    /// of an optional is read, and reading it when it is nothing is a fault.
    pub(super) fn expr(&mut self, expr: &Expr, line: usize) -> Result<(Ir, Ty)> {
        let (ir, ty) = self.expr_as(expr, None, line)?;
        if !matches!(ty, Ty::Optional(_)) {
            return Ok((ir, ty));
        }
        if let Some(span) = read_span(expr) {
            let saved = self.reading.replace(span);
            self.partial(&self.subject(expr), Absence::Nothing);
            self.reading = saved;
        }
        Ok(unwrap(
            ir,
            ty,
            &format!("{} is nothing", self.subject(expr)),
        ))
    }

    /// Compiles `expr` to a value. `want` is the type the context expects,
    /// which a record literal needs to order its members.
    pub(super) fn expr_as(
        &mut self,
        expr: &Expr,
        want: Option<&Ty>,
        line: usize,
    ) -> Result<(Ir, Ty)> {
        if let Some(read) = self.scalar_field(expr) {
            return Ok(read);
        }
        match self.operand(expr, want, line)? {
            Operand::Place(place) => self.read(&place, line),
            Operand::Value(ir, ty) => Ok((ir, ty)),
        }
    }

    pub(super) fn operand(
        &mut self,
        expr: &Expr,
        want: Option<&Ty>,
        line: usize,
    ) -> Result<Operand> {
        if self.operand_depth == MAX_OPERAND_DEPTH {
            return Err(Error::at(
                line,
                format!(
                    "expression exceeds {MAX_OPERAND_DEPTH} nested operands after expanding definitions"
                ),
            ));
        }
        self.operand_depth += 1;
        let result = self.compile_operand(expr, want, line);
        self.operand_depth -= 1;
        result
    }

    pub(super) fn compile_operand(
        &mut self,
        expr: &Expr,
        want: Option<&Ty>,
        line: usize,
    ) -> Result<Operand> {
        match expr {
            Expr::Name { name, span } => self
                .name(name, line)
                .map_err(|e| self.suggest_name(e, name, want).within(*span)),
            Expr::Member { base, name, span } => {
                let saved = self.reading.replace(*span);
                let result = self.access(name, base, line).map_err(|e| e.within(*span));
                self.reading = saved;
                result
            }
            Expr::Previous { value, span } => self
                .previous(value, want, line)
                .map_err(|e| e.within(*span)),
            Expr::Subscript { base, key } => match self.operand(base, None, line)? {
                Operand::Place(place) => Ok(Operand::Place(self.index(place, key, line)?)),
                Operand::Value(_, ty) => Err(Error::at(
                    line,
                    format!("only a map in the state can be indexed, not {}", ty.noun()),
                )),
            },
            other => {
                let (ir, ty) = self.value(other, want, line)?;
                Ok(Operand::Value(ir, ty))
            }
        }
    }

    pub(super) fn value(
        &mut self,
        expr: &Expr,
        want: Option<&Ty>,
        line: usize,
    ) -> Result<(Ir, Ty)> {
        match expr {
            Expr::Literal(Value::Integer(raw)) => Ok((Ir::Const(*raw), Ty::Int)),
            Expr::Literal(Value::Boolean(flag)) => Ok((Ir::Const(i64::from(*flag)), Ty::Bool)),
            Expr::Literal(Value::Symbol(name)) => match self.symbol_ids.get(name).copied() {
                Some(id) => self.symbol(id, line),
                None => Err(Error::at(line, format!("unknown enum value \"{name}\""))
                    .coded(Code::NameUnknown)
                    .suggest(
                        &format!("\"{name}\""),
                        explain::closest(name, self.symbol_candidates(want))
                            .into_iter()
                            .map(|value| format!("\"{value}\""))
                            .collect(),
                    )),
            },
            Expr::Literal(Value::Map(_)) => Err(Error::at(line, "map literals are not supported")),
            Expr::Literal(Value::Nothing) => Ok((Ir::Const(0), Ty::Nothing)),
            Expr::Literal(Value::List(_)) => Err(Error::at(line, "list values are written [a, b]")),
            Expr::Literal(Value::Tagged { .. }) => Err(Error::at(
                line,
                "write a case with members as 'name(member: value)'",
            )),
            Expr::Case {
                name,
                members,
                span,
            } => self
                .construct(name, members, want, line)
                .map_err(|error| error.within(*span)),
            Expr::Map { entries, default } => {
                let Some(Ty::Map { keys, value }) = want else {
                    return Err(Error::at(line, "a map literal needs a map type"));
                };
                self.map_literal(entries, default.as_deref(), keys, value, line)
            }
            Expr::Call {
                base,
                method,
                argument,
                span,
            } => {
                let saved = self.reading.replace(*span);
                let result = self
                    .call(base, *method, argument.as_deref(), line)
                    .map_err(|e| e.within(*span));
                self.reading = saved;
                result
            }
            Expr::In { item, collection } => self.contains(item, collection, line),
            Expr::Matches { value, case, span } => {
                let case = Expr::Literal(Value::Symbol(case.clone()));
                self.binary(BinaryOperator::Equal, value, &case, true, line)
                    .map_err(|e| e.within(*span))
            }
            Expr::Name { .. } | Expr::Member { .. } | Expr::Subscript { .. } => {
                self.expr_as(expr, want, line)
            }
            Expr::Each => Err(Error::at(
                line,
                "'[each]' names all keys at once, so it can only be assigned to",
            )),
            Expr::Record(members) => self.record(members, want, line),
            Expr::Set(members) => self.set_literal(members, want, line),
            Expr::List(items) => match want {
                Some(Ty::List { capacity, element }) => {
                    self.list_literal(items, *capacity, element, line)
                }
                _ => Err(literal_needs("[...]", "list", want, line)),
            },
            Expr::Previous { value, span } => {
                match self
                    .previous(value, want, line)
                    .map_err(|e| e.within(*span))?
                {
                    Operand::Place(place) => self.read(&place, line),
                    Operand::Value(ir, ty) => Ok((ir, ty)),
                }
            }
            Expr::Unary { operator, value } => {
                let (value, ty) = self.expr(value, line)?;
                match operator {
                    UnaryOperator::Not => {
                        expect(&ty, &Ty::Bool, "'not'", line)?;
                        Ok((not(value), Ty::Bool))
                    }
                    UnaryOperator::Negate => {
                        expect(&ty, &Ty::Int, "'-'", line)?;
                        Ok((Ir::Negate(Box::new(value)), Ty::Int))
                    }
                }
            }
            Expr::Binary {
                operator,
                left,
                right,
            } => self.binary(*operator, left, right, false, line),
            Expr::If {
                condition,
                then,
                otherwise,
            } => {
                let (condition, ty) = self.expr(condition, line)?;
                expect(&ty, &Ty::Bool, "the condition of 'if'", line)?;
                let ((then, then_ty), (otherwise, otherwise_ty)) =
                    self.pair(then, otherwise, want, line)?;
                let Some(ty) = then_ty.join(&otherwise_ty) else {
                    return Err(Error::at(
                        line,
                        format!(
                            "both branches of 'if' must have the same kind of value, but one is {} and the other {}",
                            then_ty.noun(),
                            otherwise_ty.noun()
                        ),
                    ));
                };
                let then = coerce(parts(then), &then_ty, &ty);
                let otherwise = coerce(parts(otherwise), &otherwise_ty, &ty);
                let branches = then
                    .into_iter()
                    .zip(otherwise)
                    .map(|(then, otherwise)| choose(condition.clone(), then, otherwise))
                    .collect();
                Ok((tuple(branches), ty))
            }
            Expr::Quantified {
                quantifier,
                variable,
                domain,
                body,
            } => self.quantified(*quantifier, variable, domain, body, line),
            Expr::OrElse { value, default } => self.or_else(value, default, line),
        }
    }

    /// Two operands that must agree in type: a record literal on one side
    /// takes its member order from the other.
    pub(super) fn pair(
        &mut self,
        left: &Expr,
        right: &Expr,
        want: Option<&Ty>,
        line: usize,
    ) -> Result<((Ir, Ty), (Ir, Ty))> {
        if record_literal(left) && !record_literal(right) {
            let right = self.expr_as(right, want, line)?;
            let left = self.expr_as(left, Some(&right.1), line)?;
            Ok((left, right))
        } else {
            let left = self.expr_as(left, want, line)?;
            let right = self.expr_as(right, want.or(Some(&left.1)), line)?;
            Ok((left, right))
        }
    }

    pub(super) fn record(
        &mut self,
        members: &[(String, Expr)],
        want: Option<&Ty>,
        line: usize,
    ) -> Result<(Ir, Ty)> {
        if matches!(want, Some(Ty::Map { .. })) {
            return Err(Error::at(line, "write a map literal as map {key: value}"));
        }
        let order: Vec<(String, Option<Ty>)> = match want {
            Some(Ty::Record(wanted)) => {
                if let Some((extra, _)) = members
                    .iter()
                    .find(|(name, _)| !wanted.iter().any(|(member, _)| member == name))
                {
                    return Err(
                        Error::at(line, format!("this record has no member {extra}"))
                            .coded(Code::NameUnknown)
                            .suggest_closest(
                                extra,
                                wanted.iter().map(|(member, _)| member.as_str()),
                            ),
                    );
                }
                wanted
                    .iter()
                    .map(|(name, ty)| (name.clone(), Some(ty.clone())))
                    .collect()
            }
            _ => members
                .iter()
                .map(|(name, _)| (name.clone(), None))
                .collect(),
        };
        let mut irs = Vec::new();
        let mut tys = Vec::with_capacity(order.len());
        for (name, want) in order {
            let Some((_, value)) = members.iter().find(|(member, _)| *member == name) else {
                return Err(Error::at(
                    line,
                    format!("this record needs a value for {name}"),
                ));
            };
            let (ir, ty) = self.expr_as(value, want.as_ref(), line)?;
            irs.extend(parts(ir));
            tys.push((name, ty));
        }
        Ok((tuple(irs), Ty::Record(tys)))
    }

    /// `{key: value, ...}` where a map is expected: one value for every key.
    pub(super) fn map_literal(
        &mut self,
        members: &[(String, Expr)],
        default: Option<&Expr>,
        keys: &Domain,
        value: &Ty,
        line: usize,
    ) -> Result<(Ir, Ty)> {
        let names: Vec<String> = keys
            .raws()
            .into_iter()
            .map(|raw| self.raw_value(keys, raw).to_string())
            .collect();
        if let Some((extra, _)) = members.iter().find(|(name, _)| !names.contains(name)) {
            return Err(Error::at(line, format!("{extra} is not a key of this map"))
                .coded(Code::NameUnknown)
                .suggest_closest(extra, names.iter().map(String::as_str)));
        }
        self.check_symmetric_map_literal(members, default, keys, line)?;
        let mut entries = Vec::with_capacity(names.len());
        let mut joined = value.clone();
        for name in names {
            let Some(entry) = members
                .iter()
                .find(|(member, _)| *member == name)
                .map(|(_, entry)| entry)
                .or(default)
            else {
                return Err(Error::at(
                    line,
                    format!("this map needs a value for every key, and {name} has none"),
                ));
            };
            let (ir, ty) = self.expr_as(entry, Some(value), line)?;
            joined = joined.join(&ty).unwrap_or_else(|| ty.clone());
            entries.push((ir, ty));
        }
        // Every entry takes the same slots, so each is laid out as the joined
        // type: `{a: 1, b: nothing}` must not pack an integer next to an
        // absent optional.
        let irs = entries
            .into_iter()
            .flat_map(|(ir, ty)| coerce(parts(ir), &ty, &joined))
            .collect();
        Ok((
            tuple(irs),
            Ty::Map {
                keys: keys.clone(),
                value: Box::new(joined),
            },
        ))
    }

    /// A map literal names each key, so over an interchangeable type it
    /// singles values out unless every key gets the same value.
    pub(super) fn check_symmetric_map_literal(
        &self,
        members: &[(String, Expr)],
        default: Option<&Expr>,
        keys: &Domain,
        line: usize,
    ) -> Result<()> {
        let Domain::Enum(ids) = keys else {
            return Ok(());
        };
        let Some(kind) = ids.iter().find_map(|id| self.unnamed.get(id)) else {
            return Ok(());
        };
        let mut entries = members.iter().map(|(_, entry)| entry).chain(default);
        let first = entries.next();
        if entries.all(|entry| Some(entry) == first) {
            return Ok(());
        }
        Err(Error::at(
            line,
            format!(
                "this map is keyed by the interchangeable type {kind}, so giving its keys \
                 different values singles them out; give every key the same value, or set \
                 entries through a parameter or a quantifier"
            ),
        ))
    }

    /// `set {a, b}`, which takes its member type from the context.
    pub(super) fn set_literal(
        &mut self,
        items: &[Expr],
        want: Option<&Ty>,
        line: usize,
    ) -> Result<(Ir, Ty)> {
        let Some(Ty::Set(elements)) = want else {
            return Err(literal_needs("set {...}", "set", want, line));
        };
        let elements = elements.clone();
        let mut members = Vec::with_capacity(items.len());
        for item in items {
            members.push(self.element(item, &elements, line)?);
        }
        let held = elements
            .raws()
            .into_iter()
            .map(|raw| {
                members
                    .iter()
                    .map(|member| is_raw(member, raw))
                    .reduce(or)
                    .unwrap_or(Ir::Const(0))
            })
            .collect();
        Ok((tuple(held), Ty::Set(elements)))
    }

    /// `expr` as a value of `elements`, the element type of a set.
    pub(super) fn element(&mut self, expr: &Expr, elements: &Domain, line: usize) -> Result<Ir> {
        let (ir, ty) = self.expr(expr, line)?;
        if !assignable(&ty, &FieldType::Scalar(elements.clone())) {
            return Err(Error::at(
                line,
                format!(
                    "this set holds {}, not {}",
                    self.describe(elements),
                    self.describe_ty(&ty)
                ),
            )
            .coded(Code::TypeMismatch));
        }
        Ok(ir)
    }

    /// `item in collection`, where the collection is a set or a list.
    pub(super) fn contains(
        &mut self,
        item: &Expr,
        collection: &Expr,
        line: usize,
    ) -> Result<(Ir, Ty)> {
        let (held, ty) = self.expr_as(collection, None, line)?;
        match &ty {
            Ty::Set(elements) => {
                let member = self.element(item, elements, line)?;
                let what = format!("one of {}", self.describe(elements));
                Ok((select(member, elements, parts(held), what), Ty::Bool))
            }
            Ty::List { element, .. } => {
                let item = self.item(item, element, line)?;
                let (length, items) = split_list(held, element.width());
                let found = items
                    .into_iter()
                    .enumerate()
                    .map(|(position, held)| {
                        and(
                            longer(&length, position),
                            equal_as(held, item.clone(), element),
                        )
                    })
                    .reduce(or)
                    .unwrap_or(Ir::Const(0));
                Ok((found, Ty::Bool))
            }
            _ => Err(Error::at(
                line,
                format!(
                    "'in' needs a set or a list on its right, found {}",
                    ty.noun()
                ),
            )
            .coded(Code::TypeMismatch)),
        }
    }

    pub(super) fn binary(
        &mut self,
        operator: BinaryOperator,
        left: &Expr,
        right: &Expr,
        case_test: bool,
        line: usize,
    ) -> Result<(Ir, Ty)> {
        let ((left, left_ty), (right, right_ty)) =
            if matches!(operator, BinaryOperator::Equal | BinaryOperator::NotEqual) {
                self.pair(left, right, None, line)?
            } else {
                (self.expr(left, line)?, self.expr(right, line)?)
            };
        if case_test && !matches!(left_ty, Ty::Variant(_) | Ty::Enum(_)) {
            return Err(Error::at(
                line,
                format!(
                    "'matches' tests which case a 'one of' value is in, and this is {}",
                    left_ty.noun()
                ),
            )
            .coded(Code::TypeMismatch));
        }
        if let (Ty::Variant(cases), Ty::Enum(ids)) | (Ty::Enum(ids), Ty::Variant(cases)) =
            (&left_ty, &right_ty)
        {
            if !ids.iter().all(|id| cases.iter().any(|(tag, _)| tag == id)) {
                return Err(Error::at(line, "the case does not belong to this variant")
                    .coded(Code::TypeMismatch));
            }
            if !case_test && !bare_tags(cases, ids) {
                return Err(
                    Error::at(line, "use 'matches' to test a case that carries members")
                        .coded(Code::TypeMismatch),
                );
            }
        }
        if !left_ty.is_scalar() || !right_ty.is_scalar() {
            return self.compare_compound(operator, (left, left_ty), (right, right_ty), line);
        }
        let ty = match operator {
            BinaryOperator::And | BinaryOperator::Or | BinaryOperator::Implies => {
                let word = match operator {
                    BinaryOperator::And => "'and'",
                    BinaryOperator::Or => "'or'",
                    _ => "'implies'",
                };
                expect(&left_ty, &Ty::Bool, word, line)?;
                expect(&right_ty, &Ty::Bool, word, line)?;
                Ty::Bool
            }
            BinaryOperator::Equal | BinaryOperator::NotEqual => {
                match (&left_ty, &right_ty) {
                    (Ty::Int, Ty::Int) | (Ty::Bool, Ty::Bool) => {}
                    (Ty::Enum(left), Ty::Enum(right)) => {
                        if left.is_disjoint(right) {
                            return Err(Error::at(
                                line,
                                format!(
                                    "this comparison can never be true: {} is never {}",
                                    self.describe_ty(&left_ty),
                                    self.describe_ty(&right_ty)
                                ),
                            ));
                        }
                    }
                    _ => {
                        return Err(Error::at(
                            line,
                            format!("cannot compare {} with {}", left_ty.noun(), right_ty.noun()),
                        )
                        .coded(Code::TypeMismatch));
                    }
                }
                Ty::Bool
            }
            BinaryOperator::Less
            | BinaryOperator::LessEqual
            | BinaryOperator::Greater
            | BinaryOperator::GreaterEqual => {
                expect(&left_ty, &Ty::Int, "an ordering comparison", line)?;
                expect(&right_ty, &Ty::Int, "an ordering comparison", line)?;
                Ty::Bool
            }
            BinaryOperator::Add
            | BinaryOperator::Subtract
            | BinaryOperator::Multiply
            | BinaryOperator::Divide => {
                expect(&left_ty, &Ty::Int, "arithmetic", line)?;
                expect(&right_ty, &Ty::Int, "arithmetic", line)?;
                Ty::Int
            }
        };
        Ok((binary(operator, left, right), ty))
    }

    /// `=` and `!=` on records and maps: every slot equal. Encodings are
    /// canonical, so equal values have equal slots.
    pub(super) fn compare_compound(
        &self,
        operator: BinaryOperator,
        (left, left_ty): (Ir, Ty),
        (right, right_ty): (Ir, Ty),
        line: usize,
    ) -> Result<(Ir, Ty)> {
        let negate = match operator {
            BinaryOperator::Equal => false,
            BinaryOperator::NotEqual => true,
            _ => {
                let culprit = if left_ty.is_scalar() {
                    &right_ty
                } else {
                    &left_ty
                };
                return Err(Error::at(
                    line,
                    format!("{} cannot be used with this operator", culprit.noun()),
                )
                .coded(Code::TypeMismatch));
            }
        };
        if let (Ty::Variant(_), Ty::Enum(_)) | (Ty::Enum(_), Ty::Variant(_)) = (&left_ty, &right_ty)
        {
            // Compare the tag with the value the other side holds. Its type
            // lists every value it could hold, which is the wrong question
            // unless it is a literal.
            let (tag, value) = if left_ty.is_scalar() {
                (right, left)
            } else {
                (left, right)
            };
            let tag = parts(tag).into_iter().next().unwrap_or(Ir::Const(0));
            let value = parts(value).into_iter().next().unwrap_or(Ir::Const(0));
            let is_case = equal(tag, value);
            return Ok((if negate { not(is_case) } else { is_case }, Ty::Bool));
        }
        let Some(joined) = left_ty.join(&right_ty) else {
            return Err(Error::at(
                line,
                format!(
                    "cannot compare {} with {}",
                    self.describe_ty(&left_ty),
                    self.describe_ty(&right_ty)
                ),
            )
            .coded(Code::TypeMismatch));
        };
        let equal = equal_as(
            coerce(parts(left), &left_ty, &joined),
            coerce(parts(right), &right_ty, &joined),
            &joined,
        );
        let ir = if negate { not(equal) } else { equal };
        Ok((ir, Ty::Bool))
    }

    /// `[a, b]` where a list is expected.
    pub(super) fn list_literal(
        &mut self,
        items: &[Expr],
        capacity: usize,
        element: &Ty,
        line: usize,
    ) -> Result<(Ir, Ty)> {
        if items.len() > capacity {
            return Err(Error::at(
                line,
                format!(
                    "this list holds at most {capacity} items, and {} are given",
                    items.len()
                ),
            ));
        }
        let mut out = vec![Ir::Const(i64::try_from(items.len()).unwrap_or(i64::MAX))];
        for item in items {
            out.extend(self.item(item, element, line)?);
        }
        out.extend(
            std::iter::repeat_with(|| Ir::Const(0))
                .take((capacity - items.len()) * element.width()),
        );
        Ok((
            tuple(out),
            Ty::List {
                capacity,
                element: Box::new(element.clone()),
            },
        ))
    }

    /// `expr` laid out as an item of type `element`.
    pub(super) fn item(&mut self, expr: &Expr, element: &Ty, line: usize) -> Result<Vec<Ir>> {
        let (ir, ty) = self.expr_as(expr, Some(element), line)?;
        if ty.join(element).as_ref() != Some(element) {
            return Err(Error::at(
                line,
                format!(
                    "this list holds {}, not {}",
                    self.describe_ty(element),
                    self.describe_ty(&ty)
                ),
            )
            .coded(Code::TypeMismatch));
        }
        Ok(coerce(parts(ir), &ty, element))
    }

    /// Construct a tagged value using the expected type when several types share a case.
    pub(super) fn construct(
        &mut self,
        tag: &str,
        members: &[(String, Expr)],
        want: Option<&Ty>,
        line: usize,
    ) -> Result<(Ir, Ty)> {
        let unknown = || Error::at(line, format!("unknown case {tag}")).coded(Code::NameUnknown);
        let id = self.symbol_ids.get(tag).copied().ok_or_else(unknown)?;
        let has =
            |ty: &Ty| matches!(ty, Ty::Variant(cases) if cases.iter().any(|(case, _)| *case == id));
        let ty = match want {
            Some(want) if has(want) => want.clone(),
            _ => {
                let mut candidates = self.variants.iter().filter(|ty| has(ty));
                let first = candidates.next().ok_or_else(unknown)?;
                if candidates.next().is_some() {
                    return Err(Error::at(
                        line,
                        format!(
                            "several enumerations have the value {tag}; compare or assign it to say which"
                        ),
                    ));
                };
                first.clone()
            }
        };
        let Ty::Variant(cases) = &ty else {
            return Err(Error::at(
                line,
                "internal error: not an enumeration with members",
            ));
        };
        let mut out = vec![Ir::Const(i64::from(id))];
        for (case, fields) in cases {
            let record = Ty::Record(fields.clone());
            if *case == id {
                let (ir, value) = self.record(members, Some(&record), line)?;
                if value.join(&record).is_none() {
                    return Err(Error::at(
                        line,
                        format!(
                            "{tag} has members {}, but this gives {}",
                            self.describe_ty(&record),
                            self.describe_ty(&value)
                        ),
                    )
                    .coded(Code::TypeMismatch));
                }
                out.extend(coerce(parts(ir), &value, &record));
            } else {
                out.extend(std::iter::repeat_with(|| Ir::Const(0)).take(record.width()));
            }
        }
        Ok((tuple(out), ty))
    }

    /// `value or else default`: every slot of `value`, or of `default` where
    /// reading `value` finds an absent value.
    pub(super) fn or_else(
        &mut self,
        value: &Expr,
        default: &Expr,
        line: usize,
    ) -> Result<(Ir, Ty)> {
        let (read, ty) = self.expr(value, line)?;
        if !can_be_absent(&read) {
            return Err(Error::at(
                line,
                format!(
                    "'or else' gives a default for a value that can be absent: the value of an optional, a member of an enumeration case, or first, last or rest of a list; {} is always there",
                    describe_expr(value)
                ),
            ));
        }
        let (fallback, fallback_ty) = self.expr_as(default, Some(&ty), line)?;
        let (fallback, fallback_ty) = unwrap(
            fallback,
            fallback_ty,
            &format!("{} is nothing", self.subject(default)),
        );
        let Some(joined) = ty.join(&fallback_ty) else {
            return Err(Error::at(
                line,
                format!(
                    "the default after 'or else' must be {}, like {}, not {}",
                    ty.noun(),
                    describe_expr(value),
                    fallback_ty.noun()
                ),
            )
            .coded(Code::TypeMismatch));
        };
        let read = coerce(parts(read), &ty, &joined);
        let fallback = coerce(parts(fallback), &fallback_ty, &joined);
        let probe = if read.len() > 1 {
            read.clone()
        } else {
            Vec::new()
        };
        let slots = read
            .into_iter()
            .zip(fallback)
            .map(|(value, default)| Ir::Recover {
                probe: probe.clone(),
                value: Box::new(value),
                default: Box::new(default),
            })
            .collect();
        Ok((tuple(slots), joined))
    }
}

/// What a literal that takes its type from the context reports without one.
pub(super) fn literal_needs(literal: &str, kind: &str, want: Option<&Ty>, line: usize) -> Error {
    match want {
        Some(other) => Error::at(
            line,
            format!(
                "{literal} writes a {kind}, and {} is needed here",
                other.noun()
            ),
        )
        .coded(Code::TypeMismatch),
        None => Error::at(
            line,
            format!("{literal} needs a {kind} on the other side of 'is' or 'becomes'"),
        ),
    }
}

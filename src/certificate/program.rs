//! Translate the scalar fragment directly from source ASTs. No model slots,
//! instructions or call tables cross the boundary from the explorer.
use crate::ast::{
    Action, Assignment, BinaryOperator, Expr, Field, PropertyKind, TypeExpr, UnaryOperator,
};
use crate::{Error, ErrorKind, Result, Spec, Value};

pub(super) fn limit(reason: &str) -> Error {
    Error::of(
        ErrorKind::Limit,
        None,
        format!("safety certificate: {reason}"),
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Term {
    Constant(Value),
    Field(usize),
    Param(usize),
    Unary(UnaryOperator, Box<Term>),
    Binary(BinaryOperator, Box<Term>, Box<Term>),
    If(Box<Term>, Box<Term>, Box<Term>),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Rule<'a> {
    pub name: &'a str,
    pub params: Vec<&'a TypeExpr>,
    pub guards: Vec<Term>,
    pub writes: Vec<(usize, Term)>,
}

#[derive(Debug)]
pub(super) struct Program<'a> {
    pub fields: Vec<&'a TypeExpr>,
    pub initial: Vec<Term>,
    pub claims: Vec<Term>,
    pub rules: Vec<Rule<'a>>,
}

struct Lower<'a> {
    spec: &'a Spec,
    remaining: usize,
}

impl<'a> Lower<'a> {
    fn domain(&self, field: &'a Field) -> Result<&'a TypeExpr> {
        let mut ty = &field.kind;
        for _ in 0..64 {
            match ty {
                TypeExpr::Named(name) => {
                    ty = &self
                        .spec
                        .types
                        .iter()
                        .find(|t| t.name == *name)
                        .ok_or_else(|| Error::at(field.line, "unknown scalar type"))?
                        .kind;
                }
                TypeExpr::Boolean | TypeExpr::Enum { .. } | TypeExpr::Integer { .. } => {
                    return Ok(ty);
                }
                _ => {
                    return Err(Error::at(
                        field.line,
                        format!(
                            "proofs support scalar fields and parameters only, found {}",
                            field.name
                        ),
                    ));
                }
            }
        }
        Err(limit("type nesting exceeds 64"))
    }

    fn term(&mut self, expr: &Expr, params: &[Field], line: usize, depth: usize) -> Result<Term> {
        if depth >= 64 || self.remaining == 0 {
            return Err(limit(
                "expression depth exceeds 64 or more than 100000 terms",
            ));
        }
        self.remaining -= 1;
        let mut child = |e| self.term(e, params, line, depth + 1).map(Box::new);
        Ok(match expr {
            Expr::Literal(v @ (Value::Integer(_) | Value::Symbol(_) | Value::Boolean(_))) => {
                Term::Constant(v.clone())
            }
            Expr::Name { name, .. } => {
                if let Some(i) = params.iter().position(|p| p.name == *name) {
                    Term::Param(i)
                } else if let Some(def) = self.spec.definitions.get(name) {
                    // A definition never captures the caller's parameters.
                    self.term(&def.expr, &[], def.line, depth + 1)?
                } else if let Some(value) =
                    self.spec.givens.get(name).and_then(|g| g.value.as_ref())
                {
                    // A given constant reads like a definition: its value,
                    // which names no parameter and no state.
                    self.term(&value.expr, &[], value.line, depth + 1)?
                } else if let Some(i) = self.spec.state.iter().position(|f| f.name == *name) {
                    Term::Field(i)
                } else {
                    // Model::compile has already resolved undeclared names.
                    Term::Constant(Value::Symbol(name.clone()))
                }
            }
            Expr::Unary { operator, value } => Term::Unary(*operator, child(value)?),
            Expr::Binary {
                operator,
                left,
                right,
            } => Term::Binary(*operator, child(left)?, child(right)?),
            Expr::If {
                condition,
                then,
                otherwise,
            } => Term::If(child(condition)?, child(then)?, child(otherwise)?),
            _ => {
                return Err(Error::at(
                    line,
                    "proofs require scalar expressions without collections or quantifiers",
                ));
            }
        })
    }

    fn writes(
        &mut self,
        assignments: &[Assignment],
        params: &[Field],
    ) -> Result<Vec<(usize, Term)>> {
        let mut used = vec![false; self.spec.state.len()];
        let mut writes = Vec::new();
        for a in assignments {
            let Expr::Name { name, .. } = &a.place else {
                return Err(Error::at(a.line, "proofs require whole-field assignments"));
            };
            let i = self
                .spec
                .state
                .iter()
                .position(|f| f.name == *name)
                .ok_or_else(|| Error::at(a.line, "unknown assignment target"))?;
            if std::mem::replace(&mut used[i], true) {
                return Err(Error::at(
                    a.line,
                    "proofs require distinct assignment targets",
                ));
            }
            writes.push((i, self.term(&a.value, params, a.line, 0)?));
        }
        writes.sort_by_key(|(i, _)| *i);
        Ok(writes)
    }

    fn rule(&mut self, action: &'a Action) -> Result<Rule<'a>> {
        Ok(Rule {
            name: &action.name,
            params: action
                .params
                .iter()
                .map(|p| self.domain(p))
                .collect::<Result<_>>()?,
            guards: action
                .requires
                .iter()
                .map(|g| self.term(&g.expr, &action.params, g.line, 0))
                .collect::<Result<_>>()?,
            writes: self.writes(&action.assignments, &action.params)?,
        })
    }
}

/// Input has passed Zin's syntax and static checks. Every ordinary state
/// invariant is mandatory. Other kinds of properties have separate semantics.
impl<'a> Program<'a> {
    pub fn lower(spec: &'a Spec) -> Result<Self> {
        if !spec.components.is_empty() || !spec.component_specs.is_empty() {
            return Err(Error::new(
                "proofs require a single system without composition",
            ));
        }
        let mut lower = Lower {
            spec,
            remaining: 100_000,
        };
        let fields = spec
            .state
            .iter()
            .map(|f| lower.domain(f))
            .collect::<Result<Vec<_>>>()?;
        let initial = lower
            .writes(&spec.initially, &[])?
            .into_iter()
            .map(|(_, t)| t)
            .collect::<Vec<_>>();
        if initial.len() != fields.len() {
            return Err(Error::new("proofs require one initializer per field"));
        }
        let mut claims = Vec::new();
        for p in spec.properties.iter().filter(|p| !p.known) {
            match p.kind {
                PropertyKind::Always | PropertyKind::Never => {
                    let term = lower.term(&p.condition.expr, &[], p.line, 0)?;
                    claims.push(if p.kind == PropertyKind::Never {
                        Term::Unary(UnaryOperator::Not, Box::new(term))
                    } else {
                        term
                    });
                }
                PropertyKind::Sometimes
                | PropertyKind::AlwaysPossible
                | PropertyKind::Eventually
                | PropertyKind::LeadsTo
                | PropertyKind::Cause
                | PropertyKind::Take
                | PropertyKind::Step => {}
            }
        }
        if claims.is_empty() {
            return Err(Error::new(
                "proofs need at least one ordinary always or never property",
            ));
        }
        let rules = spec
            .actions
            .iter()
            .map(|action| lower.rule(action))
            .collect::<Result<_>>()?;
        Ok(Self {
            fields,
            initial,
            claims,
            rules,
        })
    }
}

//! Types, state fields, action signatures and the initial state.
use crate::ast::{Action, TypeDecl, TypeExpr, Value};
use crate::explain::Code;
use crate::model::compiler::{Compiler, check_duplicate_targets};
use crate::model::eval::{collect_writes, eval};
use crate::model::ir::parts;
use crate::model::types::{Ty, assignable, canonical, coerce};
use crate::model::{Domain, FieldInfo, FieldType, Param, Slot, at, index32};
use crate::{Error, Result};

pub(super) const MAX_SLOTS: usize = 4_096;

pub(super) const MAX_TYPE_DEPTH: usize = 64;

/// The running width of a record or variant after one more member, refused
/// once no state could hold it. Stops a short declaration that multiplies
/// wide members before the whole type is built.
pub(super) fn too_wide(width: usize, member: &FieldType, line: usize) -> Result<usize> {
    let width = width.saturating_add(member.width());
    if width > MAX_SLOTS {
        return Err(Error::at(
            line,
            format!("a type may hold at most {MAX_SLOTS} values"),
        ));
    }
    Ok(width)
}

impl Compiler<'_> {
    /// The interchangeable types: name, values and line.
    pub(super) fn interchangeable(&mut self) -> Result<Vec<(String, Vec<u32>, usize)>> {
        let mut groups = Vec::new();
        for declaration in self.spec.types.iter().filter(|type_| type_.interchangeable) {
            let Some(FieldType::Scalar(Domain::Enum(ids))) = self.types.get(&declaration.name)
            else {
                return Err(Error::at(
                    declaration.line,
                    format!(
                        "only an enumeration can be interchangeable, and {} is not one",
                        declaration.name
                    ),
                ));
            };
            for id in ids {
                self.unnamed.insert(*id, declaration.name.clone());
            }
            groups.push((declaration.name.clone(), ids.clone(), declaration.line));
        }
        Ok(groups)
    }

    /// Relabeling one interchangeable value must relabel it everywhere, so an
    /// enumeration holds all of an interchangeable type's values or none.
    pub(super) fn check_partial_groups(&self, groups: &[(String, Vec<u32>, usize)]) -> Result<()> {
        // Relabeling swaps values, not the members a case carries, so a
        // case with members cannot be one of the swapped values.
        for ty in &self.variants {
            let Ty::Variant(cases) = ty else { continue };
            for (id, members) in cases {
                let group = groups.iter().find(|(_, ids, _)| ids.contains(id));
                if let (false, Some((name, _, line))) = (members.is_empty(), group) {
                    return Err(Error::at(
                        *line,
                        format!(
                            "{} is a value of the interchangeable type {name} and also an \
                             enumeration case with members; rename one of them",
                            self.symbols.get(at(*id)).map_or("?", String::as_str)
                        ),
                    ));
                }
            }
        }
        for (ids, line) in &self.enums {
            for (name, group, _) in groups {
                let shared = group.iter().filter(|id| ids.contains(id)).count();
                let other_group = groups
                    .iter()
                    .any(|(other, values, _)| other != name && values == ids);
                if shared == 0 || (shared == group.len() && !other_group) {
                    continue;
                }
                return Err(Error::at(
                    *line,
                    format!(
                        "this enumeration shares values with the interchangeable type {name}; \
                         list all of its values ({}) or none of them",
                        group
                            .iter()
                            .map(|id| self.symbols.get(at(*id)).map_or("?", String::as_str))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ));
            }
        }
        Ok(())
    }

    pub(super) fn intern(&mut self, name: &str) -> u32 {
        if let Some(id) = self.symbol_ids.get(name) {
            return *id;
        }
        let id = index32(self.symbols.len());
        self.symbols.push(name.to_string());
        self.symbol_ids.insert(name.to_string(), id);
        id
    }

    pub(super) fn scalar(&mut self, kind: &TypeExpr, line: usize) -> Result<Domain> {
        match self.resolve(kind, line)? {
            FieldType::Scalar(domain) => Ok(domain),
            FieldType::Map { .. } => Err(Error::at(line, "a map is only allowed as a state field")),
            FieldType::Record(_) => Err(Error::at(
                line,
                "a record is only allowed in state; parameters are integers, booleans or enums",
            )),
            FieldType::Optional(_) => Err(Error::at(
                line,
                "'or nothing' is only allowed in state; parameters are integers, booleans or enums",
            )),
            FieldType::Set { .. } => Err(Error::at(
                line,
                "a set is only allowed in state; parameters are integers, booleans or enums",
            )),
            FieldType::List { .. } => Err(Error::at(
                line,
                "a list is only allowed in state; parameters are integers, booleans or enums",
            )),
            FieldType::Variant { .. } => Err(Error::at(
                line,
                "an enum value with members is only allowed in state; parameters are integers, booleans or enums",
            )),
        }
    }

    pub(super) fn resolve(&mut self, kind: &TypeExpr, line: usize) -> Result<FieldType> {
        Ok(FieldType::Scalar(match kind {
            TypeExpr::Integer { min, max } => Domain::Integer {
                min: *min,
                max: *max,
            },
            TypeExpr::Boolean => Domain::Boolean,
            TypeExpr::Enum { values } => {
                let mut ids = Vec::new();
                for value in values {
                    if value.is_empty() {
                        return Err(Error::at(line, "an enum value cannot be empty"));
                    }
                    let id = self.intern(value);
                    if ids.contains(&id) {
                        return Err(Error::at(line, format!("duplicate enum value {value}")));
                    }
                    ids.push(id);
                }
                self.enums.push((ids.clone(), line));
                Domain::Enum(ids)
            }
            TypeExpr::Named(name) => {
                return self.types.get(name).cloned().ok_or_else(|| {
                    Error::at(
                        line,
                        format!("unknown type {name}; declare it in a types block"),
                    )
                    .coded(Code::NameUnknown)
                    .suggest_closest(name, self.types.keys().map(String::as_str))
                });
            }
            TypeExpr::Optional(value) => {
                return Ok(FieldType::Optional(Box::new(self.resolve(value, line)?)));
            }
            TypeExpr::Variant(cases) => {
                let mut ids = Vec::with_capacity(cases.len());
                let mut resolved = Vec::with_capacity(cases.len());
                let mut width = 1usize;
                for (name, members) in cases {
                    let id = self.intern(name);
                    if ids.contains(&id) {
                        return Err(Error::at(line, format!("duplicate enum value {name}")));
                    }
                    ids.push(id);
                    let mut fields = Vec::with_capacity(members.len());
                    for member in members {
                        let kind = self
                            .resolve(&member.kind, member.line)
                            .map_err(|e| e.within(member.span))?;
                        width = too_wide(width, &kind, member.line)?;
                        fields.push((member.name.clone(), kind));
                    }
                    resolved.push((name.clone(), fields));
                }
                self.enums.push((ids.clone(), line));
                let kind = FieldType::Variant {
                    tags: Domain::Enum(ids),
                    cases: resolved,
                };
                self.variants.push(Ty::of_kind(&kind));
                return Ok(kind);
            }
            TypeExpr::List { capacity, element } => {
                let element = self.resolve(element, line)?;
                if capacity.saturating_mul(element.width()) > MAX_SLOTS {
                    return Err(Error::at(
                        line,
                        format!("a list may hold at most {MAX_SLOTS} values"),
                    ));
                }
                return Ok(FieldType::List {
                    capacity: *capacity,
                    element: Box::new(element),
                });
            }
            TypeExpr::Set(element) => {
                let elements = match self.types.get(element) {
                    Some(FieldType::Scalar(domain)) => domain.clone(),
                    Some(_) => {
                        return Err(Error::at(
                            line,
                            format!(
                                "set elements must be integers, booleans or enums, and {element} is not"
                            ),
                        ));
                    }
                    None => {
                        return Err(Error::at(
                            line,
                            format!("unknown element type {element}; declare it in a types block"),
                        )
                        .coded(Code::NameUnknown)
                        .suggest_closest(element, self.scalar_types()));
                    }
                };
                if elements.size() > MAX_SLOTS {
                    return Err(Error::at(
                        line,
                        format!("a set may hold at most {MAX_SLOTS} values"),
                    ));
                }
                return Ok(FieldType::Set {
                    element_type: element.clone(),
                    elements,
                });
            }
            TypeExpr::Record(members) => {
                let mut resolved = Vec::with_capacity(members.len());
                let mut width = 0usize;
                for member in members {
                    let kind = self
                        .resolve(&member.kind, member.line)
                        .map_err(|e| e.within(member.span))?;
                    width = too_wide(width, &kind, member.line)?;
                    resolved.push((member.name.clone(), kind));
                }
                return Ok(FieldType::Record(resolved));
            }
            TypeExpr::Map { key, value } => {
                let keys = match self.types.get(key) {
                    Some(FieldType::Scalar(domain)) => domain.clone(),
                    Some(_) => {
                        return Err(Error::at(
                            line,
                            format!(
                                "map keys must be integers, booleans or enums, and {key} is not"
                            ),
                        ));
                    }
                    None => {
                        return Err(Error::at(
                            line,
                            format!("unknown key type {key}; declare it in a types block"),
                        )
                        .coded(Code::NameUnknown)
                        .suggest_closest(key, self.scalar_types()));
                    }
                };
                if keys.size() > MAX_SLOTS {
                    return Err(Error::at(
                        line,
                        format!("a map may have at most {MAX_SLOTS} keys"),
                    ));
                }
                let value = self.resolve(value, line)?;
                return Ok(FieldType::Map {
                    key_type: key.clone(),
                    keys,
                    value: Box::new(value),
                });
            }
        }))
    }

    pub(super) fn declare_field(&mut self, name: &str, kind: &TypeExpr, line: usize) -> Result<()> {
        if self.field_ids.contains_key(name) {
            return Err(Error::at(line, format!("duplicate state field {name}")));
        }
        let offset = self.slots.len();
        let kind = self.resolve(kind, line)?;
        if offset.saturating_add(kind.width()) > MAX_SLOTS {
            return Err(Error::at(
                line,
                format!("the state may hold at most {MAX_SLOTS} values"),
            ));
        }
        self.lay_out(&kind, name);
        if self.slots.len() > MAX_SLOTS {
            return Err(Error::at(
                line,
                format!("the state may hold at most {MAX_SLOTS} values"),
            ));
        }
        self.field_ids.insert(name.to_string(), self.fields.len());
        self.fields.push(FieldInfo {
            name: name.to_string(),
            kind,
            offset,
        });
        Ok(())
    }

    /// Appends the slots of a value of type `kind`, labeled from `label`.
    pub(super) fn lay_out(&mut self, kind: &FieldType, label: &str) {
        match kind {
            FieldType::Scalar(domain) => self.slots.push(Slot {
                domain: domain.clone(),
                label: label.to_string(),
            }),
            FieldType::Map { keys, value, .. } => {
                for key in keys.raws() {
                    let key = self.raw_value(keys, key);
                    self.lay_out(value, &format!("{label}[{key}]"));
                }
            }
            FieldType::Record(members) => {
                for (name, kind) in members {
                    self.lay_out(kind, &format!("{label}.{name}"));
                }
            }
            FieldType::Optional(value) => {
                self.slots.push(Slot {
                    domain: Domain::Boolean,
                    label: label.to_string(),
                });
                self.lay_out(value, label);
            }
            FieldType::Set { elements, .. } => {
                for element in elements.raws() {
                    let element = self.raw_value(elements, element);
                    self.slots.push(Slot {
                        domain: Domain::Boolean,
                        label: format!("{label} has {element}"),
                    });
                }
            }
            FieldType::Variant { tags, cases } => {
                self.slots.push(Slot {
                    domain: tags.clone(),
                    label: label.to_string(),
                });
                for (_, members) in cases {
                    for (member, kind) in members {
                        self.lay_out(kind, &format!("{label}.{member}"));
                    }
                }
            }
            FieldType::List { capacity, element } => {
                self.slots.push(Slot {
                    domain: Domain::Integer {
                        min: 0,
                        max: i64::try_from(*capacity).unwrap_or(i64::MAX),
                    },
                    label: format!("{label}.size()"),
                });
                for position in 0..*capacity {
                    self.lay_out(element, &format!("item {} of {label}", position + 1));
                }
            }
        }
    }

    pub(super) fn raw_value(&self, domain: &Domain, raw: i64) -> Value {
        match domain {
            Domain::Integer { .. } => Value::Integer(raw),
            Domain::Boolean => Value::Boolean(raw != 0),
            Domain::Enum(_) => Value::Symbol(
                usize::try_from(raw)
                    .ok()
                    .and_then(|index| self.symbols.get(index))
                    .cloned()
                    .unwrap_or_default(),
            ),
        }
    }

    pub(super) fn declare_type(&mut self, declaration: &TypeDecl) -> Result<()> {
        let domain = self.resolve(&declaration.kind, declaration.line)?;
        // Each use of a name copies the type it stands for. Declarations
        // resolve in order, so bounding every one bounds the copies too.
        if domain.width() > MAX_SLOTS {
            return Err(Error::at(
                declaration.line,
                format!("a type may hold at most {MAX_SLOTS} values"),
            ));
        }
        if domain.depth() > MAX_TYPE_DEPTH {
            return Err(Error::at(
                declaration.line,
                format!("types may nest at most {MAX_TYPE_DEPTH} levels deep"),
            ));
        }
        if matches!(domain, FieldType::Map { .. }) {
            return Err(Error::at(
                declaration.line,
                "a named type cannot be a map; declare the map in state",
            ));
        }
        if self
            .types
            .insert(declaration.name.clone(), domain)
            .is_some()
        {
            return Err(Error::at(
                declaration.line,
                format!("type {} is declared twice", declaration.name),
            ));
        }
        Ok(())
    }

    pub(super) fn signature(&mut self, action: &Action) -> Result<Vec<Param>> {
        if self
            .spec
            .actions
            .iter()
            .any(|other| other.name == action.name && other.line < action.line)
        {
            return Err(Error::at(
                action.line,
                format!("duplicate action {}", action.name),
            ));
        }
        let mut params: Vec<Param> = Vec::new();
        for param in &action.params {
            if params.iter().any(|other| other.name == param.name) {
                return Err(
                    Error::at(param.line, format!("duplicate parameter {}", param.name))
                        .spanned(param.span),
                );
            }
            if self.field_ids.contains_key(&param.name) {
                return Err(Error::at(
                    param.line,
                    format!(
                        "parameter {} has the same name as a state field",
                        param.name
                    ),
                )
                .spanned(param.span));
            }
            params.push(Param {
                name: param.name.clone(),
                domain: self
                    .scalar(&param.kind, param.line)
                    .map_err(|e| e.within(param.span))?,
            });
        }
        Ok(params)
    }

    /// Checks and evaluates every `given` constant. A value may read the
    /// givens whose values are written above it, and no state.
    pub(super) fn declare_givens(&mut self) -> Result<()> {
        let spec = self.spec;
        let mut order: Vec<_> = spec.givens.iter().collect();
        order.sort_by_key(|(_, given)| given.value.as_ref().map_or(usize::MAX, |v| v.line));
        for (name, given) in order {
            // A value nothing asks for is data another specification reads.
            let Some(field) = &given.kind else {
                continue;
            };
            let Some(value) = &given.value else {
                return Err(Error::at(
                    field.line,
                    format!(
                        "{name} is given no value; write 'given {name} is <value>' here or in an included file"
                    ),
                )
                .coded(Code::GivenMissing)
                .spanned(field.span));
            };
            if self.field_ids.contains_key(name)
                || self.symbol_ids.contains_key(name)
                || self.types.contains_key(name)
                || spec.definitions.contains_key(name)
            {
                return Err(Error::at(
                    field.line,
                    format!("given {name} conflicts with a field, type, definition or enum case"),
                )
                .spanned(field.span));
            }
            let kind = self
                .resolve(&field.kind, field.line)
                .map_err(|e| e.within(field.span))?;
            let start = self.slots.len();
            self.lay_out(&kind, name);
            let slots = self.slots.split_off(start);
            if self.given_values.len().saturating_add(slots.len()) > MAX_SLOTS {
                return Err(Error::at(
                    field.line,
                    format!("given constants may hold at most {MAX_SLOTS} values"),
                )
                .spanned(field.span));
            }
            let want = Ty::of_kind(&kind);
            self.constant_only = true;
            self.constants = "a given value must be a constant";
            let compiled = self.expr_as(&value.expr, Some(&want), value.line);
            self.constant_only = false;
            self.constants = "initial values must be constants";
            let (ir, ty) = compiled.map_err(|e| e.within(value.span))?;
            if !assignable(&ty, &kind) {
                return Err(Error::at(
                    value.line,
                    format!(
                        "{name} is {}, but it is given {}",
                        self.describe_kind(&kind),
                        self.describe_ty(&ty)
                    ),
                )
                .coded(Code::TypeMismatch)
                .spanned(value.span));
            }
            let mut locals = vec![0; self.locals.max(1)];
            let offset = self.given_values.len();
            for (part, slot) in canonical(coerce(parts(ir), &ty, &want), &kind)
                .iter()
                .zip(&slots)
            {
                let raw = eval(part, &[], &mut locals).map_err(|fault| {
                    Error::at(
                        value.line,
                        format!("the value given for {name} faults: {fault}"),
                    )
                    .coded(Code::GivenValue)
                    .spanned(value.span)
                })?;
                if slot.domain.position(raw).is_none() {
                    return Err(Error::at(
                        value.line,
                        format!(
                            "{} is given {}, but it must be {}",
                            slot.label,
                            self.raw_value(&slot.domain, raw),
                            self.describe(&slot.domain)
                        ),
                    )
                    .coded(Code::GivenValue)
                    .spanned(value.span));
                }
                self.given_values.push(raw);
            }
            self.givens.insert(name.clone(), (kind, offset));
        }
        Ok(())
    }

    pub(super) fn initial_state(&mut self) -> Result<Box<[i64]>> {
        let spec = self.spec;
        self.constant_only = true;
        let mut assignments = Vec::new();
        for assignment in &spec.initially {
            assignments.extend(self.assignment(assignment)?);
        }
        self.constant_only = false;
        check_duplicate_targets(&assignments)?;
        let mut locals = vec![0; self.locals.max(1)];
        let writes = collect_writes(&assignments, &[], &mut locals, &self.slots)
            .map_err(|fault| Error::at(fault.line, fault.message))?;
        let mut state: Vec<Option<i64>> = vec![None; self.slots.len()];
        for write in writes {
            let Some(slot) = self.slots.get(write.slot) else {
                continue;
            };
            if slot.domain.position(write.raw).is_none() {
                return Err(Error::at(
                    write.line,
                    format!(
                        "the initial value of {} is {}, but it must be {}",
                        slot.label,
                        self.raw_value(&slot.domain, write.raw),
                        self.describe(&slot.domain)
                    ),
                ));
            }
            if let Some(cell) = state.get_mut(write.slot) {
                *cell = Some(write.raw);
            }
        }
        let mut initial = Vec::with_capacity(state.len());
        for (cell, slot) in state.iter().zip(&self.slots) {
            initial.push(cell.ok_or_else(|| {
                Error::new(format!(
                    "{} has no initial value; give its field an initializer",
                    slot.label
                ))
            })?);
        }
        Ok(initial.into_boxed_slice())
    }
}

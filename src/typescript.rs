//! TypeScript declarations for the finite values crossing an adapter boundary.
use crate::Json;
use crate::model::{Domain, FieldType, Model};
use std::fmt::Write as _;

fn quoted(name: &str) -> String {
    Json::str(name).to_compact()
}

fn scalar(model: &Model, domain: &Domain) -> String {
    match domain {
        Domain::Integer { .. } => "number".into(),
        Domain::Boolean => "boolean".into(),
        Domain::Enum(ids) => ids
            .iter()
            .map(|id| quoted(model.symbol(i64::from(*id))))
            .collect::<Vec<_>>()
            .join(" | "),
    }
}

/// The type of `kind` as the plan writes it: records and maps as objects,
/// an absent optional as `null`, lists and sets as arrays (a set may also be
/// a native `Set`), and a variant case by name, or as an object whose one key
/// is the case when it has members.
fn field(model: &Model, kind: &FieldType) -> String {
    match kind {
        FieldType::Scalar(domain) => scalar(model, domain),
        FieldType::Map { keys, value, .. } => {
            let names = keys
                .raws()
                .into_iter()
                .map(|key| quoted(&model.value(keys, key).to_string()))
                .collect::<Vec<_>>()
                .join(" | ");
            format!("Record<{names}, {}>", field(model, value))
        }
        FieldType::Record(members) => members_of(model, members),
        FieldType::Optional(value) => format!("({}) | null", field(model, value)),
        FieldType::Set { elements, .. } => {
            let element = scalar(model, elements);
            format!("ReadonlyArray<{element}> | ReadonlySet<{element}>")
        }
        FieldType::List { element, .. } => format!("ReadonlyArray<{}>", field(model, element)),
        FieldType::Variant { cases, .. } => cases
            .iter()
            .map(|(name, members)| {
                if members.is_empty() {
                    quoted(name)
                } else {
                    format!("{{ {}: {} }}", quoted(name), members_of(model, members))
                }
            })
            .collect::<Vec<_>>()
            .join(" | "),
    }
}

fn members_of(model: &Model, members: &[(String, FieldType)]) -> String {
    let members = members
        .iter()
        .map(|(name, kind)| format!("{}: {}", quoted(name), field(model, kind)))
        .collect::<Vec<_>>()
        .join("; ");
    format!("{{ {members} }}")
}

pub(crate) fn declarations(model: &Model) -> String {
    let mut out =
        String::from("import type { Awaitable } from \"zin-verify\";\n\nexport type State = {\n");
    for item in &model.fields {
        let _ = writeln!(
            out,
            "  {}: {};",
            quoted(&item.name),
            field(model, &item.kind)
        );
    }
    out.push_str("};\n\nexport type Actions = {\n");
    for action in &model.actions {
        let params = action
            .params
            .iter()
            .map(|p| format!("{}: {}", quoted(&p.name), scalar(model, &p.domain)))
            .collect::<Vec<_>>()
            .join("; ");
        let params = if params.is_empty() {
            "{}".to_string()
        } else {
            format!("{{ {params} }}")
        };
        let _ = writeln!(
            out,
            "  {}: (args: {params}) => Awaitable<unknown>;",
            quoted(&action.name)
        );
    }
    out.push_str("};\n\nexport type Adapter = { actions: Actions; observe: () => Awaitable<Partial<State>> };\n");
    out
}

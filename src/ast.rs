use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

pub const DEFAULT_STATE_LIMIT: usize = 1_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub name: String,
    /// The named components a system was built from; empty for one system.
    pub components: Vec<String>,
    pub state_limit: usize,
    pub fingerprint: String,
    /// Included files by path relative to the entry file, with their fingerprints.
    pub sources: BTreeMap<String, String>,
    pub(crate) source_map: Option<std::sync::Arc<crate::source::SourceMap>>,
    pub(crate) component_specs: std::sync::Arc<[Spec]>,
    /// Whole-system call names mapped to this projection’s local actions.
    pub(crate) local_actions: BTreeMap<String, String>,
    pub definitions: BTreeMap<String, Condition>,
    pub types: Vec<TypeDecl>,
    pub state: Vec<Field>,
    pub initially: Vec<Assignment>,
    pub properties: Vec<Property>,
    pub terminal: Option<Condition>,
    pub actions: Vec<Action>,
    pub scenarios: Vec<Scenario>,
}

impl Spec {
    #[must_use]
    pub fn empty() -> Self {
        Self {
            name: String::new(),
            components: Vec::new(),
            state_limit: DEFAULT_STATE_LIMIT,
            fingerprint: String::new(),
            sources: BTreeMap::new(),
            source_map: None,
            component_specs: std::sync::Arc::new([]),
            local_actions: BTreeMap::new(),
            definitions: BTreeMap::new(),
            types: Vec::new(),
            state: Vec::new(),
            initially: Vec::new(),
            properties: Vec::new(),
            terminal: None,
            actions: Vec::new(),
            scenarios: Vec::new(),
        }
    }

    /// The file, file line and columns of a span this specification's parser recorded.
    #[must_use]
    pub fn source_span(&self, span: Span) -> Option<crate::SourceSpan> {
        self.source_map.as_ref()?.resolve(span)
    }

    /// The statement on line `line` of the parsed text, resolved to its file.
    pub(crate) fn statement_span(&self, line: usize) -> Option<crate::SourceSpan> {
        self.source_map.as_ref()?.statement(line)
    }

    pub(crate) fn locate(&self, error: crate::Error) -> crate::Error {
        match &self.source_map {
            Some(map) => map.locate(error),
            None => error,
        }
    }
}

/// A range of specification text on one line, recorded by the parser.
///
/// Columns count Unicode scalar values from one and `end_column` is
/// exclusive. `line` numbers the text given to [`crate::parse`]; for a
/// specification loaded with [`crate::parse_file`] it numbers the combined
/// text, which [`Spec::source_span`] resolves to a file and file line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Span {
    pub line: usize,
    pub column: usize,
    pub end_column: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeDecl {
    pub name: String,
    pub kind: TypeExpr,
    /// Declared `interchangeable`: the specification never tells its values apart.
    pub interchangeable: bool,
    pub line: usize,
    /// The declared name.
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub kind: TypeExpr,
    pub line: usize,
    /// The declared name.
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeExpr {
    Integer {
        min: i64,
        max: i64,
    },
    Enum {
        values: Vec<String>,
    },
    Boolean,
    Named(String),
    Map {
        key: String,
        value: Box<TypeExpr>,
    },
    /// `record(name: <type>, ...)`: named members, in order.
    Record(Vec<Field>),
    /// `<type> or nothing`: a value of the type, or no value.
    Optional(Box<TypeExpr>),
    /// `set of <type>`: any selection of the named finite type's values.
    Set(String),
    /// `list of at most <capacity> <type>`: values in order, up to a bound.
    List {
        capacity: usize,
        element: Box<TypeExpr>,
    },
    /// `one of idle, running(attempts: <type>), ...`: an enumeration
    /// whose values may carry members. Each case has its members, possibly none.
    Variant(Vec<(String, Vec<Field>)>),
}

impl fmt::Display for TypeExpr {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Integer { min, max } => write!(formatter, "{min}..{max}"),
            Self::Enum { values } => write!(formatter, "one of {}", values.join(", ")),
            Self::Boolean => formatter.write_str("boolean"),
            Self::Named(name) => formatter.write_str(name),
            Self::Map { key, value } => write!(formatter, "map from {key} to {value}"),
            Self::Record(members) => {
                let members = members
                    .iter()
                    .map(|member| format!("{}: {}", member.name, member.kind))
                    .collect::<Vec<_>>()
                    .join(", ");
                write!(formatter, "record({members})")
            }
            Self::Optional(value) => write!(formatter, "{value} or nothing"),
            Self::Set(element) => write!(formatter, "set of {element}"),
            Self::List { capacity, element } => {
                write!(formatter, "list of at most {capacity} {element}")
            }
            Self::Variant(cases) => {
                let cases = cases
                    .iter()
                    .map(|(name, members)| {
                        if members.is_empty() {
                            name.clone()
                        } else {
                            let members = members
                                .iter()
                                .map(|member| format!("{}: {}", member.name, member.kind))
                                .collect::<Vec<_>>()
                                .join(", ");
                            format!("{name}({members})")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                write!(formatter, "one of {cases}")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Condition {
    pub expr: Expr,
    pub source: String,
    pub line: usize,
    /// The condition's text.
    pub span: Span,
    /// The action parameters this clause may read. `None` means all of them.
    /// A shared action carries each component's clauses with that component's
    /// own parameters, so another component's parameter never shadows a name.
    pub params: Option<Arc<[String]>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropertyKind {
    Always,
    Never,
    Sometimes,
    Eventually,
    LeadsTo,
    AlwaysPossible,
}

impl PropertyKind {
    #[must_use]
    pub fn keyword(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::Never => "never",
            Self::Sometimes => "can reach",
            Self::Eventually => "must reach",
            Self::LeadsTo => "whenever",
            Self::AlwaysPossible => "from any state can reach",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    pub kind: PropertyKind,
    pub premise: Option<Condition>,
    pub condition: Condition,
    pub line: usize,
}

impl Property {
    #[must_use]
    pub fn display(&self) -> String {
        match &self.premise {
            Some(premise) => format!(
                "whenever {} must reach {}",
                premise.source, self.condition.source
            ),
            None => format!("{} {}", self.kind.keyword(), self.condition.source),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
    /// What is assigned: a state field, or a path into one built from map
    /// keys (`at of w`, `m[a][b]`), members (`status of order`) and
    /// `of every <type>` ([`Expr::Every`] as a key).
    pub place: Expr,
    pub value: Expr,
    pub source: String,
    pub line: usize,
    /// The first name of the assigned path.
    pub target: Span,
    /// The action parameters this clause may read. `None` means all of them.
    pub params: Option<Arc<[String]>>,
}

/// What the environment promises about an action's calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Fairness {
    /// No promise: a call may be ignored forever.
    #[default]
    Unfair,
    /// `fair`: a call that stays enabled is eventually taken.
    Weak,
    /// `strongly fair`: a call that is enabled again and again is eventually taken.
    Strong,
}

impl Fairness {
    #[must_use]
    pub fn keyword(self) -> &'static str {
        match self {
            Self::Unfair => "",
            Self::Weak => "fair",
            Self::Strong => "strongly fair",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub name: String,
    pub fairness: Fairness,
    pub params: Vec<Field>,
    pub requires: Vec<Condition>,
    pub assignments: Vec<Assignment>,
    pub line: usize,
    /// The action's name.
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scenario {
    pub name: String,
    pub steps: Vec<ScenarioStep>,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScenarioStep {
    Call(ActionCall),
    Reject(ActionCall),
    Expect(Condition),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionCall {
    pub name: String,
    pub arguments: CallArguments,
    pub line: usize,
    /// The called action's name.
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallArguments {
    Positional(Vec<Value>),
    Named(BTreeMap<String, Value>),
}

#[must_use]
pub fn display_call(name: &str, arguments: &[Value]) -> String {
    if arguments.is_empty() {
        return name.to_string();
    }
    let arguments = arguments
        .iter()
        .map(Value::source)
        .collect::<Vec<_>>()
        .join(", ");
    format!("{name}({arguments})")
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Value {
    Integer(i64),
    Symbol(String),
    Boolean(bool),
    Map(BTreeMap<String, Value>),
    /// The value of an optional that holds none.
    Nothing,
    /// The items of a list in order, or the members of a set in the order
    /// their type declares them.
    List(Vec<Value>),
    /// A value of an enumeration case that carries members.
    Tagged {
        tag: String,
        members: BTreeMap<String, Value>,
    },
}

impl Value {
    #[must_use]
    pub fn source(&self) -> String {
        match self {
            Self::Symbol(value) if is_bare_symbol(value) => value.clone(),
            Self::Symbol(value) => format!(
                "\"{}\"",
                value
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('\n', "\\n")
                    .replace('\r', "\\r")
                    .replace('\t', "\\t")
            ),
            Self::Map(entries) => {
                let entries = entries
                    .iter()
                    .map(|(key, value)| format!("{key}: {}", value.source()))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{{{entries}}}")
            }
            Self::List(items) => format!(
                "[{}]",
                items
                    .iter()
                    .map(Value::source)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::Tagged { tag, members } => {
                let values = members
                    .iter()
                    .map(|(k, v)| format!("{k}: {}", v.source()))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{}({values})", Self::Symbol(tag.clone()).source())
            }
            Self::Integer(_) | Self::Boolean(_) | Self::Nothing => self.to_string(),
        }
    }
}

fn is_bare_symbol(value: &str) -> bool {
    !is_reserved_word(value)
        && value
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}

#[must_use]
pub fn is_reserved_word(name: &str) -> bool {
    matches!(
        name,
        "true"
            | "false"
            | "not"
            | "and"
            | "or"
            | "implies"
            | "is"
            | "equals"
            | "plus"
            | "minus"
            | "times"
            | "divided"
            | "of"
            | "in"
            | "if"
            | "then"
            | "else"
            | "every"
            | "some"
            | "satisfies"
            | "where"
            | "eventually"
            | "nothing"
    )
}

impl fmt::Display for Value {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Integer(value) => write!(formatter, "{value}"),
            Self::Symbol(value) => formatter.write_str(value),
            Self::Boolean(value) => write!(formatter, "{value}"),
            Self::Map(_) => formatter.write_str(&self.source()),
            Self::Nothing => formatter.write_str("nothing"),
            Self::List(_) | Self::Tagged { .. } => formatter.write_str(&self.source()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Set,
    List,
    Scalar,
    Variant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Member {
        base: Box<Expr>,
        name: String,
        span: Span,
        method: bool,
    },
    Checked {
        shape: Shape,
        value: Box<Expr>,
    },
    Map {
        entries: Vec<(String, Expr)>,
        default: Option<Box<Expr>>,
    },
    Literal(Value),
    Name {
        name: String,
        span: Span,
    },
    /// `base[key]` where `base` is itself an entry or member: `m[a][b]`.
    Subscript {
        base: Box<Expr>,
        key: Box<Expr>,
    },
    /// `{name: value, ...}`: a record value.
    Record(Vec<(String, Expr)>),
    /// A case constructor, such as `running(attempt: 2)`.
    Case {
        name: String,
        members: Vec<(String, Expr)>,
        span: Span,
    },
    /// `[a, b, ...]`: the items of a list or the members of a set.
    Items(Vec<Expr>),
    /// `every <type>` as a key in an assignment target: all keys at once.
    Every(String),
    Unary {
        operator: UnaryOperator,
        value: Box<Expr>,
    },
    Binary {
        operator: BinaryOperator,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    If {
        condition: Box<Expr>,
        then: Box<Expr>,
        otherwise: Box<Expr>,
    },
    Quantified {
        quantifier: Quantifier,
        variable: String,
        domain: String,
        body: Box<Expr>,
    },
    /// `value or else default`: `value`, or `default` where reading `value`
    /// finds nothing, a case without the member, or an empty list.
    OrElse {
        value: Box<Expr>,
        default: Box<Expr>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quantifier {
    Every,
    Some,
    Count,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOperator {
    Not,
    Negate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOperator {
    Or,
    And,
    Implies,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Add,
    Subtract,
    Multiply,
    Divide,
    /// `s has x`: whether the set or list `s` holds `x`.
    Has,
    /// `s with x`: `s` and also `x`, a value or a set; for a list, `x`
    /// appended at the end.
    With,
    /// `s without x`: `s` except `x`, a value or a set; for a list, every
    /// item equal to `x` removed.
    Without,
}

impl Expr {
    /// Direct operands, in source evaluation order.
    pub(crate) fn children_mut(&mut self) -> Vec<&mut Expr> {
        match self {
            Self::Literal(_) | Self::Name { .. } | Self::Every(_) => vec![],
            Self::Member { base, .. } => vec![base],
            Self::Checked { value, .. } | Self::Unary { value, .. } => vec![value],
            Self::Subscript { base, key } => vec![base, key],
            Self::OrElse { value, default } => vec![value, default],
            Self::Binary { left, right, .. } => vec![left, right],
            Self::If {
                condition,
                then,
                otherwise,
            } => vec![condition, then, otherwise],
            Self::Quantified { body, .. } => vec![body],
            Self::Record(members) | Self::Case { members, .. } => {
                members.iter_mut().map(|(_, v)| v).collect()
            }
            Self::Items(items) => items.iter_mut().collect(),
            Self::Map { entries, default } => entries
                .iter_mut()
                .map(|(_, v)| v)
                .chain(default.as_deref_mut())
                .collect(),
        }
    }
}

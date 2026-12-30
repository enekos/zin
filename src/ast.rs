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
    /// Constants by name: `given name: Type` asks for one, `given name is
    /// value` supplies it.
    pub givens: BTreeMap<String, Given>,
    pub types: Vec<TypeDecl>,
    pub state: Vec<Field>,
    pub initially: Vec<Assignment>,
    pub properties: Vec<Property>,
    pub terminal: Option<Condition>,
    pub actions: Vec<Action>,
    pub scenarios: Vec<Scenario>,
    /// `assume <actor> eventually acts ...`: fairness promised by an actor
    /// as a whole rather than by each call.
    pub actor_fairness: Vec<ActorFairness>,
    // Retain each source promise even when composition takes their maximum.
    pub(crate) action_promises: Vec<ActionPromise>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActionPromise {
    pub name: String,
    pub kind: Fairness,
    pub line: usize,
    /// Removing an explicit receive clause restores weak broker fairness.
    pub implicit: bool,
}

/// `assume human eventually acts if it stays enabled` (weak) or
/// `... if enabled infinitely often` (strong): when the actor keeps
/// being able to take one of its calls, it takes one of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActorFairness {
    pub actor: String,
    pub fairness: Fairness,
    pub line: usize,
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
            givens: BTreeMap::new(),
            types: Vec::new(),
            state: Vec::new(),
            initially: Vec::new(),
            properties: Vec::new(),
            terminal: None,
            actions: Vec::new(),
            scenarios: Vec::new(),
            actor_fairness: Vec::new(),
            action_promises: Vec::new(),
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

/// A constant the specification is given: a name with the type it must
/// have and the value it has. The two halves may be written on one line or
/// apart, typically the type beside the rules that read it and the value
/// in a file of data.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Given {
    /// `given name: Type`.
    pub kind: Option<Field>,
    /// `given name is value`. The condition holds any expression.
    pub value: Option<Condition>,
}

impl Given {
    /// Adds the halves of `other`, a second declaration of the same name.
    ///
    /// # Errors
    ///
    /// Returns the line of `other` when both give a value, or declare
    /// types that differ. The same type may be asked for more than once.
    pub(crate) fn merge(&mut self, other: Self) -> Result<(), usize> {
        if let Some(kind) = other.kind {
            if self
                .kind
                .as_ref()
                .is_some_and(|mine| mine.kind != kind.kind)
            {
                return Err(kind.line);
            }
            self.kind.get_or_insert(kind);
        }
        if let Some(value) = other.value {
            if self.value.is_some() {
                return Err(value.line);
            }
            self.value = Some(value);
        }
        Ok(())
    }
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
    /// `<actors> alone can never cause`: whenever the condition starts to
    /// hold, someone other than the actors has acted since it last held.
    Cause,
    /// `never take <actions> when P`: no reachable state where P holds takes
    /// one of those steps.
    Take,
    /// `each step ensures P`: every step in [`Property::scope`] satisfies P,
    /// which reads the state the step leaves from through `previous`.
    Step,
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
            Self::Cause => "can never cause",
            Self::Take => "never take",
            Self::Step => "each step ensures",
        }
    }
}

/// Whose steps a property considers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum PropertyScope {
    /// Every step.
    #[default]
    All,
    /// `<actors> alone ...`: the steps of these actors' actions.
    Actors(Vec<String>),
    /// `never take <actions>` and `each step of <actions>`: the steps of
    /// these actions.
    Only(Vec<String>),
    /// `each step except <actions>`: the steps of every other action.
    Except(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    pub kind: PropertyKind,
    pub premise: Option<Condition>,
    pub condition: Condition,
    pub line: usize,
    /// Whose steps the property considers.
    pub scope: PropertyScope,
    /// `known violation:`: the property is expected to fail. The check
    /// reports how it fails, and fails itself once the property holds.
    pub known: bool,
}

impl Property {
    pub(crate) fn new(
        kind: PropertyKind,
        scope: PropertyScope,
        condition: Condition,
        line: usize,
    ) -> Self {
        Self {
            kind,
            premise: None,
            condition,
            line,
            scope,
            known: false,
        }
    }

    #[must_use]
    pub fn display(&self) -> String {
        let text = self.claim();
        if self.known {
            format!("known violation: {text}")
        } else {
            text
        }
    }

    fn claim(&self) -> String {
        if let Some(premise) = &self.premise {
            return format!(
                "whenever {} must reach {}",
                premise.source, self.condition.source
            );
        }
        let condition = self.condition.source.as_str();
        let keyword = self.kind.keyword();
        match (self.kind, &self.scope) {
            (PropertyKind::Step, PropertyScope::Only(actions)) => {
                format!("each step of {} ensures {condition}", actions.join(", "))
            }
            (PropertyKind::Step, PropertyScope::Except(actions)) => {
                format!(
                    "each step except {} ensures {condition}",
                    actions.join(", ")
                )
            }
            (PropertyKind::AlwaysPossible, PropertyScope::Actors(actors)) => {
                let actors = actors.join(" and ");
                format!("from any state {actors} alone can reach {condition}")
            }
            (_, PropertyScope::Actors(actors)) => {
                format!("{} alone {keyword} {condition}", actors.join(" and "))
            }
            (_, PropertyScope::Only(actions)) => {
                let subject = format!("{keyword} {}", actions.join(", "));
                if condition.is_empty() {
                    subject
                } else {
                    format!("{subject} when {condition}")
                }
            }
            (_, PropertyScope::All | PropertyScope::Except(_)) => format!("{keyword} {condition}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
    /// What is assigned: a state field, or a path into one built from map
    /// keys (`m[a][b]`), members (`order.status`) and `[each]`
    /// ([`Expr::Each`] as a key).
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
    /// `if it stays enabled`: a call that stays enabled is eventually taken.
    Weak,
    /// `if enabled infinitely often`: a call that is enabled again and again
    /// is eventually taken.
    Strong,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub name: String,
    /// Who takes the action, from `by <actor>`: an agent, a human, an
    /// operator. `None` when the specification does not say.
    pub actor: Option<String>,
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
            | "in"
            | "matches"
            | "if"
            | "then"
            | "else"
            | "every"
            | "some"
            | "each"
            | "satisfies"
            | "where"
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

/// A built-in operation on a set or a list, written `base.name(...)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// `c.size()`: how many members or items `c` holds.
    Size,
    /// `l.first()`: the first item of a list.
    First,
    /// `l.last()`: the last item of a list.
    Last,
    /// `l.rest()`: a list without its first item.
    Rest,
    /// `s.add(x)`: the set `s` and also the value `x`.
    Add,
    /// `s.remove(x)`: the set `s` except the value `x`; on a list, the list
    /// without the first item equal to `x`.
    Remove,
    /// `s.union(t)`: every member of either set.
    Union,
    /// `s.difference(t)`: the members of `s` that `t` does not hold.
    Difference,
    /// `l.append(x)`: the list `l` with `x` at the end.
    Append,
    /// `l.remove_all(x)`: the list `l` without the items equal to `x`.
    RemoveAll,
}

impl Method {
    pub(crate) const ALL: [Self; 10] = [
        Self::Size,
        Self::First,
        Self::Last,
        Self::Rest,
        Self::Add,
        Self::Remove,
        Self::Union,
        Self::Difference,
        Self::Append,
        Self::RemoveAll,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Size => "size",
            Self::First => "first",
            Self::Last => "last",
            Self::Rest => "rest",
            Self::Add => "add",
            Self::Remove => "remove",
            Self::Union => "union",
            Self::Difference => "difference",
            Self::Append => "append",
            Self::RemoveAll => "remove_all",
        }
    }

    pub(crate) fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|method| method.name() == name)
    }

    /// Whether the method is written with one argument rather than none.
    #[must_use]
    pub fn takes_argument(self) -> bool {
        !matches!(self, Self::Size | Self::First | Self::Last | Self::Rest)
    }

    /// Whether a set (`on_sets`) or else a list has the method.
    pub(crate) fn applies_to(self, on_sets: bool) -> bool {
        match self {
            Self::Size | Self::Remove => true,
            Self::Add | Self::Union | Self::Difference => on_sets,
            Self::First | Self::Last | Self::Rest | Self::Append | Self::RemoveAll => !on_sets,
        }
    }

    /// The method as a call is written, such as `add(x)` or `size()`.
    pub(crate) fn usage(self) -> String {
        let argument = if self.takes_argument() { "x" } else { "" };
        format!("{}({argument})", self.name())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    /// `base.name`: a member of a record or of a case.
    Member {
        base: Box<Expr>,
        name: String,
        span: Span,
    },
    /// `base.method()` or `base.method(argument)`. The parser gives a method
    /// an argument exactly when [`Method::takes_argument`].
    Call {
        base: Box<Expr>,
        method: Method,
        argument: Option<Box<Expr>>,
        /// The method name.
        span: Span,
    },
    /// `item in collection`: whether the set or list holds `item`.
    In {
        item: Box<Expr>,
        collection: Box<Expr>,
    },
    /// `value matches case`: whether `value` is in `case`, whatever members
    /// the case carries.
    Matches {
        value: Box<Expr>,
        case: String,
        /// The case name.
        span: Span,
    },
    /// `map {key: value, each: default}`.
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
    /// `set {a, b, ...}`.
    Set(Vec<Expr>),
    /// `[a, b, ...]`.
    List(Vec<Expr>),
    /// `each` as a key in an assignment target: all keys at once.
    Each,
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
    /// `previous value`: `value` in the state a step leaves from. Only
    /// `each step ensures` reads two states.
    Previous {
        value: Box<Expr>,
        /// The word `previous`.
        span: Span,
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
}

impl Expr {
    /// Direct operands, in source evaluation order.
    pub(crate) fn children_mut(&mut self) -> Vec<&mut Expr> {
        match self {
            Self::Literal(_) | Self::Name { .. } | Self::Each => vec![],
            Self::Member { base, .. } => vec![base],
            Self::Call { base, argument, .. } => std::iter::once(&mut **base)
                .chain(argument.as_deref_mut())
                .collect(),
            Self::In { item, collection } => vec![item, collection],
            Self::Matches { value, .. }
            | Self::Unary { value, .. }
            | Self::Previous { value, .. } => vec![value],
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
            Self::Set(items) | Self::List(items) => items.iter_mut().collect(),
            Self::Map { entries, default } => entries
                .iter_mut()
                .map(|(_, v)| v)
                .chain(default.as_deref_mut())
                .collect(),
        }
    }
}

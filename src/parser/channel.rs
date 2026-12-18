//! Channels: a bounded mailbox whose delivery guarantee the checker plays out.
//!
//! A `channel` becomes a list field, each `send` an append, and its `receive`
//! handler one ordinary action per way a broker can hand over a message:
//! `deliver_<channel>` always, `redeliver_<channel>` when a message can come
//! again after it was handled, and `lose_<channel>` when it can vanish.
use super::{Line, Tokens, after_keyword, parse_expression};
use crate::ast::{
    Action, Assignment, BinaryOperator, Condition, Expr, Fairness, Field, Method, Span, Spec,
    TypeExpr, Value,
};
use crate::{Error, Result};
use std::collections::BTreeMap;

/// Starts the source text of each guard and assignment a channel adds, so
/// that tools which edit what the author wrote, such as the audit, skip them.
pub(crate) const GENERATED: &str = "(channel) ";

/// What the broker promises about each message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Delivery {
    /// Handled once; the acknowledgement and the work happen together.
    Exactly,
    /// Handled one or more times: an acknowledgement can be lost.
    AtLeast,
    /// Handled once or never: a message can be lost before its handler runs.
    AtMost,
}

#[derive(Debug)]
struct Channel {
    name: String,
    span: Span,
    line: usize,
    element: TypeExpr,
    capacity: Option<usize>,
    delivery: Option<Delivery>,
    ordered: Option<bool>,
}

/// A `receive <message> from <channel>` handler, parsed as a placeholder
/// action at `action` until the channel is known.
#[derive(Debug)]
struct Handler {
    channel: String,
    message: String,
    message_span: Span,
    line: usize,
}

#[derive(Debug)]
struct Send {
    channel: String,
    value: Expr,
    line: usize,
}

/// The channels of one specification, collected while its lines are read.
#[derive(Debug, Default)]
pub(super) struct Channels {
    channels: Vec<Channel>,
    handlers: BTreeMap<usize, Handler>,
    sends: BTreeMap<usize, Vec<Send>>,
}

impl Channels {
    /// `channel <name> of <type>`: returns the channel's index for its
    /// option lines.
    pub(super) fn declare(&mut self, line: &Line, rest: &str) -> Result<usize> {
        let mut tokens = Tokens::new(rest, line.at(rest))?;
        let (name, span) = tokens.take_name()?;
        tokens.expect_word("of")?;
        let element = tokens.take_type(&name, false)?;
        tokens.finish()?;
        if self.channels.iter().any(|channel| channel.name == name) {
            return Err(Error::at(line.number, format!("duplicate channel {name}")).spanned(span));
        }
        self.channels.push(Channel {
            name,
            span,
            line: line.number,
            element,
            capacity: None,
            delivery: None,
            ordered: None,
        });
        Ok(self.channels.len() - 1)
    }

    /// One indented line beneath `channel`.
    pub(super) fn option(&mut self, index: usize, line: &Line) -> Result<()> {
        let content = line.content.as_str();
        let duplicate = || Error::at(line.number, format!("'{content}' is given twice"));
        let channel = &mut self.channels[index];
        let words: Vec<&str> = content.split_whitespace().collect();
        match words.as_slice() {
            ["holds", "at", "most", count] => {
                if channel.capacity.is_some() {
                    return Err(duplicate());
                }
                let count = count
                    .parse::<usize>()
                    .ok()
                    .filter(|count| *count > 0)
                    .ok_or_else(|| {
                        Error::at(
                            line.number,
                            "a channel holds at most a positive number of messages",
                        )
                    })?;
                channel.capacity = Some(count);
            }
            ["delivers", "each", "message", rest @ ..] => {
                if channel.delivery.is_some() {
                    return Err(duplicate());
                }
                channel.delivery = Some(match rest {
                    ["exactly", "once"] => Delivery::Exactly,
                    ["at", "least", "once"] => Delivery::AtLeast,
                    ["at", "most", "once"] => Delivery::AtMost,
                    _ => {
                        return Err(Error::at(
                            line.number,
                            "write 'delivers each message exactly once', 'at least once' or \
                             'at most once'",
                        ));
                    }
                });
            }
            ["in", "order"] | ["in", "any", "order"] => {
                if channel.ordered.is_some() {
                    return Err(duplicate());
                }
                channel.ordered = Some(words.len() == 2);
            }
            _ => {
                return Err(Error::at(
                    line.number,
                    format!(
                        "unknown channel option: {content}; write 'holds at most <n>', \
                         'delivers each message ...', 'in order' or 'in any order'"
                    ),
                ));
            }
        }
        Ok(())
    }

    /// `receive <message> from <channel>`: a placeholder action whose body the
    /// caller parses as any other.
    pub(super) fn receive(&mut self, line: &Line, rest: &str, index: usize) -> Result<Action> {
        let mut tokens = Tokens::new(rest, line.at(rest))?;
        let (message, message_span) = tokens.take_name()?;
        tokens.expect_word("from")?;
        let (channel, span) = tokens.take_name()?;
        tokens.finish()?;
        if self
            .handlers
            .values()
            .any(|handler| handler.channel == channel)
        {
            return Err(Error::at(
                line.number,
                format!("{channel} already has a receive handler"),
            )
            .spanned(span));
        }
        self.handlers.insert(
            index,
            Handler {
                channel,
                message,
                message_span,
                line: line.number,
            },
        );
        Ok(Action {
            name: format!("receive from {}", self.handlers[&index].channel),
            actor: None,
            fairness: Fairness::Unfair,
            params: Vec::new(),
            requires: Vec::new(),
            assignments: Vec::new(),
            line: line.number,
            span,
        })
    }

    /// `send <message> to <channel>` in the body of the action at `action`,
    /// or `None` when the line is something else.
    pub(super) fn send(&mut self, action: usize, line: &Line) -> Result<Option<()>> {
        let Some(rest) = after_keyword(&line.content, "send") else {
            return Ok(None);
        };
        if ["becomes", "goes"]
            .iter()
            .any(|word| after_keyword(rest, word).is_some())
        {
            return Ok(None);
        }
        let Some((value, channel)) = last_split(rest) else {
            return Err(Error::at(
                line.number,
                "expected send <message> to <channel>",
            ));
        };
        let mut names = Tokens::new(channel, line.at(channel))?;
        let (channel, _) = names.take_name()?;
        names.finish()?;
        let mut tokens = Tokens::new(value, line.at(value))?;
        let value = parse_expression(&mut tokens)?;
        tokens.finish()?;
        self.sends.entry(action).or_default().push(Send {
            channel,
            value,
            line: line.number,
        });
        Ok(Some(()))
    }

    /// Turns the channels into state and their handlers into actions.
    pub(super) fn apply(self, spec: &mut Spec) -> Result<()> {
        if self.channels.is_empty() {
            if let Some(handler) = self.handlers.values().next() {
                return Err(unknown(&handler.channel, handler.line));
            }
            if let Some(send) = self.sends.values().flatten().next() {
                return Err(unknown(&send.channel, send.line));
            }
            return Ok(());
        }
        let mut channels = BTreeMap::new();
        for channel in self.channels {
            let capacity = channel.capacity.ok_or_else(|| {
                Error::at(
                    channel.line,
                    format!("channel {} needs 'holds at most <n>'", channel.name),
                )
            })?;
            let delivery = channel.delivery.ok_or_else(|| {
                Error::at(
                    channel.line,
                    format!(
                        "channel {} needs 'delivers each message exactly once', 'at least once' \
                         or 'at most once'",
                        channel.name
                    ),
                )
            })?;
            if spec.state.iter().any(|field| field.name == channel.name) {
                return Err(Error::at(
                    channel.line,
                    format!("channel {} has the name of a state field", channel.name),
                )
                .spanned(channel.span));
            }
            if !self
                .handlers
                .values()
                .any(|handler| handler.channel == channel.name)
            {
                return Err(Error::at(
                    channel.line,
                    format!(
                        "channel {} needs a 'receive <message> from {0}' handler",
                        channel.name
                    ),
                ));
            }
            let field = Field {
                name: channel.name.clone(),
                kind: TypeExpr::List {
                    capacity,
                    element: Box::new(channel.element.clone()),
                },
                line: channel.line,
                span: channel.span,
            };
            spec.initially.push(Assignment {
                place: name(&channel.name, channel.span),
                value: Expr::List(Vec::new()),
                source: format!("{GENERATED}{} initially []", channel.name),
                line: channel.line,
                target: channel.span,
                params: None,
            });
            spec.state.push(field);
            channels.insert(
                channel.name.clone(),
                Resolved {
                    channel,
                    capacity,
                    delivery,
                },
            );
        }
        for (send, line) in self.sends.values().flatten().map(|send| (send, send.line)) {
            if !channels.contains_key(&send.channel) {
                return Err(unknown(&send.channel, line));
            }
        }
        let mut sends = self.sends;
        let mut actions = Vec::with_capacity(spec.actions.len());
        for (index, mut action) in std::mem::take(&mut spec.actions).into_iter().enumerate() {
            let sent = sends.remove(&index).unwrap_or_default();
            for assignment in &action.assignments {
                if let Some(channel) = root(&assignment.place).filter(|n| channels.contains_key(*n))
                {
                    return Err(Error::at(
                        assignment.line,
                        format!("{channel} is a channel: change it with send and receive"),
                    ));
                }
            }
            let Some(handler) = self.handlers.get(&index) else {
                add_sends(&mut action, &sent, &channels, None)?;
                actions.push(action);
                continue;
            };
            let resolved = channels
                .get(&handler.channel)
                .ok_or_else(|| unknown(&handler.channel, handler.line))?;
            spec.action_promises.push(crate::ast::ActionPromise {
                name: format!("deliver_{}", handler.channel),
                kind: Fairness::Weak,
                line: handler.line,
                implicit: true,
            });
            actions.extend(handler_actions(
                action, handler, resolved, &sent, &channels,
            )?);
        }
        for action in &actions {
            if actions
                .iter()
                .filter(|other| other.name == action.name)
                .count()
                > 1
            {
                return Err(Error::at(
                    action.line,
                    format!(
                        "duplicate action {}: a channel handler generates it",
                        action.name
                    ),
                ));
            }
        }
        spec.actions = actions;
        Ok(())
    }
}

#[derive(Debug)]
struct Resolved {
    channel: Channel,
    capacity: usize,
    delivery: Delivery,
}

impl Resolved {
    fn ordered(&self) -> bool {
        self.channel.ordered == Some(true)
    }
}

fn unknown(channel: &str, line: usize) -> Error {
    Error::at(line, format!("{channel} is not a channel"))
}

/// `<value> to <channel>`: the value and the last word, which `to` precedes.
fn last_split(source: &str) -> Option<(&str, &str)> {
    let (before, channel) = source.trim_end().rsplit_once(char::is_whitespace)?;
    let value = before.trim_end().strip_suffix("to")?;
    let bounded = value
        .chars()
        .next_back()
        .is_some_and(|last| !(last.is_ascii_alphanumeric() || last == '_'));
    bounded.then(|| (value.trim(), channel))
}

/// The field an assignment target starts from.
fn root(place: &Expr) -> Option<&str> {
    match place {
        Expr::Name { name, .. } => Some(name),
        Expr::Subscript { base, .. } | Expr::Member { base, .. } => root(base),
        _ => None,
    }
}

fn name(name: &str, span: Span) -> Expr {
    Expr::Name {
        name: name.to_owned(),
        span,
    }
}

fn call(base: Expr, method: Method, argument: Option<Expr>, span: Span) -> Expr {
    Expr::Call {
        base: Box::new(base),
        method,
        argument: argument.map(Box::new),
        span,
    }
}

fn binary(operator: BinaryOperator, left: Expr, right: Expr) -> Expr {
    Expr::Binary {
        operator,
        left: Box::new(left),
        right: Box::new(right),
    }
}

fn condition(expr: Expr, source: String, line: usize, span: Span) -> Condition {
    Condition {
        expr,
        source,
        line,
        span,
        params: None,
    }
}

/// How a generated action changes the handled channel.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Take {
    /// The message leaves the channel.
    Remove,
    /// The message stays for another delivery.
    Keep,
}

/// Appends each `send` of `action` to its channel, waiting while the channel
/// is full. `taken` is the channel a message leaves in the same step.
fn add_sends(
    action: &mut Action,
    sent: &[Send],
    channels: &BTreeMap<String, Resolved>,
    taken: Option<(&str, Expr)>,
) -> Result<()> {
    let mut grouped: BTreeMap<&str, Vec<&Send>> = BTreeMap::new();
    for send in sent {
        grouped.entry(send.channel.as_str()).or_default().push(send);
    }
    if let Some((channel, _)) = &taken {
        grouped.entry(channel).or_default();
    }
    for (channel, sends) in grouped {
        let resolved = &channels[channel];
        let span = resolved.channel.span;
        let line = sends.first().map_or(action.line, |send| send.line);
        let leaving = taken.as_ref().filter(|(name, _)| *name == channel);
        let mut value = leaving.map_or_else(|| name(channel, span), |(_, base)| base.clone());
        for send in &sends {
            value = call(value, Method::Append, Some(send.value.clone()), span);
        }
        let count = sends.len();
        if count == 0 && value == name(channel, span) {
            continue;
        }
        if count > 0 {
            let room = resolved.capacity + usize::from(leaving.is_some());
            let room = i64::try_from(room).unwrap_or(i64::MAX);
            let count = i64::try_from(count).unwrap_or(i64::MAX);
            action.requires.push(condition(
                binary(
                    BinaryOperator::LessEqual,
                    binary(
                        BinaryOperator::Add,
                        call(name(channel, span), Method::Size, None, span),
                        Expr::Literal(Value::Integer(count)),
                    ),
                    Expr::Literal(Value::Integer(room)),
                ),
                format!("{GENERATED}{channel} has room for {count} more"),
                line,
                span,
            ));
        }
        action.assignments.push(Assignment {
            place: name(channel, span),
            value,
            source: format!("{GENERATED}{channel} changes"),
            line,
            target: span,
            params: None,
        });
    }
    Ok(())
}

/// The actions a `receive` handler stands for under its channel's guarantee.
fn handler_actions(
    body: Action,
    handler: &Handler,
    resolved: &Resolved,
    sent: &[Send],
    channels: &BTreeMap<String, Resolved>,
) -> Result<Vec<Action>> {
    let channel = handler.channel.as_str();
    let span = resolved.channel.span;
    let message = name(&handler.message, handler.message_span);
    let line = handler.line;
    // Partial reads are found by span: the head reads get the handler's
    // own, apart from the channel's, which every send guard uses.
    let at = handler.message_span;
    let parameter = Field {
        name: handler.message.clone(),
        kind: resolved.channel.element.clone(),
        line,
        span: handler.message_span,
    };
    let held = condition(
        Expr::In {
            item: Box::new(message.clone()),
            collection: Box::new(name(channel, span)),
        },
        format!("{GENERATED}{} in {channel}", handler.message),
        line,
        span,
    );
    let next = if resolved.ordered() {
        condition(
            binary(
                BinaryOperator::And,
                binary(
                    BinaryOperator::NotEqual,
                    name(channel, span),
                    Expr::List(Vec::new()),
                ),
                binary(
                    BinaryOperator::Equal,
                    message.clone(),
                    call(name(channel, span), Method::First, None, at),
                ),
            ),
            format!(
                "{GENERATED}{channel} is not [] and {} is {channel}.first()",
                handler.message
            ),
            line,
            span,
        )
    } else {
        held.clone()
    };
    let removed = if resolved.ordered() {
        call(name(channel, span), Method::Rest, None, at)
    } else {
        call(
            name(channel, span),
            Method::Remove,
            Some(message.clone()),
            span,
        )
    };
    let generated = |prefix: &str, take: Take, fairness: Fairness| -> Result<Action> {
        let mut action = Action {
            name: format!("{prefix}_{channel}"),
            actor: body.actor.clone(),
            fairness,
            params: vec![parameter.clone()],
            requires: std::iter::once(next.clone())
                .chain(body.requires.iter().cloned())
                .collect(),
            assignments: body.assignments.clone(),
            line,
            span: handler.message_span,
        };
        let base = match take {
            Take::Remove => removed.clone(),
            Take::Keep => name(channel, span),
        };
        add_sends(&mut action, sent, channels, Some((channel, base)))?;
        Ok(action)
    };
    let fairness = match body.fairness {
        Fairness::Unfair => Fairness::Weak,
        promised => promised,
    };
    let mut actions = vec![generated("deliver", Take::Remove, fairness)?];
    match resolved.delivery {
        Delivery::Exactly => {}
        Delivery::AtLeast => actions.push(generated("redeliver", Take::Keep, Fairness::Unfair)?),
        Delivery::AtMost => {
            let removed = call(
                name(channel, span),
                Method::Remove,
                Some(message.clone()),
                span,
            );
            actions.push(Action {
                name: format!("lose_{channel}"),
                actor: None,
                fairness: Fairness::Unfair,
                params: vec![parameter.clone()],
                requires: vec![held],
                assignments: vec![Assignment {
                    place: name(channel, span),
                    value: removed,
                    source: format!(
                        "{GENERATED}{channel} becomes {channel}.remove({})",
                        handler.message
                    ),
                    line,
                    target: span,
                    params: None,
                }],
                line,
                span: handler.message_span,
            });
        }
    }
    Ok(actions)
}

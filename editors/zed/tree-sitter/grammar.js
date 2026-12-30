/**
 * Tree-sitter grammar for the Zin 0.7 specification language, with actors,
 * actor-restricted and step properties, each-step properties, known
 * violations, actor fairness and channels.
 *
 * Zin is indentation-structured and line-oriented. This grammar is written for
 * highlighting, outlines and editing, so it parses one logical line at a time
 * and leaves block structure to indentation: every heading (`state`, `action`,
 * `component`, `scenario`, a property heading, ...) is its own statement and
 * the indented lines beneath it are statements too. Newlines end a statement
 * except inside parentheses, brackets and braces, where an expression may
 * continue on the next line.
 */

const PREC = {
  implies: 1,
  or: 2,
  and: 3,
  not: 4,
  compare: 5,
  add: 6,
  multiply: 7,
  unary: 8,
  or_else: 9,
  postfix: 10,
};

// Heading words that a spec may also use as a field name, as in `on: boolean`.
const SOFT_KEYWORDS = [
  "on",
  "state",
  "type",
  "action",
  "component",
  "system",
  "share",
  "define",
  "given",
  "include",
  "scenario",
  "explore",
  "channel",
  "receive",
  "send",
  "holds",
  "delivers",
  "previous",
  "assume",
  "expect",
];

const commaSeparated = (rule) => seq(rule, repeat(seq(",", rule)));

// A delimited, comma-separated list that tolerates a trailing comma.
const delimited = (open, rule, close) =>
  seq(open, optional(seq(commaSeparated(rule), optional(","))), close);

module.exports = grammar({
  name: "zin",

  word: ($) => $.identifier,

  // A newline is whitespace wherever a statement cannot end, which is inside
  // delimiters; elsewhere `_newline` is the statement terminator.
  extras: ($) => [/[ \t\r\n]+/, $.comment],

  conflicts: ($) => [
    [$.enum_type],
    // `agent and harness` opens an actor list or a condition; the words after
    // it decide.
    [$.name_list, $._name],
    // `send` opens a send or names a field called send.
    [$.send, $._name],
    // A field named expect may start a statement or follow an expectation.
    [$.expect, $._name],
    // `send(m)` calls an action named send; `send (m) to box` sends.
    [$.argument_list, $.parenthesized_expression],
  ],

  rules: {
    source_file: ($) =>
      seq(
        repeat(choice($._newline, seq($._statement, $._newline))),
        optional($._statement),
      ),

    _statement: ($) =>
      choice(
        $.system_declaration,
        $.include_declaration,
        $.explore_declaration,
        $.type_declaration,
        $.state_section,
        $.field_declaration,
        $.initializer,
        $.define_declaration,
        $.given_declaration,
        $.property,
        $.restricted_property,
        $.step_property,
        $.each_step_property,
        $.known_violation,
        $.whenever_property,
        $.stop_property,
        $.share_declaration,
        $.component_declaration,
        $.handler_declaration,
        $.channel_declaration,
        $.channel_option,
        $.receive_declaration,
        $.send,
        $.action_declaration,
        $.fairness,
        $.actor_fairness,
        $.guard,
        $.assignment,
        $.transition,
        $.scenario_declaration,
        $.expect_refusal,
        $.expect,
        $.expression_statement,
      ),

    // --- Top-level declarations -------------------------------------------

    system_declaration: ($) => seq("system", field("name", $.string)),

    include_declaration: ($) => seq("include", field("path", $.string)),

    explore_declaration: ($) =>
      seq("explore", "at", "most", field("states", $.number), "states"),

    type_declaration: ($) =>
      seq(
        optional("interchangeable"),
        "type",
        field("name", $.identifier),
        "is",
        field("value", choice($.record_heading, $.enum_heading, $._type)),
      ),

    // `type Order is a record`, with the fields on indented lines.
    record_heading: () => seq("a", "record"),

    // `type Job is one of`, with the cases on indented lines.
    enum_heading: () => prec(-1, seq("one", "of")),

    state_section: () => prec(1, "state"),

    // `name: Type initially value`, in a state block, a record body or a
    // payload case list.
    field_declaration: ($) =>
      seq(
        field("name", $._name),
        ":",
        field("type", $._type),
        optional(seq("initially", field("value", $._expression))),
      ),

    // An initializer on its own line beneath a long field declaration.
    initializer: ($) => seq("initially", field("value", $._expression)),

    define_declaration: ($) =>
      seq("define", field("name", $.identifier), "as", field("value", $._expression)),

    // `given name: Type`, `given name is value`, or both on one line.
    given_declaration: ($) =>
      seq(
        "given",
        field("name", $.identifier),
        choice(
          seq(":", field("type", $._type), optional(seq("is", field("value", $._expression)))),
          seq("is", field("value", $._expression)),
        ),
      ),

    // --- Properties ---------------------------------------------------------

    property: ($) =>
      seq(
        field(
          "kind",
          choice(
            "always",
            "never",
            seq("can", "reach"),
            seq("must", "reach"),
            seq("from", "any", "state", "can", "reach"),
          ),
        ),
        optional(field("condition", $._expression)),
      ),

    // `agent and harness alone can never cause P`, `human alone can reach P`,
    // `from any state operator alone can reach P`.
    restricted_property: ($) =>
      seq(
        optional(seq("from", "any", "state")),
        field("actors", $.name_list),
        "alone",
        field("kind", choice(seq("can", "reach"), seq("can", "never", "cause"))),
        optional(field("condition", $._expression)),
      ),

    // `never take run, auto_run when P`.
    step_property: ($) =>
      seq(
        "never",
        "take",
        field("actions", $.name_list),
        optional(seq("when", field("condition", $._expression))),
      ),

    // `each step ensures P`, `each step of deposit ensures P`,
    // `each step except deposit, withdraw ensures P`.
    each_step_property: ($) =>
      seq(
        "each",
        "step",
        optional(seq(choice("of", "except"), field("actions", $.name_list))),
        "ensures",
        optional(field("condition", $._expression)),
      ),

    known_violation: ($) =>
      seq(
        "known",
        "violation",
        ":",
        choice(
          $.property,
          $.restricted_property,
          $.step_property,
          $.each_step_property,
          $.whenever_property,
        ),
      ),

    name_list: ($) => prec.right(seq($.identifier, repeat(seq(choice(",", "and"), $.identifier)))),

    whenever_property: ($) =>
      seq("whenever", field("premise", $._expression)),

    stop_property: ($) =>
      seq("may", "stop", "only", "when", field("condition", $._expression)),

    // --- Composition --------------------------------------------------------

    share_declaration: ($) =>
      seq(
        "share",
        field("name", $.identifier),
        optional(field("parameters", $.parameter_list)),
        optional($.actor),
        "between",
        field("participant", $.identifier),
        repeat(seq(choice(",", "and"), field("participant", $.identifier))),
      ),

    component_declaration: ($) => seq("component", field("name", $.identifier)),

    handler_declaration: ($) =>
      seq(
        "on",
        field("name", $.identifier),
        optional(field("parameters", $.handler_parameters)),
      ),

    handler_parameters: ($) => delimited("(", $.identifier, ")"),

    // --- Channels -----------------------------------------------------------

    channel_declaration: ($) =>
      seq("channel", field("name", $.identifier), "of", field("type", $._type)),

    channel_option: ($) =>
      choice(
        seq("holds", "at", "most", field("capacity", $.number)),
        seq(
          "delivers",
          "each",
          "message",
          choice(seq("exactly", "once"), seq("at", choice("least", "most"), "once")),
        ),
        seq("in", optional("any"), "order"),
      ),

    receive_declaration: ($) =>
      seq(
        "receive",
        field("message", $.identifier),
        "from",
        field("channel", $.identifier),
      ),

    send: ($) =>
      seq("send", field("message", $._expression), "to", field("channel", $.identifier)),

    // --- Actions ------------------------------------------------------------

    action_declaration: ($) =>
      seq(
        "action",
        field("name", $.identifier),
        optional(field("parameters", $.parameter_list)),
        optional($.actor),
      ),

    // `by agent`: who takes the action.
    actor: ($) => seq("by", field("name", $.identifier)),

    parameter_list: ($) => delimited("(", $.parameter, ")"),

    parameter: ($) =>
      seq(field("name", $._name), ":", field("type", $._type)),

    fairness: () =>
      seq(
        "assume",
        "each",
        "call",
        "eventually",
        "runs",
        "if",
        choice(
          seq("it", "stays", "enabled"),
          seq("enabled", "infinitely", "often"),
        ),
      ),

    // `assume human eventually acts if it stays enabled`: the per-call
    // promise, made by an actor as a whole.
    actor_fairness: ($) =>
      seq(
        "assume",
        field("actor", $.identifier),
        "eventually",
        "acts",
        "if",
        choice(seq("it", "stays", "enabled"), seq("enabled", "infinitely", "often")),
      ),

    guard: ($) => seq("only", "when", field("condition", $._expression)),

    assignment: ($) =>
      seq(field("target", $._expression), "becomes", field("value", $._expression)),

    transition: ($) =>
      seq(
        field("target", $._expression),
        "goes",
        "from",
        field("from", $._expression),
        "to",
        field("to", $._expression),
      ),

    // --- Scenarios ----------------------------------------------------------

    scenario_declaration: ($) => seq("scenario", field("name", $.string)),

    expect_refusal: ($) =>
      seq("expect", "refusal", "of", field("call", $._expression)),

    expect: ($) => seq("expect", field("condition", $._expression)),

    // A scenario call, a payload case, or a bare condition beneath a heading.
    expression_statement: ($) => $._expression,

    // --- Types --------------------------------------------------------------

    _type: ($) =>
      choice(
        $.range_type,
        $.boolean_type,
        $.enum_type,
        $.map_type,
        $.set_type,
        $.list_type,
        $.record_type,
        $.optional_type,
        $.named_type,
      ),

    range_type: ($) =>
      seq(field("minimum", $._signed_number), "..", field("maximum", $._signed_number)),

    _signed_number: ($) => choice($.number, $.negative_number),

    negative_number: ($) => seq("-", $.number),

    boolean_type: () => "boolean",

    enum_type: ($) =>
      seq("one", "of", $.enum_value, repeat(seq(",", $.enum_value))),

    enum_value: ($) =>
      choice(
        $.identifier,
        $.string,
        seq(field("case", $.identifier), field("payload", $.parameter_list)),
      ),

    map_type: ($) =>
      prec.right(seq("map", "from", field("key", $._type), "to", field("value", $._type))),

    set_type: ($) => prec.right(seq("set", "of", field("element", $._type))),

    list_type: ($) =>
      prec.right(
        seq(
          "list",
          "of",
          "at",
          "most",
          field("capacity", $.number),
          field("element", $._type),
        ),
      ),

    record_type: ($) => seq("record", delimited("(", $.parameter, ")")),

    optional_type: ($) => prec.left(seq($._type, "or", "nothing")),

    named_type: ($) => field("name", $.identifier),

    // --- Expressions --------------------------------------------------------

    _expression: ($) =>
      choice(
        $.binary_expression,
        $.unary_expression,
        $.membership_expression,
        $.matches_expression,
        $.or_else_expression,
        $.conditional_expression,
        $.quantified_expression,
        $._primary,
      ),

    binary_expression: ($) =>
      choice(
        prec.right(PREC.implies, seq(field("left", $._expression), field("operator", "implies"), field("right", $._expression))),
        prec.left(PREC.or, seq(field("left", $._expression), field("operator", "or"), field("right", $._expression))),
        prec.left(PREC.and, seq(field("left", $._expression), field("operator", "and"), field("right", $._expression))),
        ...[
          "is",
          "<",
          "<=",
          ">",
          ">=",
        ].map((operator) =>
          prec.left(
            PREC.compare,
            seq(field("left", $._expression), field("operator", operator), field("right", $._expression)),
          ),
        ),
        ...["+", "-"].map((operator) =>
          prec.left(PREC.add, seq(field("left", $._expression), field("operator", operator), field("right", $._expression))),
        ),
        ...["*", "/"].map((operator) =>
          prec.left(PREC.multiply, seq(field("left", $._expression), field("operator", operator), field("right", $._expression))),
        ),
      ),

    unary_expression: ($) =>
      choice(
        prec(PREC.not, seq(field("operator", "not"), field("value", $._expression))),
        prec(PREC.unary, seq(field("operator", "-"), field("value", $._expression))),
        // The Rust parser treats `previous - 1` and `previous[k]` as
        // operations on a field. Only a name or (expression) starts a read.
        prec(PREC.unary, seq(
          field("operator", "previous"),
          field("value", choice(
            $._name,
            $.member_expression,
            $.subscript_expression,
            $.call_expression,
            $.parenthesized_expression,
          )),
        )),
      ),

    membership_expression: ($) =>
      prec.left(
        PREC.compare,
        seq(
          field("element", $._expression),
          optional("not"),
          "in",
          field("collection", $._expression),
        ),
      ),

    matches_expression: ($) =>
      prec.left(
        PREC.compare,
        seq(field("value", $._expression), "matches", field("case", $.identifier)),
      ),

    or_else_expression: ($) =>
      prec.right(
        PREC.or_else,
        seq(
          field("value", $._primary),
          // One token, so `or else` never competes with the `or` operator.
          alias(token(/or[ \t]+else/), "or else"),
          field("default", $._expression),
        ),
      ),

    conditional_expression: ($) =>
      prec.right(
        seq(
          "if",
          field("condition", $._expression),
          "then",
          field("consequence", $._expression),
          "else",
          field("alternative", $._expression),
        ),
      ),

    quantified_expression: ($) =>
      prec.right(
        seq(
          field("quantifier", choice("some", "every")),
          field("variable", $.identifier),
          "in",
          field("domain", $.identifier),
          "satisfies",
          field("condition", $._expression),
        ),
      ),

    _primary: ($) =>
      choice(
        $.number,
        $.string,
        $.boolean,
        $.nothing,
        $._name,
        $.member_expression,
        $.subscript_expression,
        $.call_expression,
        $.parenthesized_expression,
        $.record_literal,
        $.map_literal,
        $.set_literal,
        $.list_literal,
      ),

    member_expression: ($) =>
      prec(PREC.postfix, seq(field("object", $._primary), ".", field("member", $.identifier))),

    subscript_expression: ($) =>
      prec(PREC.postfix, seq(field("object", $._primary), "[", field("key", $._expression), "]")),

    // A method call (`order.append(k)`), a scenario call (`pay(ann, tue)`),
    // a payload case (`running(attempt: 2)`) or `count(w in W where P)`.
    call_expression: ($) =>
      prec(
        PREC.postfix,
        seq(
          field(
            "function",
            choice($.identifier, alias("send", $.identifier), $.member_expression, $.string),
          ),
          field("arguments", $.argument_list),
        ),
      ),

    argument_list: ($) =>
      delimited("(", choice($._expression, $.named_argument, $.count_clause), ")"),

    named_argument: ($) =>
      seq(
        field("name", $.identifier),
        ":",
        field("value", choice($._expression, $._compound_type)),
      ),

    // The types that cannot be mistaken for an expression, for payload case
    // declarations such as `failed(reason: one of crashed, timed_out)`.
    _compound_type: ($) =>
      choice($.range_type, $.enum_type, $.map_type, $.set_type, $.list_type, $.record_type),

    // `w in Worker where P`, the argument of `count(...)`.
    count_clause: ($) =>
      seq(field("range", $._expression), "where", field("condition", $._expression)),

    parenthesized_expression: ($) => seq("(", $._expression, ")"),

    record_literal: ($) => delimited("{", $.entry, "}"),

    map_literal: ($) => seq("map", delimited("{", $.entry, "}")),

    set_literal: ($) => seq("set", delimited("{", $._expression, "}")),

    list_literal: ($) => delimited("[", $._expression, "]"),

    entry: ($) =>
      seq(field("key", choice($._name, $.string)), ":", field("value", $._expression)),

    boolean: () => choice("true", "false"),

    nothing: () => "nothing",

    number: () => /[0-9]+/,

    _name: ($) => choice($.identifier, alias(choice(...SOFT_KEYWORDS), $.identifier)),

    identifier: () => /[A-Za-z_][A-Za-z0-9_]*/,

    string: ($) => seq('"', repeat(choice($.string_content, $.escape_sequence)), '"'),

    string_content: () => token.immediate(prec(1, /[^"\\\r\n]+/)),

    escape_sequence: () => token.immediate(/\\./),

    comment: () => token(prec(-1, /#[^\r\n]*/)),

    _newline: () => /\r?\n/,
  },
});

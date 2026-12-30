; Later patterns take precedence over earlier ones.

(identifier) @variable

(comment) @comment
(string) @string
(escape_sequence) @string.escape
(number) @number
(negative_number) @number
(boolean) @boolean
(nothing) @constant.builtin

; Declarations

(system_declaration
  name: (string) @string.special)

(include_declaration
  path: (string) @string.special)

(scenario_declaration
  name: (string) @string.special)

(type_declaration
  name: (identifier) @type)

(component_declaration
  name: (identifier) @type)

(share_declaration
  name: (identifier) @function)

(share_declaration
  participant: (identifier) @type)

(handler_declaration
  name: (identifier) @function)

(handler_parameters
  (identifier) @variable.parameter)

(action_declaration
  name: (identifier) @function)

(channel_declaration
  name: (identifier) @type)

(receive_declaration
  message: (identifier) @variable.parameter
  channel: (identifier) @type)

(send
  channel: (identifier) @type)

(define_declaration
  name: (identifier) @constant)

(given_declaration
  name: (identifier) @constant)

(field_declaration
  name: (identifier) @property)

(parameter
  name: (identifier) @variable.parameter)

; Types

(named_type
  name: (identifier) @type)

(enum_value
  (identifier) @constant)

(boolean_type) @type.builtin

(map_type
  [
    "map"
    "from"
    "to"
  ] @type.builtin)

(set_type
  [
    "set"
    "of"
  ] @type.builtin)

(list_type
  [
    "list"
    "of"
    "at"
    "most"
  ] @type.builtin)

(record_type
  "record" @type.builtin)

(record_heading
  [
    "a"
    "record"
  ] @type.builtin)

(enum_type
  [
    "one"
    "of"
  ] @type.builtin)

(enum_heading
  [
    "one"
    "of"
  ] @type.builtin)

(optional_type
  [
    "or"
    "nothing"
  ] @type.builtin)

; Expressions

(assignment
  target: (identifier) @property)

(transition
  target: (identifier) @property)

(member_expression
  member: (identifier) @property)

(entry
  key: (identifier) @property)

(named_argument
  name: (identifier) @variable.parameter)

(call_expression
  function: (identifier) @function)

(call_expression
  function: (member_expression
    member: (identifier) @function.method))

(call_expression
  function: (identifier) @keyword
  arguments: (argument_list
    (count_clause)))

(quantified_expression
  variable: (identifier) @variable.parameter)

(quantified_expression
  domain: (identifier) @type)

(count_clause
  range: (membership_expression
    element: (identifier) @variable.parameter
    collection: (identifier) @type))

(matches_expression
  case: (identifier) @constant)

((entry
  key: (identifier) @keyword)
  (#eq? @keyword "each"))

((subscript_expression
  key: (identifier) @keyword)
  (#eq? @keyword "each"))

(map_literal
  "map" @type.builtin)

(set_literal
  "set" @type.builtin)

(state_section) @keyword

(fairness) @keyword

(actor_fairness) @keyword

(actor_fairness
  actor: (identifier) @type)

(actor
  "by" @keyword
  name: (identifier) @type)

(name_list
  (identifier) @type)

(step_property
  actions: (name_list
    (identifier) @function))

(each_step_property
  actions: (name_list
    (identifier) @function))

[
  "alone"
  "cause"
  "take"
  "step"
  "except"
  "ensures"
  "previous"
  "known"
  "violation"
] @keyword

[
  "include"
  "system"
  "explore"
  "at"
  "most"
  "states"
  "interchangeable"
  "type"
  "is"
  "initially"
  "define"
  "given"
  "as"
  "always"
  "never"
  "can"
  "reach"
  "must"
  "from"
  "any"
  "state"
  "whenever"
  "may"
  "stop"
  "only"
  "when"
  "share"
  "between"
  "component"
  "on"
  "action"
  "channel"
  "holds"
  "delivers"
  "each"
  "message"
  "exactly"
  "least"
  "once"
  "order"
  "receive"
  "send"
  "becomes"
  "goes"
  "to"
  "scenario"
  "expect"
  "refusal"
  "of"
  "not"
  "and"
  "or"
  "or else"
  "implies"
  "in"
  "matches"
  "some"
  "every"
  "satisfies"
  "where"
  "if"
  "then"
  "else"
] @keyword

[
  "<"
  "<="
  ">"
  ">="
  "+"
  "-"
  "*"
  "/"
  ".."
] @operator

[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
] @punctuation.bracket

[
  ","
  ":"
  "."
] @punctuation.delimiter

(system_declaration
  "system" @context
  name: (string
    (string_content) @name)) @item

(component_declaration
  "component" @context
  name: (identifier) @name) @item

(share_declaration
  "share" @context
  name: (identifier) @name) @item

(type_declaration
  "type" @context
  name: (identifier) @name) @item

(field_declaration
  name: (identifier) @name) @item

(define_declaration
  "define" @context
  name: (identifier) @name) @item

(given_declaration
  "given" @context
  name: (identifier) @name) @item

(action_declaration
  "action" @context
  name: (identifier) @name) @item

(channel_declaration
  "channel" @context
  name: (identifier) @name) @item

(receive_declaration
  "receive" @context
  channel: (identifier) @name) @item

(handler_declaration
  "on" @context
  name: (identifier) @name) @item

(scenario_declaration
  "scenario" @context
  name: (string
    (string_content) @name)) @item

(known_violation
  "known" @context
  "violation" @context) @item

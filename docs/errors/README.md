# Diagnostic codes

Every error `zin` reports carries one of these codes: `zin check --format json`
reports it as `code`, Rust as `Error::code`, and the text output ends with
`= see: zin explain <code>` when a finer code than the error's kind applies.
`zin explain <code>` prints the page; each page shows a specification that
gets the error, the exact output, and a fix. The test suite runs every
example.

| Code | Meaning |
| --- | --- |
| [`spec`](spec.md) | The specification cannot be read: a syntax error or a rule of the language it breaks. |
| [`usage`](usage.md) | The command line or a file it names cannot be used. |
| [`model.fault`](model.fault.md) | Some reachable step leaves a declared range, divides by zero or reads a value that is not there. |
| [`violation`](violation.md) | A property does not hold; the counterexample shows how. |
| [`limit`](limit.md) | Exploration stopped at a limit before it could decide. |
| [`name.unknown`](name.unknown.md) | A name that nothing declares. |
| [`type.mismatch`](type.mismatch.md) | A value of one type where another is needed. |
| [`component.field_conflict`](component.field_conflict.md) | A component declares the same state field twice. |
| [`component.duplicate_action`](component.duplicate_action.md) | A component declares the same action twice. |
| [`component.foreign_field`](component.foreign_field.md) | An action or initializer accesses another component’s state. |
| [`component.type_conflict`](component.type_conflict.md) | Components declare the same type name with different definitions. |
| [`component.parameter_conflict`](component.parameter_conflict.md) | A handler binds a parameter outside its shared signature. |
| [`actor.unknown`](actor.unknown.md) | A property names an actor that takes no action. |
| [`given.missing`](given.missing.md) | A given constant has a type and no value, or a value and no type. |
| [`given.value`](given.value.md) | The value given for a constant is outside its type. |

New codes may be added; a code is never reused for a different meaning.

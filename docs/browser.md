# Checking a web interface

A page in a browser is one more implementation: it accepts some actions,
refuses others, and shows a state. `zin-verify/playwright` replays a
specification's derived plan against the real page in Playwright Test, and the
plain `verify` replays it against a component in jsdom. In every state the
model can reach, the page must allow exactly the actions the model allows and
show what the model says it should.

The adapter, held requests, environment actions and costs are on
[Playwright and components](bindings/playwright.md).
[`examples/react-editor`](https://github.com/enekos/zin/tree/main/examples/react-editor)
checks one React application both ways.

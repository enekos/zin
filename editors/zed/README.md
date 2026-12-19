# Zin for Zed

Tree-sitter syntax highlighting for `.zin` specifications,
including bracket matching, comment toggling, indentation, and an
outline of systems, components, shared actions, types, state fields, named
conditions, actions, channels, handlers and scenarios.

The grammar parses one logical line at a time and leaves block structure to
indentation, as Zin does. A newline ends a statement except inside `()`, `[]`
and `{}`.

## Install as a development extension

1. Clone `https://github.com/enekos/zin`.
2. Run `zed: install dev extension` from Zed's command palette.
3. Select this `editors/zed` directory.
4. Open a `.zin` file. Zed detects the suffix automatically.

Zed downloads and compiles the grammar revision pinned in `extension.toml`.
When the pin changes, click **Rebuild** on the Zin development extension in
Zed's Extensions view.

## Develop the grammar

```sh
cd editors/zed/tree-sitter
npm ci
npm run generate
npm test
npm run test:examples
```

The corpus tests cover declarations, types, properties, expressions, actions,
channels, scenarios and composition. The example test parses every tracked
`.zin` file and fails on any syntax error.

Commit grammar changes first, then update `[grammars.zin].rev` in
`extension.toml` to that commit's full SHA. The revision must already be pushed
to `https://github.com/enekos/zin` and reachable from `main` after merging
(the repository merges with merge commits, so branch SHAs survive). CI checks
that the pinned parser sources match the ones tested here.

# Zin

**Write the behavior once, in words. Prove it. Then let it test your code.**

**Zin** is Basque for a solemn promise. A Zin specification reads like a
behavioral contract, and the `zin` tool does three things with it. It
**proves it**: every reachable state is explored, and safety, liveness and
deadlock properties either hold for all of them or you get the shortest
counterexample. It **turns it into tests**: from the proven model it derives a
plan that tries every transition and every refusal, and replays it inside the
test framework you already use (pytest, unittest, Jest, Vitest, `node:test`,
Mocha, Playwright, `go test`, `cargo test`). And it **keeps it
honest**: `zin audit` mutates the specification to show which rules nothing
checks, `zin observe` shows which states your tests cannot tell apart, and
`zin trace` and `zin linearize` check logs of real executions.

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/enekos/zin/main/install.sh | sh
```

installs the latest `zin` binary to `~/.local/bin`, checked against the
release's `SHA256SUMS`. Or with a package manager:

```sh
cargo install zin-spec            # the zin binary (Rust 1.88+)
npm install --save-dev zin-verify # Jest, Vitest, node:test, Mocha, Playwright
go get github.com/enekos/zin/bindings/go
pip install /path/to/zin/bindings/python  # pytest / unittest, from a checkout
```

[Getting started](docs/getting-started.md#install) has the installer's
options.

## An example

```zin
system "Bank account"

state
  balance: 0..20 initially 0
  status: one of open, closed initially open

always
  status is closed implies balance is 0

action deposit(amount: 1..5)
  only when status is open
  only when balance + amount <= 20
  balance becomes balance + amount

action close
  only when status is open
  only when balance is 0
  status becomes closed
```

```console
$ zin check account.zin
ok Bank account: 22 states, 91 transitions, 1 property, 0 scenarios
```

One adapter maps each action onto your code, and the binding runs the derived
plan as ordinary tests:

```python
import zin
from bank import Account

@zin.verify("account.zin")
class AccountConformance:
    rejects = (ValueError,)          # how the implementation says "no"

    def setup(self):
        self.account = Account()

    def deposit(self, amount):
        self.account.deposit(amount)

    def close(self):
        self.account.close()

    def observe(self):               # optional: compare state after every step
        return {"balance": self.account.balance, "status": self.account.status}
```

An implementation that gets a rule wrong fails with the steps taken and the
shortest reproduction. `zin init <framework> <spec>` prints this skeleton for
any [binding](docs/bindings/index.md).

## Commands

Changing a specification? Run [`zin refine old.zin new.zin`](docs/reference/cli.md#zin-refine)
to find the shortest sequence that changes a visible field or a call's outcome,
even when both versions pass their own checks.

`zin check`, `refine`, `plan`, `observe`, `trace`, `linearize`, `audit`, `init`,
`report`, `diagram` and `explain`. Every command, flag and exit code is in the
[command-line reference](docs/reference/cli.md).

## Documentation

The full documentation is at **[enekos.github.io/zin](https://enekos.github.io/zin/)**,
built from `docs/`:

- [Getting started](docs/getting-started.md): a first specification, run against code
- [Language](docs/language/index.md): every construct, with runnable examples
- [Bindings](docs/bindings/index.md): adapters for each test framework, Playwright included
- [Safety certificates](docs/guides/certificates.md) for independent checks of scalar state invariants
- [Conformance testing](docs/conformance.md): what the tests prove, plans, coverage, concurrent histories
- [Guides](docs/guides/index.md): auditing, recorded executions, CI, verifying agents
- [Reference](docs/reference/index.md): commands, diagnostic codes, wire formats
- [Design](docs/design.md): what is proven, what is not, and why
- [Zed extension](editors/zed/README.md): Tree-sitter syntax highlighting for `.zin` files

Zin models finite-state systems and is exhaustive over the model, not a proof
about the implementation's code; see [scope](docs/index.md#scope).

## Develop

```sh
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cargo build && export ZIN_BIN=$PWD/target/debug/zin
(cd bindings/python && python -m pytest)
(cd bindings/js && node --test)
(cd bindings/go && go test ./...)
```

## License

MIT — see [LICENSE](LICENSE).

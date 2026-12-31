# BulletBot Kit

A small, dependency-free Rust foundation for experimenting with paper-trading
logic without an exchange account, wallet, API key, or network connection.
[Read in French](README.fr.md).

**This is an educational simulator, not a live trading bot or financial advice.**
It makes no performance or profitability claims. All demonstration prices are
synthetic; the project contains no private strategies or historical account data.

## Why use it?

- Deterministic synthetic prices, integer cash and position accounting.
- Checked arithmetic: invalid or overflowing operations are rejected before
  changing the book. Simulated fees round up to the nearest quote unit.
- Long-only spot model with a position limit, optional gross order-notional
  cap and drawdown halt. The halt is terminal for buys; sells may still reduce
  exposure, subject to the cap and available position.
- Mark-to-market equity and drawdown in basis points. A new equity high updates
  the peak. The simulator does not model liquidity, slippage, exchange funding,
  leverage, liquidation, order-book execution or transaction settlement.

## Quickstart

Install a current stable Rust toolchain, then from the repository root:

```sh
cargo test --offline --all-targets
cargo fmt --check
cargo clippy --offline --all-targets -- -D warnings
```

The library is intended as a starting point for offline experiments. `PaperSpot`
maintains the simulated book, `SyntheticFeed` creates repeatable price ticks,
and the `Error` enum makes risk and validation failures explicit. Quote and base
units are integers; choose the scale you need before using the library. Gross
notional is the product of price and quantity in these integer units, not an
amount denominated in a specific currency. Fee and drawdown limits use basis
points (10,000 bps = 100%).

## Safety and contribution

Keep experiments offline. Do not add signing keys, hidden network routes,
production account data, or default live trading. Read [SECURITY.md](SECURITY.md)
and [CONTRIBUTING.md](CONTRIBUTING.md) before proposing a change. Original
source is licensed under [MIT](LICENSE). No external dependency code is bundled.

## Run the simulator

```sh
cargo run --offline -- demo
cargo run --offline -- replay fixtures/synthetic.csv
cargo run --offline -- --help
```

Replay reads a regular UTF-8 CSV file of at most 1 MiB. Its two fields are
`timestamp,price`, with an optional header, nonnegative strictly increasing
integer timestamps and positive integer prices. Prices are illustrative units.
The alternating toy orders demonstrate fills and risk vetoes, not a recommended
strategy. Reports include cash, position, position value, cumulative fees, total
marked PnL and the maximum observed drawdown (displayed as whole basis points,
rounded down). Small moves may therefore display as zero. The test fixture and
seeded demo have been designed to exercise the mechanics, not to estimate returns.

The risk engine limits each order, not execution liquidity; the CLI uses fixed
example limits. A crash or malformed input terminates the in-memory simulation.
The project is not a production-grade risk engine or an exchange adapter.

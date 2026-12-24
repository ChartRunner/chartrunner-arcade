# battle-core

The rules of a SIM trading round in whole numbers: orders, fees, margin, liquidation, three modes, largest fall. Play money only.
A plain Rust library without dependencies, without `std` and without allocation, used by
[`chartrunner_rounds`](../../programs/chartrunner_rounds/README.md) on an Ephemeral Rollup.

The ChartRunner app plays the same rules in TypeScript. Both must reach the same result to the last digit, which is why nothing
here is a floating-point number.

## Units
- Money: millionths of a USDC. Rates: millionths. Results: basis points.
- Price and size: whole numbers with the decimals of the market.
- A position keeps `cost`, the exact sum of price x size, instead of an average entry. Entry is `cost / qty`, margin is
  `cost / leverage`.

## Rounding
Always against the player, by less than a millionth of a USDC each time: fees and margins up, results down, the spread up for a
buy and down for a sell. The liquidation test multiplies out and rounds nothing.

## Range
Check `Rules::valid` once, when a round is made. Prices and sizes are up to 2^63 - 1. Products that need more than 128 bits are
taken apart or compared in two halves, so they stay exact. Three results stop at the largest number of
their type instead of growing: the largest fall (`u32` basis points), the return (`i64` basis points) and amounts of money
beyond 10^28 USDC. No input panics.

## For a program that uses it
- Call `tick` before an order with the same mark, or a position past its limit can still be closed at a loss above its margin.
- `finish` closes everything but keeps the status: that the round is over is for the program to store.
- The types have no fixed layout in memory. Write fields one by one, and read only accounts the program owns.
- What it costs on chain is in the README of `chartrunner_rounds`.

## Tests
`cargo test -p battle-core`

- `test-vectors/battle.v1.json` holds 60 rounds as the app played them, with the player after every step. It is the contract: if
  it changes, the rules changed, and that needs a new version.
- `BATTLE_ROUNDS=<file> cargo test --release -p battle-core more_rounds -- --ignored --nocapture` plays more rounds from the app, one JSON
  object a line, and also compares every fill and the end of the round. Last run on 24 December 2026: 20,000 random rounds with
  400,000 steps, half of them far outside the usual range (other decimals, fees and spreads, missing prices, huge and tiny
  numbers), no difference.

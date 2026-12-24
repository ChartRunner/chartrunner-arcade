# chartrunner_rounds

SIM trading rounds on an Ephemeral Rollup: 2 to 32 seats, eight markets, 10,000 USDC of play money each, two minutes to an hour.
Nothing of value goes in or comes out, and there is no instruction that could move any. Devnet only.

Program id: `EJs3U3VfnUs1nYHGNeEVCx12jCCbryiF1wr9Rnag89qk`

## How a round goes

1. **Solana:** `open_round` fixes the rules, the times and the rollup's validator for good. `join_round` takes a seat; the
   wallet signs once and names a **play key** that may trade for this seat in this round and nothing else. For a round by
   invitation the host signs along.
2. `delegate_round` hands the account to the rollup: the host at any time, anybody from the start on.
3. **Rollup:** `start_clock` asks the validator's scheduler to call `tick` all through the round. `tick` reads the prices,
   liquidates, and closes the round when it is over. Anybody may call it; it does something at most once a second.
4. `order` first plays a beat of its own at the current prices, then trades. An order that is refused leaves no trace.
5. `release_round` stops the clock and brings the finished round back to Solana, where everybody can read the places.
   `close_round` returns the rent to the host, at the earliest a day after the end.

One account holds the whole round: 234 bytes and 311 per seat, 10,186 with 32 seats. That is under the 10,240 bytes an
instruction may add, and one account is written back once instead of 32 times.

## Prices

Eight fixed feeds of the oracle on MagicBlock's rollup: BTC, ETH, SOL, HYPE, DOGE, BNB, LINK, PEPE. Another account in their place
is an error. A price older than two seconds counts as missing: no trade and no liquidation in that market until it is back.
`max_gap` in the account says how long the round was at worst without all eight, so a reader can decide whether to count it.

## Checking a round

Every beat and order goes into `log`, a chain of sha256 over the rules, the seats and then each entry, and out as the events
`Beat` and `Ordered`. With the rollup's transactions anybody can work the fingerprint out again and play the round again.
[`tools/rounds/play.mjs`](../../tools/rounds/play.mjs) does both.

## What to know

- Positions are **readable by everybody while the round runs**. It is a public account.
- The validator named at the opening runs the round. It could leave transactions out or put them in another order; the
  fingerprint shows what was played, not what was left out.
- A play key is a key in a player's app. Whoever has it can trade for this seat until the round is over, no more than that.
- The rollup's transactions are not kept for ever. Whoever wants to check a round later has to keep its entries.

## Cost (LiteSVM, `tools/cu-probe`)

| | compute units |
|---|---|
| Opening, joining | 12,845 and 4,615 |
| Order, few seats | about 15,000 |
| Beat with 32 seats and 256 positions | 232,889 |
| Dearest order at that table | 239,069 |
| End that closes all 256 positions | 426,113 |

At a big table an order has to ask for more than the default 200,000.

## Tests

- `cargo test -p chartrunner_rounds` plays the rounds in `test-vectors/round.v1.json`, as the app played them. `more_rounds`
  takes a file with more: 1,500 random rounds on 24 December 2026, no difference.
- `tools/cu-probe` (`--bin rounds`) runs the built program: plans, seats, invitations, foreign keys, old and wrong feeds.
- `tools/rounds/play.mjs` plays a whole round against a chain and a rollup with throwaway players.

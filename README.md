# chartrunner-arcade

**One daily price chart, eight minigames, one on-chain scoreboard per game and day.** ChartRunner OS is a retro
handheld console in the browser (and on the Solana Seeker) where every game plays on the same chart of the day. This
repository holds its on-chain side: the Anchor program `chartrunner_arcade`, whose daily boards live on a MagicBlock
Ephemeral Rollup and are committed back to Solana devnet.

Built for MagicBlock's **Solana Blitz v11** ("Play the Market: Entertainment Finance").

- **Live demo (no wallet, no login needed to play):** https://app.chartrunner.xyz/minigames
- **Video (≤ 3 min):** https://youtu.be/IVS1uFVKxKE
- **Program on devnet:** [`hfWG7Ci2XjF9ywAZKdv2HqnwYsMV3xDxxoeeTUqZCVP`](https://explorer.solana.com/address/hfWG7Ci2XjF9ywAZKdv2HqnwYsMV3xDxxoeeTUqZCVP?cluster=devnet)
- **Multiplayer:** in Draft Night press **L** to open a room for up to eight players, share the code, others join with **R** (see [Multiplayer](#multiplayer))

**Proof on chain:** one full board life on 17–18 December 2026 (Daily Run, day 20261217):
[open on Solana](https://explorer.solana.com/tx/5u44RR1intwzZRt96mPAvQXyjgFkumr3HRTMuJ16W75hm9mQs684dB6EPdikW66dciv5w91hNZY5rJhUbYHmA5Vu?cluster=devnet) →
[delegate to the ER](https://explorer.solana.com/tx/F3qT5nRY28hd3cdhg2iDTD9cqgCDdKnwDb5Cqo4jWkvQN4LCUCis8w3yBZuCEGJtRRdRkvoYLk9wWcHi6gM5Lnh?cluster=devnet) →
[close on the ER](https://explorer.solana.com/tx/5qcRVCnGX7QU92H4ezFBdtz6sfuEbCZKNT9ose6tYZYHF9pMRWz54tJwXq4gxWBoRXye8NUbAbTLnXjppcDvFVuC?cluster=custom&customUrl=https%3A%2F%2Fdevnet.magicblock.app) →
[board back on Solana](https://explorer.solana.com/address/CAaF2YRZYUrBUGHcAXXbJsKJ8CFmW9XMUmWFeAGQNJhe?cluster=devnet).
A score written on the ER: [`submit_scores`](https://explorer.solana.com/tx/326DjqsGZFYND8BBksCz6QHszsRDpLfEthrEY3m1n7wd8Ar9v7aJcHpCPps2mVFBHpfigyP8R3eKFip7W8pJu5Mg?cluster=custom&customUrl=https%3A%2F%2Fdevnet.magicblock.app) (Tilt Run, same day).

> Devnet only. Chart Pts only: game points with no money value. The deployed program trades nothing, takes no stake and
> pays nothing out. Pot code for later exists only behind a build feature that the deployed program is built without
> (see [Prepared, not deployed: stakes](#prepared-not-deployed-stakes)).

## Built from 15 December 2026

ChartRunner (a gamified trading app on Solana, app.chartrunner.xyz) existed before the hackathon, including its Daily
Run and Daily Race. Written for Blitz v11, from 15 December 2026 on:

- **ChartRunner OS**, the console shell: home row, App Store, BOARD, manual, shared end card. It lives in ChartRunner's
  private app repository and is live in its production app at app.chartrunner.xyz/minigames since 16 December 2026
  (last update 22 December 2026).
- **Five new games** on the chart scene: Arcade Duel, Chart Rider, Vault Heist, Pack Battles, Draft Night.
- **This program** with its daily boards and the day-seed request, and the app's server code that writes to it
  (`apps/web/lib/arcade/` in the private app).

## The games

| | Game | What you do on today's chart |
|---|---|---|
| ① | Daily Run (existing) | Run 2:00 over the chart: coins, jumps, stay alive. Scored on chain. |
| ② | Daily Race (existing, hidden in the OS for now) | Reach 96 % of the chart; fastest time wins. Scored on chain. |
| ③ | Arcade Duel | Survive 3:00 against waves of runner bots that shoot back. |
| ④ | Chart Rider | 2:00 solo on a dirt bike: backflips score (hold **A** for one, **X** keeps spinning), long and short lanes. |
| ⑤ | Vault Heist | First-person maze whose walls are the day's candles; reach the vault. |
| ⑥ | Pack Battles | A card's price history plays out as a chart: which of three cards was it? |
| ⑦ | Draft Night | Up to eight players in a room, one live SOL chart: decide long or short first, then set take-profit and stop-loss if you want. Bots fill empty seats. |
| ⑧ | Lite, Tilt | The ChartRunner badge app in a Lua VM; tilt your phone to run the chart. |

Every game except Lite writes to its own daily board on chain (app ids: Run 0, Race 1, the OS games 2–7). Run and Race write the score of
a run that the server replayed. The OS games write the day's **booked wins**: the Chart Pts the server booked for a win
in its ledger. Since 22 December 2026 a win counts only for a round that the server started, once per round and after a
minimum round time, and it books a flat amount: 10 Chart Pts, up to 15 with a daily streak. The rounds themselves still
run on the device, so those values are recorded wins, not recomputed results.

## Multiplayer

| | Status |
|---|---|
| **Draft Night room** | **L** opens a room and shows its code, **R** joins by code. Up to eight players share one round: lobby, call, battle, result, rematch. Bots fill the empty seats, and without a room you play against bots. |
| Other games | **L** / **R** open and join a room there too, but every player still plays their own round. |

The host's browser runs the Draft Night round and sends its state to the others over ChartRunner's realtime rooms; it
accepts a call only for a member's own seat and only while the call runs. Each player's call stays hidden until the
battle. It is a practice game with simulated money. The room round is covered by unit tests; a round refereed on the
Ephemeral Rollup is not built.

## How MagicBlock is used

| What | Where | MagicBlock | Status (devnet, 22 Dec 2026) |
|---|---|---|---|
| Daily board per game and UTC day: PDA `["board", app u8, YYYYMMDD u32 le]`, top 20, one place per player | `open_board` on Solana, `delegate_board` | **Ephemeral Rollup** delegation, validator commits every hour | runs; end-to-end on devnet with a test board, see below |
| Scores written in real time | `submit_scores` on the ER, signed only by the app's scorer key | **Ephemeral Rollup** | runs; Run/Race after the replay check, OS games with the booked win |
| Final board back on Solana after the day | `close_board`: commit + undelegate | **Ephemeral Rollup** commit | runs; boards of 15, 16, 17, 19 and 21 Dec are closed and back on Solana |
| In-game BOARD reads the chain, not the database | `GET /api/arcade/board?app=…` reads the ER while the day runs, Solana after close | ER RPC `devnet.magicblock.app` | runs; without a board it says `no_board` and shows no numbers |
| Live price in Draft Night, Chart Rider, Vault Heist | read in the browser from the oracle's price account on the devnet ER: Draft Night trades on it, Rider gives ×1.5 on a landing that matches the live direction, Heist +10 % for a crack in a rising market | **Pricing Oracle** (Pyth Lazer, program `PriCems5…jppd`) | runs |
| Seed of the day | `request_day_seed` → `day_seed_callback`, PDA `["day_seed", YYYYMMDD]` | **VRF** | runs since the upgrade of 22 Dec: the seed for 23 Dec was filled on chain one second after the request. The requests for 16–22 Dec were never filled, because the first build's callback ran out of compute units; on those days the app used its date formula |

Not built and not claimed: rounds refereed on the ER, Private ER, cranks, session keys, stakes of any kind. The duel
round instructions (`create_round` … `record`) are in the deployed program but the app does not call them yet.

```mermaid
flowchart LR
  P[Player plays Daily Run] --> S[ChartRunner server: replay check]
  W[Win in an OS game: Chart Pts booked] --> S
  S -->|open_board, delegate_board| B[(Solana devnet: board PDA)]
  B -->|delegated| ER[(MagicBlock Ephemeral Rollup)]
  S -->|submit_scores, scorer key| ER
  ER -->|commit every 1 h, close_board after the day| B
  ER -->|read while the day runs| UI[In-game BOARD]
  B -->|read after close| UI
  O[(MagicBlock Pricing Oracle on the ER)] -->|Pyth Lazer| D[Draft Night, Chart Rider, Vault Heist]
```

- **Who can write:** only the config admin, which is the app's scorer key (`76ecKf5hFRbGDHnzV9pyoS1pEh2MkyRBf6mgcQ847vum`);
  a stranger's `submit_scores` is refused (LiteSVM probe in `tools/cu-probe`).
- **No wallet needed:** a player on a board is `sha256("chartrunner-arcade:player:" + app user id)`, so no user id is
  public and nobody needs a wallet to appear. The app maps the hash back to a name; an unknown hash shows "—".
- **Why the commit comes from the delegation:** a crank-run commit needs a delegated payer plus the magic fee vault,
  which cannot be tested outside a live ER, so the board uses the delegation's `commit_frequency_ms` (1 h).

## Accounts on devnet

| Account | Address |
|---|---|
| Program `chartrunner_arcade` (SBPF v3, 450,120 bytes, deployed 16 Dec 2026, upgraded 22 Dec 2026) | [`hfWG7Ci2XjF9ywAZKdv2HqnwYsMV3xDxxoeeTUqZCVP`](https://explorer.solana.com/address/hfWG7Ci2XjF9ywAZKdv2HqnwYsMV3xDxxoeeTUqZCVP?cluster=devnet) |
| Config (admin = scorer) | [`7TYHcziXucfEt1X2gfRzDHWBomsG6TGNXBdhZ1UnWLcP`](https://explorer.solana.com/address/7TYHcziXucfEt1X2gfRzDHWBomsG6TGNXBdhZ1UnWLcP?cluster=devnet) |
| Test board (app 15, 20261216), delegated: owner on Solana is MagicBlock's delegation program, data on the ER | [`H3EugSFojB2SjbFF6JMFnPtnGVktQ4ofdqFHgq1keLcD`](https://explorer.solana.com/address/H3EugSFojB2SjbFF6JMFnPtnGVktQ4ofdqFHgq1keLcD?cluster=devnet) |
| Day seed 20261223 (VRF, filled 22 Dec 23:50:46 UTC) | [`3vg5Ef2mnA3VC4EsymxhD9WqCMmWp72bcL2FdaEFA4fi`](https://explorer.solana.com/address/3vg5Ef2mnA3VC4EsymxhD9WqCMmWp72bcL2FdaEFA4fi?cluster=devnet), callback [`5sXueBmkmh1AEE3jB1j2v8aipAVrDdpM4AKEAZqHmZCYGfsU83zEAM7h4paRpHP3Q2oeLT2etK9wVtEdyJchqa24`](https://explorer.solana.com/tx/5sXueBmkmh1AEE3jB1j2v8aipAVrDdpM4AKEAZqHmZCYGfsU83zEAM7h4paRpHP3Q2oeLT2etK9wVtEdyJchqa24?cluster=devnet) |
| Day seed request 20261216 (VRF, not fulfilled) | [`8ZgrtiavGKqWP5wQJbPr17JFMptzZngsmegfgmBUunrs`](https://explorer.solana.com/address/8ZgrtiavGKqWP5wQJbPr17JFMptzZngsmegfgmBUunrs?cluster=devnet) |

Read on 16 December 2026 at 07:12 UTC from `api.devnet.solana.com` and `devnet.magicblock.app`. A game's board for a day
is opened by the first verified run or booked win of that day; its address is the PDA above with that game's app id.

## Are the numbers right, and is the risk handled?

- **The server checks, the chain counts.** A Run or Race score reaches a board only after the server has replayed the run
  against the day's chart (the app's existing `record_run` check); the OS games write booked wins, which are not replayed.
  `GET /api/arcade/board` answers only with what the chain holds. The BOARD screen has one fallback: for Daily Run, while
  there is no chain board, it shows the server-checked scores, labelled "NOT ON-CHAIN YET".
- **A dash rather than a number.** No board, no RPC answer, or an unknown player shows "—" and a reason
  (`not_configured`, `no_board`, `unreachable`), never a made-up row.
- **The price you play on is the oracle's.** Draft Night opens and closes every call at the Pyth Lazer price that
  MagicBlock's oracle writes on the ER, the same account an on-chain round would read. The candles behind it come from
  Binance USD-M and can differ by a few basis points; the lines follow the oracle.
- **The seed says where it came from.** A VRF seed counts only if it arrives within 30 minutes after 00:00 UTC; otherwise
  the day uses the date formula and the app shows `seedSource`.
- **Closed points loop.** Chart Pts are a `u64` on a player account, not a token: earned in the app, never bought, never
  paid out, never moved between players, at most 300 per grant. `CHART_PTS_CLOSED` in the program pins this.
- **Pinned addresses.** The oracle's price accounts are fixed in code and re-derived in a test, since anyone can create
  look-alike accounts.

## Screenshots

On the pre-release preview of the same code, 16 December 2026, about 05:40 UTC, recorded for the demo video. Prices and the chart are live
values from that moment; Draft Night is in practice mode ($1,000 simulated, no leverage). Draft Night's call screen has
been reworked since: the long or short decision now comes first.

![ChartRunner OS home row](docs/screenshots/home.png)

![App Store: each game lists what it uses on MagicBlock](docs/screenshots/app-store.png)

![Draft Night: SOL/USD from the MagicBlock oracle (Pyth Lazer), long with TP and SL](docs/screenshots/draft-night-oracle.png)

![Arcade Duel on today's chart](docs/screenshots/arcade-duel.png)

![chartrunner_arcade on the Solana explorer (devnet)](docs/screenshots/devnet-program-explorer.png)

## Build and test

```bash
cargo test
cargo-build-sbf --tools-version v1.54 --arch v3 --manifest-path programs/chartrunner_arcade/Cargo.toml
solana program deploy target/deploy/chartrunner_arcade.so --program-id <program.json> -k <deployer.json> -u devnet   # CLI 4.5 or newer
```

Devnet (Agave 4.x) accepts only SBPF v3 for new deployments (SIMD-0500 disables v0, v1 and v2), and only platform tools
v1.54+ ship the `sbpfv3` target. CLI 3.x cannot parse a v3 ELF; use the 4.5 CLI to deploy.

The lockfile starts from MagicBlock's crank-counter example (Anchor 1.0.2, SDK at the same git revision): newer Anchor
releases pull crates that the platform tools' Cargo cannot parse yet.

Test vectors for the app's encoder: `test-vectors/board.json`, written by
`cd tools/cu-probe && cargo +1.97.1 run --release --bin board -- ../../target/deploy/chartrunner_arcade.so ../../test-vectors/board.json`
(LiteSVM: init_config 6,478 CU, open_board 9,274 CU, submit_scores 7,392 / 7,431 CU, a stranger's write is refused).

VRF callbacks: `cd tools/cu-probe && cargo +1.97.1 run --release --bin vrf -- ../../target/deploy/chartrunner_arcade.so`
(LiteSVM, within the oracle's 300,000 CU: `day_seed_callback` 4,016 CU, `seed_callback` 2,833 CU, a foreign signer is refused.
The first build, live from 16 to 22 December 2026, failed this check: both callbacks ran out of compute).

## Instructions

| Where | Instruction | What it does |
|---|---|---|
| Solana | `init_config(admin)`, `init_player` | the scorer key; a player account with Chart Pts |
| Solana | `grant_pts(amount)` | admin only, at most 300: mirrors Chart Pts earned in the app |
| Solana | `open_board(app, day, lower_wins)`, `delegate_board(…, commit_frequency_ms)` | a day's board, handed to the ER |
| ER | `submit_scores(entries)`, `close_board` | verified scores; commit + undelegate after the day |
| Solana | `request_day_seed(day)` → `day_seed_callback` | VRF seed of the day |
| Solana / ER | `create_round`, `delegate_round`, `request_seed`, `seed_callback`, `report`, `finish`, `record` | duel rounds: deployed, not used by the app yet |

## Prepared, not deployed: stakes

`src/stakes.rs` holds pots for real stakes in Arcade Duel, Vault Heist, Pack Battles and Draft Night. It is **not part of
the hackathon entry**: the code is compiled only with the cargo feature `stakes`, which the default build (and so the
program on devnet) does not have; there it answers `InstructionFallbackNotFound`. No app screen calls it.

- **No custody.** A stake goes from the player's own wallet into the pot PDA `["pot", creator, id u64 le]` (SPL tokens:
  its vault `["vault", pot]`). Nobody holds a key to either. Money leaves only by the rules below.
- **Payout only by result.** `settle_pot(winners, shares)` is signed by the pot's referee (the app server after its
  replay). It may only name seated players, shares must sum to 100 %, and every recipient account is checked against the
  seat (wallet for SOL, the player's own token account for SPL). The referee cannot withdraw.
- **Refund by timeout.** After `refund_after` (10 min to 7 days after the join window) only `refund_pot` works, and anyone
  may trigger it; every player gets the full stake back. The same holds when the join window ends with fewer than two
  players.
- **Two switches.** The build feature, then `StakeConfig.enabled`, which `init_stake_config` sets to `false`. Off blocks
  new pots and seats only: settling, refunds and leaving keep working, so switching off never traps a stake.
- **Nothing sent from outside can trap a stake.** Tokens a stranger sends to a vault leave with the last payment, and a SOL
  stake must cover the rent minimum, so an empty wallet can always be refunded.
- **Currencies:** SOL and classic SPL tokens on an allowlist in the config (planned: USDC). Token-2022 mints are refused.
- **Fee:** basis points in the config, 0 by default, hard cap 10 %. The pot copies fee, fee wallet and referee when it
  opens, so they cannot change under the players.

| Instruction | Who | What it does |
|---|---|---|
| `init_stake_config(referee, fee_wallet)`, `set_stake_config(enabled, referee, fee_bps, fee_wallet, mints)` | admin | the switch and the settings |
| `open_pot(id, game, stake, seats, join_until, refund_after)`, `open_token_pot(…)` | creator | a pot for game 2/4/5/6 with 2–16 seats, or a ranked battle (16) with exactly 2 |
| `join_pot`, `leave_pot` | player (wallet signature) | pay the stake in; take it back while the pot is open |
| `lock_pot` | creator | close the seats early (at least two players) |
| `settle_pot(winners, shares)` | referee | fee, then the winners; pot and vault close, rent back to the creator |
| `refund_pot` | anyone, once due | every stake back; pot and vault close |

Checked in LiteSVM: `cargo-build-sbf … --features stakes`, then
`cd tools/cu-probe && cargo +1.97.1 run --release --bin stakes -- ../../target/deploy/chartrunner_arcade.so` (52 checks:
off switch, wrong referee, foreign recipients, fee cap, leave, lock, refund with the switch off, a USDC-like SPL pot, gifts
to a vault, ranked seats).

### Prize vault

`src/prize.rs`, same build feature and same switch: a sponsor locks a cup's prize before the cup starts, and the program pays
it out. The sponsor pays from their own wallet into the vault `["vault", prize]` of the prize PDA `["prize", sponsor, id u64 le]`;
nobody holds a key to it. Only SPL tokens on the allowlist, no fee.

| Instruction | Who | What it does |
|---|---|---|
| `open_prize(id, cup, amounts, starts_at, ends_at, award_until)` | sponsor | fixes up to 10 amounts and the hash of the cup's registration, moves the full sum into the vault |
| `award_prize(winners, result)` | referee, between the cup's end and `award_until` | one wallet per place (all zero: nobody) and the hash of the published result; pays nothing yet |
| `stop_award(referee)` | admin, for 24 hours after an award | takes a wrong award back and names the referee from then on |
| `pay_prize(place)` | anyone, after those 24 hours | one place, only to a token account of that winner |
| `close_prize` | sponsor before the start; anyone once all is paid, no award came in time, or 90 days after payments began | the rest goes back to the sponsor |

What it proves: from the start of the cup until `award_until` the prize is there and the sponsor cannot take it back. What it
does not prove: that the referee named the right winners. The program cannot know who won, so anybody has to compare the
award with the published result during the 24 hours. If an award is stopped after `award_until`, the money goes back to the
sponsor. Token issuers can freeze accounts; the program cannot prevent that.

Checked in LiteSVM with `--bin prize` instead of `--bin stakes` (55 checks).


**Before any mainnet use:** a legal review (gambling and skill-game law, licence, KYC and age, geo blocks, terms) and an
independent audit of this program. The result path also needs more than one server key: today the referee is a single
key, so a dishonest or stolen referee key could pay the wrong seated player. A result committed from the Ephemeral
Rollup round is the planned next step.

## Licence

MIT, see [LICENSE](LICENSE). Prices in Draft Night: Pyth Lazer via MagicBlock's pricing oracle; chart candles: Binance
USD-M public market data.

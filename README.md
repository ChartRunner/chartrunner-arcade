# chartrunner-arcade

**One daily price chart, eight minigames, one on-chain scoreboard per game and day.** ChartRunner OS is a retro
handheld console in the browser (and on the Solana Seeker) where every game plays on the same chart of the day. This
repository holds its on-chain side: the Anchor program `chartrunner_arcade`, whose daily boards live on a MagicBlock
Ephemeral Rollup and are committed back to Solana devnet.

Built for MagicBlock's **Solana Blitz v11** ("Play the Market: Entertainment Finance").

- **Live demo (no wallet, no login needed to play):** https://chartrunner-app-git-feat-chartrunner-os-skeleton-chart-runner.vercel.app/daily
- **Video (≤ 3 min):** _link follows_
- **Program on devnet:** [`hfWG7Ci2XjF9ywAZKdv2HqnwYsMV3xDxxoeeTUqZCVP`](https://explorer.solana.com/address/hfWG7Ci2XjF9ywAZKdv2HqnwYsMV3xDxxoeeTUqZCVP?cluster=devnet)

> Devnet only. Chart Pts only: game points with no money value. Nothing here trades, takes a stake or pays out.

## Built from 15 December 2026

ChartRunner (a gamified trading app on Solana, app.chartrunner.xyz) existed before the hackathon, including its Daily
Run and Daily Race. Written for Blitz v11, from 15 December 2026 on:

- **ChartRunner OS**, the console shell: home row, App Store, BOARD, manual, shared end card. It lives in ChartRunner's
  private app repository behind the feature switch `blitz`, which is on only for the preview linked above.
- **Five new games** on the chart scene: Arcade Duel, Chart Rider, Vault Heist, Pack Battles, Draft Night.
- **This program** with its daily boards and the day-seed request, and the app's server code that writes to it
  (`apps/web/lib/arcade/` in the private app).

## The games

| | Game | What you do on today's chart |
|---|---|---|
| ① | Daily Run (existing) | Run 2:00 over the chart: coins, jumps, stay alive. Scored on chain. |
| ② | Daily Race (existing, hidden in the OS for now) | Reach 96 % of the chart; fastest time wins. Scored on chain. |
| ③ | Arcade Duel | Survive 3:00 against waves of runner bots that shoot back. |
| ④ | Chart Rider | 2:00 solo on a dirt bike: backflips score, long and short lanes. |
| ⑤ | Vault Heist | First-person maze whose walls are the day's candles; reach the vault. |
| ⑥ | Pack Battles | A card's price history plays out as a chart: which of three cards was it? |
| ⑦ | Draft Night | Eight players, one live SOL chart: call long or short with take-profit and stop-loss. |
| ⑧ | Lite, Tilt | The ChartRunner badge app in a Lua VM; tilt your phone to run the chart. |

Every game has its own daily board on chain (app ids: Run 0, Race 1, the OS games 2–8). Run and Race write the score of
a run that the server replayed. The OS games write the day's **booked wins**: the Chart Pts the server booked for a win
in its ledger. Their rounds still run on the device, so those values are recorded wins, not recomputed results.

## How MagicBlock is used

| What | Where | MagicBlock | Status (devnet, 16 Dec 2026) |
|---|---|---|---|
| Daily board per game and UTC day: PDA `["board", app u8, YYYYMMDD u32 le]`, top 20, one place per player | `open_board` on Solana, `delegate_board` | **Ephemeral Rollup** delegation, validator commits every hour | runs; end-to-end on devnet with a test board, see below |
| Scores written in real time | `submit_scores` on the ER, signed only by the app's scorer key | **Ephemeral Rollup** | runs; Run/Race after the replay check, OS games with the booked win |
| Final board back on Solana after the day | `close_board`: commit + undelegate | **Ephemeral Rollup** commit | built; first close after the first app board's day ends |
| In-game BOARD reads the chain, not the database | `GET /api/arcade/board?app=run\|race` reads the ER while the day runs, Solana after close | ER RPC `devnet.magicblock.app` | runs; without a board it says `no_board` and shows no numbers |
| Live price in Draft Night, Chart Rider, Vault Heist | read in the browser from the oracle's price account on the devnet ER: Draft Night trades on it, Rider gives ×1.5 on a landing that matches the live direction, Heist +10 % for a crack in a rising market | **Pricing Oracle** (Pyth Lazer, program `PriCems5…jppd`) | runs |
| Seed of the day | `request_day_seed` → `day_seed_callback`, PDA `["day_seed", YYYYMMDD]` | **VRF** | built; MagicBlock's devnet VRF oracle dropped our request of 20261216 from its queue without a callback, so the app uses its date formula and shows which seed it used |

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
| Program `chartrunner_arcade` (SBPF v3, 419,024 bytes, deployed 16 Dec 2026) | [`hfWG7Ci2XjF9ywAZKdv2HqnwYsMV3xDxxoeeTUqZCVP`](https://explorer.solana.com/address/hfWG7Ci2XjF9ywAZKdv2HqnwYsMV3xDxxoeeTUqZCVP?cluster=devnet) |
| Config (admin = scorer) | [`7TYHcziXucfEt1X2gfRzDHWBomsG6TGNXBdhZ1UnWLcP`](https://explorer.solana.com/address/7TYHcziXucfEt1X2gfRzDHWBomsG6TGNXBdhZ1UnWLcP?cluster=devnet) |
| Test board (app 15, 20261216), delegated: owner on Solana is MagicBlock's delegation program, data on the ER | [`H3EugSFojB2SjbFF6JMFnPtnGVktQ4ofdqFHgq1keLcD`](https://explorer.solana.com/address/H3EugSFojB2SjbFF6JMFnPtnGVktQ4ofdqFHgq1keLcD?cluster=devnet) |
| Day seed request 20261216 (VRF, not fulfilled) | [`8ZgrtiavGKqWP5wQJbPr17JFMptzZngsmegfgmBUunrs`](https://explorer.solana.com/address/8ZgrtiavGKqWP5wQJbPr17JFMptzZngsmegfgmBUunrs?cluster=devnet) |

Read on 16 December 2026 at 07:12 UTC from `api.devnet.solana.com` and `devnet.magicblock.app`. A game's board for a day
is opened by the first verified run or booked win of that day; its address is the PDA above with that game's app id.

## Are the numbers right, and is the risk handled?

- **The server checks, the chain counts.** A score reaches a board only after the server has replayed the run against the
  day's chart (the app's existing `record_run` check). The board then holds what the chain holds; the BOARD screen never
  falls back to database numbers.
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

Live on the preview, 16 December 2026, about 05:40 UTC, recorded for the demo video. Prices and the chart are live
values from that moment; Draft Night is in practice mode ($1,000 simulated, no leverage).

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

## Instructions

| Where | Instruction | What it does |
|---|---|---|
| Solana | `init_config(admin)`, `init_player` | the scorer key; a player account with Chart Pts |
| Solana | `grant_pts(amount)` | admin only, at most 300: mirrors Chart Pts earned in the app |
| Solana | `open_board(app, day, lower_wins)`, `delegate_board(…, commit_frequency_ms)` | a day's board, handed to the ER |
| ER | `submit_scores(entries)`, `close_board` | verified scores; commit + undelegate after the day |
| Solana | `request_day_seed(day)` → `day_seed_callback` | VRF seed of the day |
| Solana / ER | `create_round`, `delegate_round`, `request_seed`, `seed_callback`, `report`, `finish`, `record` | duel rounds: deployed, not used by the app yet |

## Licence

MIT, see [LICENSE](LICENSE). Prices in Draft Night: Pyth Lazer via MagicBlock's pricing oracle; chart candles: Binance
USD-M public market data.

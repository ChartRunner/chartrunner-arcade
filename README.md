# chartrunner-arcade

The on-chain side of the **ChartRunner OS** minigames for MagicBlock's Solana Blitz v11. One Anchor program,
`chartrunner_arcade`, with one module per game. The app is ChartRunner/chartrunner-v2 (private).

**Devnet only. Chart Pts only.** Chart Pts are a `u64` in each player's PDA, not a token: they are earned in the app,
never bought, never paid out, and they only move between players as the result of a match (pot to the winner, stakes
back on a draw, no house cut). `CHART_PTS_CLOSED` in the program pins this.

## Arcade Duel

Two ships, 3 minutes, 3 lives, today's chart scrolling between them as cover. The rules live in
[`crates/duel-core`](crates/duel-core/src/lib.rs), a dependency-free Rust twin of the app's TypeScript engine
(`apps/web/lib/console/duel/engine.ts`). [`test-vectors/duel.json`](test-vectors/duel.json) holds six matches recorded
from the TypeScript engine; `cargo test` replays them step by step in Rust and compares every checkpoint (ships, bullets,
bears, terrain, generator state, result).

| Where | Instruction | What it does | MagicBlock |
| --- | --- | --- | --- |
| Solana | `create_duel(id, stake, terrain)` | opens a match, the creator's stake (10, 25 or 50) moves into it, tops up the crank's rent | |
| Solana | `join_duel` / `cancel_duel` | second player puts in the same stake / creator takes an open match back | |
| Solana | `delegate_duel` | hands the match account to the Ephemeral Rollup | ER delegation |
| ER | `request_seed` → `seed_callback` | VRF value becomes the match seed, the match starts | VRF |
| ER | `schedule_ticks(seed, interval_slots, margin)` | Hydra crank that runs `tick` until 3:00 (+ margin) | Hydra crank |
| ER | `submit_input(bits)` | a player's held keys, signed by the wallet or by its session key | Session Keys |
| ER | `tick` (crank only) | 2 steps (100 ms) of `duel_core::step`; stops by itself at the end | |
| ER | `finish` | commit and undelegate the finished match | commit + undelegate |
| Solana | `settle` | pays the pot to the winner (or back on a draw), counts wins/losses, emits `DuelSettled` | |

Players and the server: `init_player`, `init_config(admin)`, `grant_pts(amount)` (admin only, at most 300 per call: the
server mirrors Chart Pts earned in the app).

### Measured

- `tick` on a busy match (6 bullets, 4 bears, 120 terrain candles): **45,560 compute units** for 2 steps, measured with
  LiteSVM against the SBF build (`tools/cu-probe`, program built with `--features cu-probe`, which only skips the crank
  check). Under the default 200,000 per instruction.
- Program size: 506 KB (`cargo-build-sbf`, Agave 3.1.8, platform tools v1.52).

### Not measured yet (needs a devnet deploy)

- ER slot time on devnet, and with it `interval_slots` for a 100 ms tick.
- VRF callback latency at match start.
- Session key flow end to end with a real wallet (one popup at join, none during the match).

## Build and test

```bash
cargo test                       # rules vs recorded app matches, program unit tests
cargo-build-sbf --manifest-path programs/chartrunner_arcade/Cargo.toml   # Agave 3.1.8 or newer (platform tools v1.52)
```

The lockfile starts from MagicBlock's crank-counter example (Anchor 1.0.2, SDK at the same git revision): newer
Anchor releases pull crates that the platform tools' Cargo cannot parse yet.

### Measure `tick`

```bash
cargo test -p chartrunner_arcade -- --ignored dump_probe_account
cargo-build-sbf --manifest-path programs/chartrunner_arcade/Cargo.toml --features cu-probe --sbf-out-dir target/probe
cd tools/cu-probe && cargo +1.97.1 run --release -- ../../target/probe/chartrunner_arcade.so ../../target/duel-probe.bin ../../target/duel-probe.json
```

Never deploy a `cu-probe` build.

## Deploy (devnet, by a person)

The program id in `declare_id!` and `Anchor.toml` is a placeholder. Before the first deploy: `anchor keys sync` (writes the
id of `target/deploy/chartrunner_arcade-keypair.json`), build, `solana program deploy --url devnet`. Then
`init_config` with the server's admin key. Keypairs are never committed.

## Daily boards (board.rs)

"Server prüft, Chain zählt" (Julian, 16.12.2026): the app server replays every run as today and only then writes the
verified result into a board PDA per app and UTC day (`["board", app u8, YYYYMMDD u32 le]`, top 20, one place per
player, `lower_wins` for time boards).

```text
base layer: open_board (admin) → delegate_board (admin, validator commits every commit_frequency_ms)
ER:         submit_scores (admin = the app's scorer key, after the replay) … close_board (after the UTC day: commit + undelegate)
```

Players are `sha256("chartrunner-arcade:player:" + app user id)`, so nobody needs a wallet and no user id is public; the
app maps the hash back to a name. Boards hold scores, no Chart Pts and nothing of value.

Test vectors for the app's encoder: `test-vectors/board.json`, written by
`cd tools/cu-probe && cargo +1.97.1 run --release --bin board -- ../../target/deploy/chartrunner_arcade.so ../../test-vectors/board.json`
(LiteSVM: init_config 6,478 CU, open_board 8,989 CU, submit_scores 7,112 / 7,151 CU, a stranger's write is refused).
The periodic commit comes from the delegation's `commit_frequency_ms` instead of a Hydra crank: a crank-run commit needs a
delegated payer plus the magic fee vault, which cannot be tested outside a live ER.

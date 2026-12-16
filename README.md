# chartrunner-arcade

The on-chain side of the **ChartRunner OS** minigames for MagicBlock's Solana Blitz v11. One Anchor program,
`chartrunner_arcade`, with one module per game. The app is ChartRunner/chartrunner-v2 (private).

**Devnet only. Chart Pts only.** Chart Pts are a `u64` in each player's PDA, not a token: they are earned in the app,
never bought, never paid out, never moved between players. `CHART_PTS_CLOSED` in the program pins this.

## Arcade Duel (chart-scene rounds)

Since the plan of 16.12. the duel is a round on today's chart against two NPC runner bots: the bots and the shooting
run in the app (`apps/web/lib/console/duel`). The chain gives a round a fair seed and a record. The earlier standalone
shooter referee (duel-core, stakes, Hydra tick) is gone with the playfield it judged.

| Where | Instruction | What it does | MagicBlock |
| --- | --- | --- | --- |
| Solana | `create_round(id)` | a new round of the player | |
| Solana | `delegate_round(id)` | hands the round to the Ephemeral Rollup | ER delegation |
| ER | `request_seed` → `seed_callback` | VRF value becomes the round's seed (the app spawns its bots from it), the 3:00 start | VRF |
| ER | `report(bots_down, hits_given, hits_taken)` | the player's result, by wallet or session key, within 3:00 + 60 s | Session Keys |
| ER | `finish` | commit and undelegate (after the report, or expired after the time) | commit + undelegate |
| Solana | `record` | counts rounds and wins on the player account, emits `DuelRecorded` | |

A round is **practice**: the result is self-reported, so it never moves Chart Pts and never reaches a board.

Players and the server: `init_player`, `init_config(admin)`, `grant_pts(amount)` (admin only, at most 300 per call: the
server mirrors Chart Pts earned in the app).

## Build and test

```bash
cargo test
cargo-build-sbf --tools-version v1.54 --arch v3 --manifest-path programs/chartrunner_arcade/Cargo.toml
solana program deploy target/deploy/chartrunner_arcade.so --program-id <program.json> -k <deployer.json> -u devnet   # CLI 4.5 or newer
```

Devnet (Agave 4.x) accepts only SBPF v3 for new deployments (SIMD-0500 disables v0, v1 and v2), and only platform tools
v1.54+ ship the `sbpfv3` target. CLI 3.x cannot parse a v3 ELF; use the 4.5 CLI to deploy.

The lockfile starts from MagicBlock's crank-counter example (Anchor 1.0.2, SDK at the same git revision): newer
Anchor releases pull crates that the platform tools' Cargo cannot parse yet.

Devnet program id: `hfWG7Ci2XjF9ywAZKdv2HqnwYsMV3xDxxoeeTUqZCVP` (deployed 16.12.2026, 419,024 bytes, SBPF v3; config admin
`76ecKf5hFRbGDHnzV9pyoS1pEh2MkyRBf6mgcQ847vum`).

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
(LiteSVM: init_config 6,478 CU, open_board 9,274 CU, submit_scores 7,392 / 7,431 CU, a stranger's write is refused).
The periodic commit comes from the delegation's `commit_frequency_ms` instead of a Hydra crank: a crank-run commit needs a
delegated payer plus the magic fee vault, which cannot be tested outside a live ER.

## License

MIT, see [LICENSE](LICENSE).

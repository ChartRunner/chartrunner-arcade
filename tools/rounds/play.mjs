// Plays one whole SIM round against a real chain and rollup, then checks it from the outside: the fingerprint is worked out
// again from the rollup's transactions, and the log goes to a file that `more_rounds` can play again.
//
//   HOST=<keypair.json> node play.mjs [--players 8] [--seconds 120] [--mode 0|1|2] [--orders 2] [--no-clock] [--out round.jsonl]
//   HOST=<keypair.json> node play.mjs --close <id>      gives the rent back, a day after the round or at once if it was void
//   Devnet by default. A local chain: BASE=http://127.0.0.1:8899 ROLLUP=http://127.0.0.1:7799
//
// Test money only: it refuses to run on mainnet. The players are throwaway keys that live in this process.
import { writeFileSync } from "node:fs";
import { Chain, b58, innerCalls, ix, le, newKey, pda, readKey, sha, sleep, u8, unb58 } from "./chain.mjs";

const arg = (name, or) => Number(process.argv[process.argv.indexOf(`--${name}`) + 1 || 1e9] ?? or);
const [players, seconds, mode, orders] = [arg("players", 8), arg("seconds", 120), arg("mode", 0), arg("orders", 2)];
const out = process.argv.includes("--out") ? process.argv[process.argv.indexOf("--out") + 1] : null;
const clocked = !process.argv.includes("--no-clock");
const base = new Chain(process.env.BASE ?? "https://api.devnet.solana.com", 1000);
const er = new Chain(process.env.ROLLUP ?? "https://devnet.magicblock.app");
if ((await base.rpc("getGenesisHash")) === "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d") throw new Error("mainnet: no");

const PROGRAM = "EJs3U3VfnUs1nYHGNeEVCx12jCCbryiF1wr9Rnag89qk";
const [SYSTEM, DLP, MAGIC, CONTEXT, VAULT, HYDRA] = ["11111111111111111111111111111111", "DELeGGvXpWV2fqJUhqcF5ZSYMS4JTLjteaAMARRSaeSh", "Magic11111111111111111111111111111111111111", "MagicContext1111111111111111111111111111111", "MagicVau1t999999999999999999999999999999999", "eHyd5BU8QffvHi4GnXwxrK4WpS7pM2x9UGKHBWii7mf"];
const FEEDS = ["71wtTRDY8Gxgw56bXFt2oc6qeAbTxzStdNiC425Z51sr", "5vaYr1hpv8yrSpu8w3K95x22byYxUJCCNCSYJtqVWPvG", "ENYwebBThHzmzwPLAQvCucUTsjyfBSZdD9ViXksS4jPu", "CxEkVoCUwSAprvAhdWRPH63JeioQVNDtyZYEMRXuLu6x", "Gi5NTTpv9bzBQTgjKyqczJPtSbH1ojebLFgRrP3JKZYZ", "BYcDWZKZcGo8y3252xkK9ZrLoRoeMFaixWD6SoeW12fs", "7PSQntC3hQvRPxQLgQTMtMM8U6JDFttmzBow3fT57tQT", "4vNPKfsD743Qixa993s4woso36m69H3uuqcnj6GMdH7x"];
const ERRORS = "BadPlan OtherPlan Started Full AlreadySeated NotInvited TooEarly TooFew NotLive NotOver NoSuchSeat NotYourSeat WrongFeed BadClock NotPlaying BadOrder NoPrice Leverage NothingToReduce TooSmall Balance TooManyOrders".split(" ");
/** Decimals of price and size together, less the six of money. */
const UNIT = [10, 10, 8, 8, 6, 8, 8, 6];
const call = (name, accounts, ...data) => ix(PROGRAM, accounts, sha(`global:${name}`).subarray(0, 8), ...data);
const EVENTS = pda(PROGRAM, "__event_authority");
const feeds = [[EVENTS], [PROGRAM], ...FEEDS.map((f) => [f])];

const [SEATS, SEAT] = [234, 311];
const STATUS = ["open", "live", "ended", "void"];
const MODES = ["on_time", "profit_race", "last_man_standing"];
const wide = (d, o) => BigInt.asIntN(128, (d.readBigUInt64LE(o + 8) << 64n) | d.readBigUInt64LE(o));
function read(d) {
  const at = (o) => Number(d.readBigInt64LE(o));
  return {
    ...{ mode: d[83], lineBps: d.readUInt16LE(84), maxLeverage: d[86], count: d[88], status: STATUS[d[89]] },
    ...{ startsAt: at(90), endsAt: at(98), endedAt: at(106), lastAt: at(114), maxGap: d.readUInt32LE(130), beats: d.readUInt32LE(134) },
    known: Array.from({ length: 8 }, (_, i) => d.readBigUInt64LE(138 + 8 * i)),
    log: d.subarray(202, 234).toString("hex"),
    seats: Array.from({ length: d[88] }, (_, i) => {
      const s = d.subarray(SEATS + i * SEAT, SEATS + (i + 1) * SEAT);
      return { head: s.subarray(0, 65), place: s[65], orders: s.readUInt16LE(66), trades: s.readUInt16LE(68), status: ["in", "out", "finished"][s[74]], fallBps: s.readUInt32LE(75), balance: wide(s, 79) };
    }),
  };
}

const t0 = Date.now();
const say = (...x) => console.log(((Date.now() - t0) / 1000).toFixed(1).padStart(6), ...x);
const host = readKey(process.env.HOST);
const before = (await base.account(host.address))?.lamports ?? 0;
say(`host ${host.address}, ${before / 1e9} test SOL`);
if (process.argv.includes("--close")) {
  const round = pda(PROGRAM, "round", unb58(host.address), le(arg("close"), 8));
  say("close", await base.send(host, [call("close_round", [[host.address, "ws"], [round, "w"]])]));
  process.exit(0);
}
const { identity } = await er.rpc("getIdentity");
const now = Math.floor(Date.now() / 1000);
const number = Date.now();
const id = le(number, 8);
const [start, end] = [now + 20 + 3 * players, now + 20 + 3 * players + seconds];
const round = pda(PROGRAM, "round", unb58(host.address), id);
const clock = pda(HYDRA, "crank", unb58(round), Buffer.alloc(32));
const line = [0, 100, 100][mode];

const plan = Buffer.concat([u8(mode), le(line, 2), u8(50, players, 0), le(start, 8), le(end, 8), unb58(identity)]);
say(`round ${round}, id ${number}`);
say("open", await base.send(host, [call("open_round", [[host.address, "ws"], [round, "w"], [SYSTEM]], id, plan)]));
const team = Array.from({ length: players }, () => ({ wallet: newKey(), play: newKey() }));
for (const [i, p] of team.entries()) await base.send(host, [call("join_round", [[p.wallet.address, "s"], [round, "w"], [PROGRAM]], unb58(p.play.address), u8(i % 2), plan)], [p.wallet]);
const of = (seed, program) => pda(program, seed, unb58(round));
say("delegate", await base.send(host, [call("delegate_round", [[host.address, "ws"], [of("buffer", PROGRAM), "w"], [of("delegation", DLP), "w"], [of("delegation-metadata", DLP), "w"], [round, "w"], [PROGRAM], [DLP], [SYSTEM]], unb58(host.address), id)], [], { limit: 300_000 }));
const size = (await base.account(round)).data.length;

while ((await er.account(round))?.owner !== PROGRAM) await sleep(200);
say("on the rollup");
// The play key pays the rollup's fee, which is nothing: a player's wallet isn't needed after the seat was taken.
if (clocked) say("clock", await er.send(team[0].play, [call("start_clock", [[round, "w"], [clock, "w"], [VAULT, "w"], [MAGIC], [HYDRA]])]));
const tick = () => er.send(team[0].play, [call("tick", [[round, "w"], ...feeds])], [], { limit: 600_000 });

let last = null;
const waits = [];
const refused = new Map();
let [filled, took] = [0, []];
const watch = (async () => {
  // Half a minute more than the round: then its clock has died.
  while (Date.now() / 1000 < end + 30) {
    const a = await er.account(round, "processed").catch(() => null);
    if (a?.owner !== PROGRAM) {
      await sleep(500);
      continue;
    }
    const r = read(a.data);
    if (last?.r.beats && r.beats !== last.r.beats) waits.push(Date.now() - last.at);
    if (!last || r.beats !== last.r.beats) last = { r, at: Date.now() };
    last.r = r;
    if (r.status !== "live") return;
    await sleep(100);
  }
})();
const trade = async (seat) => {
  const levs = FEEDS.map(() => 1 + Math.floor(Math.random() * 50));
  while (Date.now() / 1000 < start + 1) await sleep(100);
  while (Date.now() / 1000 < end - 2 && last?.r.status === "live") {
    const m = Math.floor(Math.random() * 8);
    const price = last.r.known[m];
    if (price > 0n) {
      const qty = (BigInt(Math.floor(2e8 + Math.random() * 1e9)) * BigInt(levs[m]) * 10n ** BigInt(UNIT[m])) / price / 4n;
      const at = Date.now();
      try {
        await er.send(team[seat].play, [call("order", [[team[seat].play.address, "s"], [round, "w"], ...feeds], u8(seat, m, Math.random() < 0.5 ? 1 : 0), le(qty, 8), u8(levs[m], 0))], [], { limit: 1_400_000 });
        filled++;
        took.push(Date.now() - at);
      } catch (e) {
        const why = ERRORS[Number(/0x(17\w\w)/.exec(e.message)?.[0]) - 6000] ?? e.message.slice(0, 160);
        refused.set(why, (refused.get(why) ?? 0) + 1);
      }
    }
    await sleep(Math.random() * 2000 * (seconds / orders / 60));
  }
};
/** Without the clock anyone may beat, here the first player. */
const beat = async () => {
  while (!clocked && last?.r.status !== "ended" && Date.now() / 1000 < end + 30) {
    if (Date.now() / 1000 > start) await tick().catch(() => {});
    await sleep(1000);
  }
};
await Promise.all([watch, beat(), ...team.map((_, i) => trade(i))]);
const q = (a, p) => [...a].sort((x, y) => x - y)[Math.min(a.length - 1, Math.floor(p * a.length))];
say(`${last.r.status}: ${last.r.beats} beats, longest wait between complete ones ${last.r.maxGap} s; seen here: median ${q(waits, 0.5)} ms, longest ${q(waits, 1)} ms`);
say(`${filled} orders filled, median ${q(took, 0.5)} ms, slowest ${q(took, 1)} ms; refused: ${JSON.stringify(Object.fromEntries(refused))}`);
if (last.r.status === "live") throw new Error("the round did not end by itself: anybody may send a tick, then release_round");

const entries = [];
const seen = new Set();
const tags = Object.fromEntries(["Beat", "Ordered"].map((n) => [sha(`event:${n}`).subarray(0, 8).toString("hex"), n]));
for (let before; ; ) {
  const page = await er.rpc("getSignaturesForAddress", round, { limit: 1000, ...(before && { before }) });
  for (let i = 0; i < page.length; i += 20) {
    const txs = await Promise.all(page.slice(i, i + 20).filter((s) => !s.err && !seen.has(s.signature)).map((s) => (seen.add(s.signature), er.transaction(s.signature))));
    // Only the program itself can sign for EVENTS, so nobody else can slip an entry in.
    for (const c of txs.flatMap(innerCalls)) {
      if (c.program !== PROGRAM || c.accounts[0] !== EVENTS) continue;
      const d = c.data.subarray(8);
      const tag = tags[d.subarray(0, 8).toString("hex")];
      if (!tag || b58(d.subarray(8, 40)) !== round) continue;
      if (tag === "Beat") entries.push({ n: d.readUInt32LE(40), order: 0, at: Number(d.readBigInt64LE(44)), marks: Array.from({ length: 8 }, (_, k) => d.readBigUInt64LE(52 + 8 * k)) });
      else entries.push({ n: d.readUInt32LE(40), order: 1, seat: d[44], market: d[45], short: d[46] === 1, qty: d.readBigUInt64LE(47), leverage: d[55], reduceOnly: d[56] === 1 });
    }
  }
  if (page.length < 1000) break;
  before = page.at(-1).signature;
}
entries.sort((a, b) => a.n - b.n || a.order - b.order);

// An account that isn't there can't be writable on the rollup.
const ticking = (await er.account(clock))?.data.length > 0;
say("release", await er.send(host, [call("release_round", [[host.address, "ws"], [round, "w"], [clock, ticking ? "w" : ""], [VAULT, "w"], [HYDRA], [MAGIC], [CONTEXT, "w"]])], [], { limit: 300_000 }));
let back;
for (const until = Date.now() + 90_000; (back = await base.account(round)).owner !== PROGRAM; await sleep(500)) if (Date.now() > until) throw new Error("the round did not come back to Solana");
const r = read(back.data);
say(`back on Solana: ${r.status}, ${size} bytes`);

let log = sha("chartrunner-round:1", unb58(round), u8(r.mode, r.maxLeverage, r.count), le(r.lineBps, 2), le(r.startsAt, 8), le(r.endsAt, 8));
for (const s of r.seats) log = sha(log, s.head);
for (const e of entries) log = e.order ? sha(log, u8(1, e.seat, e.market, e.short ? 1 : 0, e.leverage, e.reduceOnly ? 1 : 0), le(e.qty, 8)) : sha(log, u8(0), le(e.at, 8), ...e.marks.map((m) => le(m, 8)));
const same = log.toString("hex") === r.log;
say(`fingerprint from ${entries.length} entries of the rollup: ${same ? "the same" : "DIFFERENT"}`);
for (const [i, s] of [...r.seats.entries()].sort((a, b) => a[1].place - b[1].place).slice(0, 5)) say(`  place ${s.place}: seat ${i}, ${Number(s.balance) / 1e6} play USDC, ${s.orders} orders, ${s.status}`);
say(`spent so far: ${(before - (await base.account(host.address)).lamports) / 1e9} test SOL (the round's rent comes back with --close ${number})`);
if (out)
  writeFileSync(out, `${JSON.stringify({ mode: MODES[r.mode], lineBps: r.lineBps, maxLeverage: r.maxLeverage, seats: r.count, start: r.startsAt, length: r.endsAt - r.startsAt, log: entries.map((e) => (e.order ? [e.seat, e.market, e.short, `${e.qty}`, e.leverage, e.reduceOnly, "ok"] : [e.at - r.startsAt, ...e.marks.map((m) => (m ? `${m}` : null))])), endedAt: r.endedAt, beats: r.beats, maxGap: r.maxGap, results: r.seats.map((s) => [s.place, `${s.balance}`, s.fallBps, s.trades, s.status, s.orders]) })}\n`);
if (!same) process.exit(1);

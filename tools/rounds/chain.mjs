// Just enough Solana for play.mjs, on Node alone: keys, addresses, transactions, JSON-RPC.
import { createHash, createPrivateKey, createPublicKey, randomBytes, sign } from "node:crypto";
import { readFileSync } from "node:fs";

const ABC = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
export function b58(bytes) {
  let n = BigInt(`0x${Buffer.from(bytes).toString("hex") || "0"}`);
  let s = "";
  for (; n > 0n; n /= 58n) s = ABC[Number(n % 58n)] + s;
  for (const b of bytes) if (b === 0) s = `1${s}`; else break;
  return s;
}
export function unb58(s) {
  let n = 0n;
  for (const c of s) n = n * 58n + BigInt(ABC.indexOf(c));
  return Buffer.from(n.toString(16).padStart(64, "0"), "hex");
}
/** Any length, unlike `unb58`, which is for keys. */
function bytes58(s) {
  const zeros = /^1*/.exec(s)[0].length;
  let n = 0n;
  for (const c of s) n = n * 58n + BigInt(ABC.indexOf(c));
  const hex = n ? n.toString(16) : "";
  return Buffer.concat([Buffer.alloc(zeros), Buffer.from(hex.length % 2 ? `0${hex}` : hex, "hex")]);
}
export const sha = (...parts) => parts.reduce((h, p) => h.update(p), createHash("sha256")).digest();

// The seed never leaves this file: `keyFrom` keeps it in a KeyObject.
function keyFrom(seed) {
  const secret = createPrivateKey({ key: Buffer.concat([Buffer.from("302e020100300506032b657004220420", "hex"), seed]), format: "der", type: "pkcs8" });
  const pub = createPublicKey(secret).export({ format: "der", type: "spki" }).subarray(-32);
  return { secret, address: b58(pub) };
}
export const newKey = () => keyFrom(randomBytes(32));
export function readKey(file) {
  try {
    return keyFrom(Buffer.from(JSON.parse(readFileSync(file, "utf8")).slice(0, 32)));
  } catch {
    // Node's own message would quote the file.
    throw new Error("HOST has to name a Solana key file");
  }
}

const P = 2n ** 255n - 19n;
const mod = (x) => ((x % P) + P) % P;
function pow(b, e) {
  let r = 1n;
  for (b = mod(b); e > 0n; e >>= 1n, b = mod(b * b)) if (e & 1n) r = mod(r * b);
  return r;
}
const D = mod(-121665n * pow(121666n, P - 2n));
/** Is there a point with this y? An address of a program must not be one. */
function onCurve(bytes) {
  const y = BigInt(`0x${Buffer.from(bytes).reverse().toString("hex")}`) & (2n ** 255n - 1n);
  const [u, v] = [mod(y * y - 1n), mod(D * y * y + 1n)];
  const x2 = mod(u * pow(v, P - 2n));
  return x2 === 0n || pow(x2, (P - 1n) / 2n) === 1n;
}
export function pda(program, ...seeds) {
  for (let bump = 255; bump >= 0; bump--) {
    const h = sha(...seeds, Buffer.from([bump]), unb58(program), "ProgramDerivedAddress");
    if (!onCurve(h)) return b58(h);
  }
  throw new Error("no address");
}

export const u8 = (...x) => Buffer.from(x);
export const le = (n, bytes) => {
  const b = Buffer.alloc(8);
  b.writeBigInt64LE(BigInt.asIntN(64, BigInt(n)));
  return b.subarray(0, bytes);
};
/** Accounts as strings: "w" writable, "s" signs. */
export const ix = (program, accounts, ...data) => ({ program, accounts: accounts.map(([key, flags = ""]) => ({ key, w: flags.includes("w"), s: flags.includes("s") })), data: Buffer.concat(data) });
const short = (n) => (n < 128 ? u8(n) : u8((n & 127) | 128, n >> 7));

function transaction(payer, ixs, signers, blockhash) {
  const all = new Map([[payer.address, { w: true, s: true }]]);
  for (const i of ixs) {
    for (const a of i.accounts) {
      const x = all.get(a.key) ?? { w: false, s: false };
      all.set(a.key, { w: x.w || a.w, s: x.s || a.s });
    }
    if (!all.has(i.program)) all.set(i.program, { w: false, s: false });
  }
  const rank = ([k, x]) => (k === payer.address ? 0 : x.s ? (x.w ? 1 : 2) : x.w ? 3 : 4);
  const keys = [...all].sort((a, b) => rank(a) - rank(b));
  const at = (k) => keys.findIndex(([x]) => x === k);
  const count = (f) => keys.filter(([, x]) => f(x)).length;
  const message = Buffer.concat([
    u8(count((x) => x.s), count((x) => x.s && !x.w), count((x) => !x.s && !x.w)),
    short(keys.length),
    ...keys.map(([k]) => unb58(k)),
    unb58(blockhash),
    short(ixs.length),
    ...ixs.flatMap((i) => [u8(at(i.program)), short(i.accounts.length), u8(...i.accounts.map((a) => at(a.key))), short(i.data.length), i.data]),
  ]);
  const by = new Map([payer, ...signers].map((k) => [k.address, k]));
  const signed = keys.filter(([, x]) => x.s).map(([k]) => sign(null, message, by.get(k).secret));
  return Buffer.concat([short(signed.length), ...signed, message]).toString("base64");
}

/** The accounts a transaction names (legacy, v0 or v1), and what its instructions called: [{ program, accounts, data }]. */
export function innerCalls(tx) {
  const raw = Buffer.from(tx.transaction[0], "base64");
  const size = (o) => (raw[o] < 128 ? [raw[o], o + 1] : [(raw[o] & 127) | (raw[o + 1] << 7), o + 2]);
  let [n, o] = [0, 0];
  if (raw[0] === 129) [n, o] = [raw[41], 42];
  else {
    const [signatures, at] = size(0);
    const message = at + 64 * signatures;
    [n, o] = size(message + (raw[message] & 128 ? 4 : 3));
  }
  const keys = Array.from({ length: n }, (_, i) => b58(raw.subarray(o + 32 * i, o + 32 * i + 32)));
  keys.push(...(tx.meta.loadedAddresses?.writable ?? []), ...(tx.meta.loadedAddresses?.readonly ?? []));
  return (tx.meta.innerInstructions ?? []).flatMap((x) => x.instructions).map((i) => ({ program: keys[i.programIdIndex], accounts: i.accounts.map((a) => keys[a]), data: bytes58(i.data) }));
}

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export class Chain {
  constructor(url, poll = 100) {
    this.url = url;
    this.poll = poll;
  }
  async rpc(method, ...params) {
    let res;
    // A public RPC asks for patience with 429.
    for (let pause = 1000; ; pause *= 2) {
      res = await fetch(this.url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }), signal: AbortSignal.timeout(15_000) });
      if (res.status !== 429 || pause > 16_000) break;
      await sleep(pause);
    }
    const j = await res.json();
    if (j.error) throw Object.assign(new Error(`${method}: ${j.error.message} ${JSON.stringify(j.error.data?.logs?.slice(-6) ?? j.error.data ?? "")}`), { rpc: j.error });
    return j.result;
  }
  async account(key, commitment = "confirmed") {
    const { value } = await this.rpc("getAccountInfo", key, { encoding: "base64", commitment });
    return value && { owner: value.owner, lamports: value.lamports, data: Buffer.from(value.data[0], "base64") };
  }
  /** Sends and waits for the result. Throws with the program's last log lines when it is refused. */
  async send(payer, ixs, signers = [], { limit = 0, wait = 60_000 } = {}) {
    const list = limit ? [ix("ComputeBudget111111111111111111111111111111", [], u8(2), le(limit, 4)), ...ixs] : ixs;
    const { value } = await this.rpc("getLatestBlockhash", { commitment: "confirmed" });
    const raw = transaction(payer, list, signers, value.blockhash);
    const signature = await this.rpc("sendTransaction", raw, { encoding: "base64", preflightCommitment: "confirmed" });
    for (const end = Date.now() + wait; Date.now() < end; await sleep(this.poll)) {
      const s = (await this.rpc("getSignatureStatuses", [signature])).value[0];
      if (s?.err) throw new Error(`${signature}: ${JSON.stringify(s.err)}`);
      if (s && s.confirmationStatus !== "processed") return signature;
    }
    throw new Error(`${signature}: no answer`);
  }
  async transaction(signature) {
    return this.rpc("getTransaction", signature, { encoding: "base64", commitment: "confirmed", maxSupportedTransactionVersion: 1 });
  }
}

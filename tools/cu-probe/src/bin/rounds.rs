//! cargo +1.97.1 run --release --bin rounds -- <chartrunner_rounds.so>
//! Runs the SIM rounds in LiteSVM: who may do what and when, and what a full table of 32 players with 8 positions each costs.
//! Delegation, the rollup's clock and the way back need the real programs and are played by tools/rounds. Here the round is
//! marked as delegated by hand, and the price feeds are made up. Exits 1 on the first unexpected result.
use litesvm::LiteSVM;
use sha2::{Digest, Sha256};
use solana_account::Account;
use solana_address::Address as Pubkey;
use solana_clock::Clock;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_signer::Signer;
use solana_transaction::Transaction;
use std::str::FromStr;

const NOW: i64 = 1_800_000_000;
const PROGRAM: &str = "EJs3U3VfnUs1nYHGNeEVCx12jCCbryiF1wr9Rnag89qk";
const ORACLE: &str = "PriCems5tHihc6UDXDjzjeawomAwBduWMGAi8ZUjppd";
const FEEDS: [&str; 8] = [
    "71wtTRDY8Gxgw56bXFt2oc6qeAbTxzStdNiC425Z51sr",
    "5vaYr1hpv8yrSpu8w3K95x22byYxUJCCNCSYJtqVWPvG",
    "ENYwebBThHzmzwPLAQvCucUTsjyfBSZdD9ViXksS4jPu",
    "CxEkVoCUwSAprvAhdWRPH63JeioQVNDtyZYEMRXuLu6x",
    "Gi5NTTpv9bzBQTgjKyqczJPtSbH1ojebLFgRrP3JKZYZ",
    "BYcDWZKZcGo8y3252xkK9ZrLoRoeMFaixWD6SoeW12fs",
    "7PSQntC3hQvRPxQLgQTMtMM8U6JDFttmzBow3fT57tQT",
    "4vNPKfsD743Qixa993s4woso36m69H3uuqcnj6GMdH7x",
];
const PRICES: [i64; 8] = [6_200_000_000_000, 210_000_000_000, 9_000_000_000, 3_000_000_000, 14_000_000, 60_000_000_000, 1_100_000_000, 40_000];
/// 100 USDC of each market.
const QTY: [u64; 8] = [161_290, 4_761_904, 1_111_111, 3_333_333, 7_142_857, 166_666, 9_090_909, 2_500_000_000];
// Where things are in the account (programs/chartrunner_rounds: Round, table::Seat).
const STATUS: usize = 89;
const STARTS: usize = 90;
const LAST: usize = 114;
const FULL: usize = 122;
const BEATS: usize = 134;
const KNOWN: usize = 138;
const SEATS: usize = 234;
const SEAT: usize = 311;

fn key(s: &str) -> Pubkey {
    Pubkey::from_str(s).unwrap()
}
fn disc(name: &str) -> Vec<u8> {
    Sha256::digest(format!("global:{name}").as_bytes())[..8].to_vec()
}

struct T {
    svm: LiteSVM,
    program: Pubkey,
}
#[derive(Clone, Copy)]
struct Plan {
    mode: u8,
    line_bps: u16,
    leverage: u8,
    seats: u8,
    invite: bool,
    starts: i64,
    ends: i64,
}
const PLAN: Plan = Plan { mode: 0, line_bps: 0, leverage: 50, seats: 3, invite: false, starts: NOW + 60, ends: NOW + 360 };

impl T {
    fn send(&mut self, ix: Instruction, signers: &[&Keypair]) -> Result<u64, String> {
        let mut limit = vec![2u8];
        limit.extend(1_400_000u32.to_le_bytes());
        let limit = Instruction { program_id: key("ComputeBudget111111111111111111111111111111"), accounts: vec![], data: limit };
        let tx = Transaction::new_signed_with_payer(&[limit, ix], Some(&signers[0].pubkey()), signers, self.svm.latest_blockhash());
        let r = self.svm.send_transaction(tx);
        self.svm.expire_blockhash();
        match r {
            Ok(m) => Ok(m.compute_units_consumed),
            Err(e) => Err(format!("{:?} | {}", e.err, e.meta.logs.iter().filter(|l| l.contains("Error") || l.contains("failed")).cloned().collect::<Vec<_>>().join(" / "))),
        }
    }
    fn ok(&mut self, name: &str, ix: Instruction, signers: &[&Keypair]) -> u64 {
        match self.send(ix, signers) {
            Ok(cu) => {
                println!("ok   {name} ({cu} CU)");
                cu
            }
            Err(e) => fail(&format!("{name}: expected success, got {e}")),
        }
    }
    fn refused(&mut self, name: &str, ix: Instruction, signers: &[&Keypair], needle: &str) {
        match self.send(ix, signers) {
            Ok(_) => fail(&format!("{name}: expected a refusal ({needle}), it went through")),
            Err(e) if e.contains(needle) => println!("ok   {name} refused ({needle})"),
            Err(e) => fail(&format!("{name}: refused, but not with {needle}: {e}")),
        }
    }
    fn wallet(&mut self) -> Keypair {
        let k = Keypair::new();
        self.svm.airdrop(&k.pubkey(), 10_000_000_000).unwrap();
        k
    }
    fn set_time(&mut self, t: i64) {
        let mut c: Clock = self.svm.get_sysvar();
        c.unix_timestamp = t;
        self.svm.set_sysvar(&c);
    }
    fn put(&mut self, k: Pubkey, data: Vec<u8>, owner: Pubkey) {
        self.svm.set_account(k, Account { lamports: 1_000_000_000, data, owner, executable: false, rent_epoch: u64::MAX }).unwrap();
    }
    fn feeds(&mut self, factor: f64, at: i64) {
        for (f, p) in FEEDS.iter().zip(PRICES) {
            let mut b = vec![0u8; 144];
            b[73..81].copy_from_slice(&((p as f64 * factor) as i64).to_le_bytes());
            b[93..101].copy_from_slice(&at.to_le_bytes());
            self.put(key(f), b, key(ORACLE));
        }
    }
    fn data(&self, k: &Pubkey) -> Vec<u8> {
        self.svm.get_account(k).map(|a| a.data).unwrap_or_default()
    }
    fn round(&self, host: &Keypair, id: u64) -> Pubkey {
        Pubkey::find_program_address(&[b"round", host.pubkey().as_ref(), &id.to_le_bytes()], &self.program).0
    }
    fn open(&self, host: &Keypair, id: u64, p: Plan) -> Instruction {
        let mut d = disc("open_round");
        d.extend(id.to_le_bytes());
        d.push(p.mode);
        d.extend(p.line_bps.to_le_bytes());
        d.extend([p.leverage, p.seats, p.invite as u8]);
        d.extend(p.starts.to_le_bytes());
        d.extend(p.ends.to_le_bytes());
        d.extend([7u8; 32]);
        let accounts = vec![AccountMeta::new(host.pubkey(), true), AccountMeta::new(self.round(host, id), false), AccountMeta::new_readonly(key("11111111111111111111111111111111"), false)];
        Instruction { program_id: self.program, accounts, data: d }
    }
    fn join(&self, round: Pubkey, player: &Keypair, play: &Pubkey, kind: u8, host: Option<&Keypair>) -> Instruction {
        let mut d = disc("join_round");
        d.extend(play.to_bytes());
        d.push(kind);
        let host = host.map_or(AccountMeta::new_readonly(self.program, false), |h| AccountMeta::new_readonly(h.pubkey(), true));
        Instruction { program_id: self.program, accounts: vec![AccountMeta::new_readonly(player.pubkey(), true), AccountMeta::new(round, false), host], data: d }
    }
    fn delegate(&self, payer: &Keypair, host: &Keypair, id: u64) -> Instruction {
        let dlp = key("DELeGGvXpWV2fqJUhqcF5ZSYMS4JTLjteaAMARRSaeSh");
        let round = self.round(host, id);
        let mut d = disc("delegate_round");
        d.extend(host.pubkey().to_bytes());
        d.extend(id.to_le_bytes());
        let pda = |seed: &[u8], p: &Pubkey| Pubkey::find_program_address(&[seed, round.as_ref()], p).0;
        let accounts = vec![
            AccountMeta::new(payer.pubkey(), true),
            AccountMeta::new(pda(b"buffer", &self.program), false),
            AccountMeta::new(pda(b"delegation", &dlp), false),
            AccountMeta::new(pda(b"delegation-metadata", &dlp), false),
            AccountMeta::new(round, false),
            AccountMeta::new_readonly(self.program, false),
            AccountMeta::new_readonly(dlp, false),
            AccountMeta::new_readonly(key("11111111111111111111111111111111"), false),
        ];
        Instruction { program_id: self.program, accounts, data: d }
    }
    fn with_feeds(&self, mut accounts: Vec<AccountMeta>, data: Vec<u8>) -> Instruction {
        accounts.extend(FEEDS.iter().map(|f| AccountMeta::new_readonly(key(f), false)));
        Instruction { program_id: self.program, accounts, data }
    }
    fn tick(&self, round: Pubkey) -> Instruction {
        self.with_feeds(vec![AccountMeta::new(round, false)], disc("tick"))
    }
    fn order(&self, round: Pubkey, signer: &Keypair, seat: u8, market: u8, short: bool, qty: u64, leverage: u8, reduce: bool) -> Instruction {
        let mut d = disc("order");
        d.extend([seat, market, short as u8]);
        d.extend(qty.to_le_bytes());
        d.extend([leverage, reduce as u8]);
        self.with_feeds(vec![AccountMeta::new_readonly(signer.pubkey(), true), AccountMeta::new(round, false)], d)
    }
    fn close(&self, round: Pubkey, host: &Keypair) -> Instruction {
        Instruction { program_id: self.program, accounts: vec![AccountMeta::new(host.pubkey(), true), AccountMeta::new(round, false)], data: disc("close_round") }
    }
    /// What `delegate_round` writes, without the delegation (and without the first fingerprint).
    fn make_live(&mut self, round: Pubkey) {
        let mut d = self.data(&round);
        d[STATUS] = 1;
        let starts: [u8; 8] = d[STARTS..STARTS + 8].try_into().unwrap();
        d[LAST..LAST + 8].copy_from_slice(&starts);
        d[FULL..FULL + 8].copy_from_slice(&starts);
        self.put(round, d, self.program);
    }
    fn expect(&self, name: &str, yes: bool) {
        if !yes {
            fail(name);
        }
        println!("ok   {name}");
    }
    /// A table of 32 with 8 positions each, half of them short, everything filled through real orders.
    fn full_table(&mut self, host: &Keypair, id: u64, mode: u8, line_bps: u16) -> (Pubkey, Vec<Keypair>, u64) {
        self.set_time(NOW);
        self.feeds(1.0, NOW + 60);
        let round = self.round(host, id);
        self.send(self.open(host, id, Plan { mode, line_bps, seats: 32, ..PLAN }), &[host]).unwrap();
        let keys: Vec<Keypair> = (0..32).map(|_| self.wallet()).collect();
        for k in &keys {
            self.send(self.join(round, k, &k.pubkey(), 0, None), &[k]).unwrap();
        }
        self.make_live(round);
        self.set_time(NOW + 60);
        let mut most = 0;
        for (i, k) in keys.iter().enumerate() {
            for m in 0..8 {
                let ix = self.order(round, k, i as u8, m, m % 2 == 1, QTY[m as usize], 50, false);
                most = most.max(self.send(ix, &[k]).unwrap());
            }
        }
        (round, keys, most)
    }
}
fn fail(what: &str) -> ! {
    println!("FAIL {what}");
    std::process::exit(1)
}
fn u32_at(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}

fn main() {
    let so = std::env::args().nth(1).expect("path of chartrunner_rounds.so");
    let mut t = T { svm: LiteSVM::new(), program: key(PROGRAM) };
    t.svm.add_program_from_file(t.program, &so).unwrap();
    t.set_time(NOW);
    let host = t.wallet();
    let (ann, bob, cat, eve) = (t.wallet(), t.wallet(), t.wallet(), t.wallet());
    let play = t.wallet();

    for (name, p) in [
        ("a line without a mode for it", Plan { line_bps: 100, ..PLAN }),
        ("a race without a line", Plan { mode: 1, ..PLAN }),
        ("a knock-out at 100 %", Plan { mode: 2, line_bps: 10_000, ..PLAN }),
        ("leverage 0", Plan { leverage: 0, ..PLAN }),
        ("leverage 51", Plan { leverage: 51, ..PLAN }),
        ("one seat", Plan { seats: 1, ..PLAN }),
        ("a start in the past", Plan { starts: NOW, ..PLAN }),
        ("a start in two days", Plan { starts: NOW + 172_800, ends: NOW + 173_000, ..PLAN }),
        ("119 seconds", Plan { ends: NOW + 179, ..PLAN }),
        ("over an hour", Plan { ends: NOW + 3_661, ..PLAN }),
        ("an end at the last number", Plan { ends: i64::MIN, ..PLAN }),
    ] {
        t.refused(name, t.open(&host, 1, p), &[&host], "BadPlan");
    }
    t.refused("33 seats", t.open(&host, 1, Plan { seats: 33, ..PLAN }), &[&host], "failed");
    t.ok("open_round, 3 seats", t.open(&host, 1, PLAN), &[&host]);
    t.ok("open_round, 32 seats", t.open(&host, 2, Plan { seats: 32, invite: true, ..PLAN }), &[&host]);
    let (r, r2) = (t.round(&host, 1), t.round(&host, 2));
    t.expect("a full table can be delegated", t.data(&r2).len() <= 10_240);

    t.refused("delegate with no seats taken", t.delegate(&host, &host, 1), &[&host], "TooFew");
    t.ok("join_round", t.join(r, &ann, &play.pubkey(), 0, None), &[&ann]);
    t.refused("the same wallet again", t.join(r, &ann, &eve.pubkey(), 0, None), &[&ann], "AlreadySeated");
    t.refused("a kind that isn't one", t.join(r, &bob, &bob.pubkey(), 2, None), &[&bob], "BadPlan");
    t.refused("an empty play key", t.join(r, &bob, &Pubkey::new_from_array([0; 32]), 0, None), &[&bob], "BadPlan");
    t.ok("join_round, a bot", t.join(r, &bob, &bob.pubkey(), 1, None), &[&bob]);
    t.ok("join_round, the last seat", t.join(r, &cat, &cat.pubkey(), 0, None), &[&cat]);
    t.refused("a fourth of three", t.join(r, &eve, &eve.pubkey(), 0, None), &[&eve], "Full");
    t.refused("no invitation", t.join(r2, &ann, &ann.pubkey(), 0, None), &[&ann], "NotInvited");
    t.refused("invited by somebody else", t.join(r2, &ann, &ann.pubkey(), 0, Some(&eve)), &[&ann, &eve], "NotInvited");
    t.ok("invited by the host", t.join(r2, &ann, &ann.pubkey(), 0, Some(&host)), &[&ann, &host]);
    t.refused("a stranger starts early", t.delegate(&eve, &host, 1), &[&eve], "TooEarly");
    t.refused("somebody else takes the rent", t.close(r2, &eve), &[&eve], "NotInvited");
    t.ok("the host gives up a round that never began", t.close(r2, &host), &[&host]);

    t.feeds(1.0, NOW + 60);
    let before = t.data(&r);
    t.ok("tick before the round is on the rollup", t.tick(r), &[&eve]);
    t.expect("... changes nothing", t.data(&r) == before);
    t.refused("an order before that", t.order(r, &play, 0, 2, false, QTY[2], 5, false), &[&play], "NotLive");
    t.make_live(r);
    let before = t.data(&r);
    t.ok("tick before the start", t.tick(r), &[&eve]);
    t.expect("... changes nothing", t.data(&r) == before);
    t.refused("an order before the start", t.order(r, &play, 0, 2, false, QTY[2], 5, false), &[&play], "NotLive");
    t.refused("a seat after the start", t.join(r, &eve, &eve.pubkey(), 0, None), &[&eve], "Started");
    t.refused("closing a live round", t.close(r, &host), &[&host], "NotOver");

    t.set_time(NOW + 60);
    let mut ix = t.tick(r);
    ix.accounts.swap(1, 2);
    t.refused("feeds in another order", ix, &[&eve], "WrongFeed");
    let mut ix = t.tick(r);
    ix.accounts.pop();
    t.refused("a feed too few", ix, &[&eve], "WrongFeed");
    let mut ix = t.tick(r);
    ix.accounts[3].pubkey = eve.pubkey();
    t.refused("a feed of one's own", ix, &[&eve], "WrongFeed");
    let copy = Keypair::new().pubkey();
    let d = t.data(&r);
    t.put(copy, d, eve.pubkey());
    t.refused("a round of another program", t.tick(copy), &[&eve], "AccountOwnedByWrongProgram");
    t.ok("tick", t.tick(r), &[&eve]);
    let before = t.data(&r);
    t.expect("... is a beat", u32_at(&before, BEATS) == 1 && before[KNOWN..KNOWN + 8] == PRICES[0].to_le_bytes());
    t.ok("tick in the same second", t.tick(r), &[&eve]);
    t.expect("... changes nothing", t.data(&r) == before);

    t.refused("a stranger's order", t.order(r, &eve, 0, 2, false, QTY[2], 5, false), &[&eve], "NotYourSeat");
    t.refused("an order for another seat", t.order(r, &play, 1, 2, false, QTY[2], 5, false), &[&play], "NotYourSeat");
    t.refused("an order for an empty seat", t.order(r, &play, 3, 2, false, QTY[2], 5, false), &[&play], "NoSuchSeat");
    t.refused("a market that isn't there", t.order(r, &play, 0, 8, false, QTY[2], 5, false), &[&play], "BadOrder");
    t.refused("more than the balance", t.order(r, &play, 0, 2, false, QTY[2] * 1000, 5, false), &[&play], "Balance");
    t.refused("leverage 51", t.order(r, &play, 0, 2, false, QTY[2], 51, false), &[&play], "Leverage");
    t.refused("nothing to reduce", t.order(r, &play, 0, 2, false, QTY[2], 5, true), &[&play], "NothingToReduce");
    t.refused("less than 1 USDC", t.order(r, &play, 0, 2, false, 1, 5, false), &[&play], "TooSmall");
    t.expect("refused orders change nothing", t.data(&r) == before);
    t.ok("an order with the play key", t.order(r, &play, 0, 2, false, QTY[2], 5, false), &[&play]);
    t.ok("an order with the wallet", t.order(r, &ann, 0, 2, true, QTY[2], 5, true), &[&ann]);
    t.ok("bob buys with 50x", t.order(r, &bob, 1, 0, false, QTY[0], 50, false), &[&bob]);
    t.set_time(NOW + 63);
    t.refused("an order at a price 3 s old", t.order(r, &play, 0, 2, false, QTY[2], 5, false), &[&play], "NoPrice");
    t.feeds(0.9, NOW + 63);
    t.refused("a position that is gone at this price", t.order(r, &bob, 1, 0, true, QTY[0], 50, true), &[&bob], "NothingToReduce");
    t.ok("tick after the fall", t.tick(r), &[&eve]);
    t.expect("... liquidates bob", t.data(&r)[SEATS + SEAT + 111] == 0);
    t.set_time(NOW + 360);
    t.refused("an order after the end", t.order(r, &play, 0, 2, false, QTY[2], 5, false), &[&play], "NotLive");
    t.ok("the first tick after the end settles", t.tick(r), &[&eve]);
    let d = t.data(&r);
    let place = |i: usize| d[SEATS + i * SEAT + 65];
    t.expect("... cat, ann, bob", d[STATUS] == 2 && [place(2), place(0), place(1)] == [1, 2, 3]);
    t.ok("one more tick", t.tick(r), &[&eve]);
    t.expect("... changes nothing", t.data(&r) == d);
    t.refused("closing it at once", t.close(r, &host), &[&host], "NotOver");
    t.set_time(NOW + 360 + 86_400);
    t.ok("closing it a day later", t.close(r, &host), &[&host]);

    println!("\nA table of 32 with 8 positions each:");
    let (r, _, order) = t.full_table(&host, 3, 0, 0);
    println!("ok   the dearest of 256 orders ({order} CU)");
    t.set_time(NOW + 61);
    let mut most = t.ok("a beat", t.tick(r), &[&eve]);
    t.set_time(NOW + 360);
    most = most.max(t.ok("the end, closing all 256 positions", t.tick(r), &[&eve]));
    let (r, _, _) = t.full_table(&host, 4, 0, 0);
    t.set_time(NOW + 62);
    t.feeds(0.9, NOW + 62);
    most = most.max(t.ok("a beat that liquidates 128 positions", t.tick(r), &[&eve]));
    let (r, _, _) = t.full_table(&host, 5, 2, 100);
    t.set_time(NOW + 62);
    t.feeds(0.2, NOW + 62);
    most = most.max(t.ok("a beat, a knock-out line, and maybe the end in one", t.tick(r), &[&eve]));
    println!("the dearest tick: {most} CU; the round's clock asks for 600,000");
    t.expect("... which is enough", most < 600_000);
}

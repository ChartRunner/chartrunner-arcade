//! What a round does with its seats: beats, orders, the end. The rules of a trade are battle-core's; the order of things is
//! the app's (a beat goes to every seat, an order is a beat and then the order). No accounts and no clock here, so the
//! tests can play whole rounds without a chain.

use crate::{Mode as RoundMode, Round, RoundError, Status, MARKETS};
use anchor_lang::prelude::*;
use battle_core::{Fill, Market, Marks, Mode, Order, Player, Position, Refusal, Rules, Side, Status as Play};
use core::cmp::Ordering;
use solana_sha256_hasher::hashv;

pub const START_BALANCE: u64 = 10_000_000_000;
/// 0.05 % a side stands in for bid and ask, which an index price doesn't have.
pub const SPREAD_PPM: u32 = 500;
pub const FEE_PPM: u32 = 450;
pub const MAX_ORDERS: u16 = 300;

const fn market(price_decimals: u8, qty_decimals: u8) -> Market {
    Market { price_decimals, qty_decimals, fee_ppm: FEE_PPM }
}

/// The markets of a round and the oracle accounts their prices come from. Pinned: anybody can make an account that looks alike.
pub const FEEDS: [(Pubkey, Market); MARKETS] = [
    (pubkey!("71wtTRDY8Gxgw56bXFt2oc6qeAbTxzStdNiC425Z51sr"), market(8, 8)), // BTC
    (pubkey!("5vaYr1hpv8yrSpu8w3K95x22byYxUJCCNCSYJtqVWPvG"), market(8, 8)), // ETH
    (pubkey!("ENYwebBThHzmzwPLAQvCucUTsjyfBSZdD9ViXksS4jPu"), market(8, 6)), // SOL
    (pubkey!("CxEkVoCUwSAprvAhdWRPH63JeioQVNDtyZYEMRXuLu6x"), market(8, 6)),                                     // HYPE
    (pubkey!("Gi5NTTpv9bzBQTgjKyqczJPtSbH1ojebLFgRrP3JKZYZ"), market(8, 4)), // DOGE
    (pubkey!("BYcDWZKZcGo8y3252xkK9ZrLoRoeMFaixWD6SoeW12fs"), market(8, 6)), // BNB
    (pubkey!("7PSQntC3hQvRPxQLgQTMtMM8U6JDFttmzBow3fT57tQT"), market(8, 6)), // LINK
    (pubkey!("4vNPKfsD743Qixa993s4woso36m69H3uuqcnj6GMdH7x"), market(10, 2)), // PEPE
];

/// One player at the table. Stored as plain bytes behind the round, one after the other, so that a beat touches only what it needs
/// and all 32 fit into the 10,240 bytes an account may have to be delegated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seat {
    /// The wallet the seat belongs to.
    pub owner: Pubkey,
    /// The play key: may place orders for this seat in this round, and nothing else.
    pub key: Pubkey,
    /// 0 a person, 1 a bot. What the seat says of itself; nobody can check it here.
    pub kind: u8,
    /// 1 is the winner, equal results share a place. 0 until the end.
    pub place: u8,
    pub orders: u16,
    /// Trades that closed something.
    pub trades: u16,
    /// When the seat went out or finished, in Unix seconds. 0: it is still in.
    pub done_at: u32,
    pub player: Player<MARKETS>,
}

const POSITION: usize = 25;

impl Seat {
    pub const LEN: usize = 111 + MARKETS * POSITION;
    const PLACE: usize = 65;
    const STATUS: usize = 74;

    pub fn new(owner: Pubkey, key: Pubkey, kind: u8, rules: &Rules<MARKETS>) -> Self {
        Seat { owner, key, kind, place: 0, orders: 0, trades: 0, done_at: 0, player: Player::new(rules) }
    }

    pub fn read(b: &[u8]) -> Self {
        let mut r = Reader(b);
        Seat {
            owner: Pubkey::new_from_array(r.take()),
            key: Pubkey::new_from_array(r.take()),
            kind: r.u8(),
            place: r.u8(),
            orders: u16::from_le_bytes(r.take()),
            trades: u16::from_le_bytes(r.take()),
            done_at: u32::from_le_bytes(r.take()),
            player: Player {
                status: play_of(r.u8()),
                fall_bps: u32::from_le_bytes(r.take()),
                balance: i128::from_le_bytes(r.take()),
                peak: i128::from_le_bytes(r.take()),
                positions: core::array::from_fn(|_| {
                    // The sign of the leverage is the side; 0 is no position.
                    let lev = r.u8() as i8;
                    let (qty, cost) = (u64::from_le_bytes(r.take()), u128::from_le_bytes(r.take()));
                    (lev != 0).then_some(Position {
                        side: if lev > 0 { Side::Long } else { Side::Short },
                        qty,
                        cost,
                        leverage: lev.unsigned_abs(),
                    })
                }),
            },
        }
    }

    pub fn write(&self, b: &mut [u8]) {
        let p = &self.player;
        let mut w = Writer(b);
        w.put(self.owner.as_ref());
        w.put(self.key.as_ref());
        w.put(&[self.kind, self.place]);
        w.put(&self.orders.to_le_bytes());
        w.put(&self.trades.to_le_bytes());
        w.put(&self.done_at.to_le_bytes());
        w.put(&[p.status as u8]);
        w.put(&p.fall_bps.to_le_bytes());
        w.put(&p.balance.to_le_bytes());
        w.put(&p.peak.to_le_bytes());
        for x in &p.positions {
            let (lev, qty, cost) = x.map_or((0, 0, 0), |x| {
                // At most 50 (battle_core::MAX_LEVERAGE).
                let lev = x.leverage as i8;
                (if x.side == Side::Long { lev } else { -lev }, x.qty, x.cost)
            });
            w.put(&lev.to_le_bytes());
            w.put(&qty.to_le_bytes());
            w.put(&cost.to_le_bytes());
        }
    }
}

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let (a, rest) = self.0.split_at(N);
        self.0 = rest;
        a.try_into().unwrap()
    }
    fn u8(&mut self) -> u8 {
        self.take::<1>()[0]
    }
}
struct Writer<'a>(&'a mut [u8]);
impl Writer<'_> {
    fn put(&mut self, x: &[u8]) {
        let (a, rest) = core::mem::take(&mut self.0).split_at_mut(x.len());
        a.copy_from_slice(x);
        self.0 = rest;
    }
}
const fn play_of(b: u8) -> Play {
    match b {
        0 => Play::In,
        1 => Play::Out,
        _ => Play::Finished,
    }
}

pub fn rules_of(r: &Round) -> Rules<MARKETS> {
    Rules {
        markets: FEEDS.map(|f| f.1),
        start_balance: START_BALANCE,
        max_leverage: r.max_leverage,
        spread_ppm: SPREAD_PPM,
        mode: match r.mode {
            RoundMode::OnTime => Mode::OnTime,
            RoundMode::ProfitRace => Mode::ProfitRace,
            RoundMode::LastManStanding => Mode::LastManStanding,
        },
        line_bps: r.line_bps as u32,
    }
}

/// The taken seats of a round.
fn taken<'a>(r: &Round, seats: &'a mut [u8]) -> impl Iterator<Item = &'a mut [u8]> {
    seats.chunks_exact_mut(Seat::LEN).take(r.seats as usize)
}
pub fn seat_at<'a>(r: &Round, seats: &'a mut [u8], i: u8) -> Result<&'a mut [u8]> {
    taken(r, seats).nth(i as usize).ok_or(error!(RoundError::NoSuchSeat))
}

/// The fingerprint of everything that decides a round starts here, with the rules and who sits where, and takes in every beat
/// and every order. Whoever has the log can work it out again and compare it with the one on Solana.
pub fn first_log(r: &Round, round: &Pubkey, seats: &[u8]) -> [u8; 32] {
    let mut h = hashv(&[
        b"chartrunner-round:1",
        round.as_ref(),
        &[r.mode as u8, r.max_leverage, r.seats],
        &r.line_bps.to_le_bytes(),
        &r.starts_at.to_le_bytes(),
        &r.ends_at.to_le_bytes(),
    ]);
    for s in seats.chunks_exact(Seat::LEN).take(r.seats as usize) {
        // Owner, play key, kind.
        h = hashv(&[h.as_ref(), &s[..65]]);
    }
    h.to_bytes()
}
fn log(r: &mut Round, entry: &[&[u8]]) {
    let mut all: [&[u8]; 8] = [&[]; 8];
    all[0] = &r.log;
    all[1..=entry.len()].copy_from_slice(entry);
    r.log = hashv(&all).to_bytes();
}

/// New prices for everybody: liquidations, falls, and who crosses the line of the mode.
pub fn beat(r: &mut Round, seats: &mut [u8], at: i64, marks: &Marks<MARKETS>) {
    let rules = rules_of(r);
    for b in taken(r, seats) {
        if b[Seat::STATUS] != Play::In as u8 {
            continue;
        }
        let mut s = Seat::read(b);
        let mut fills = 0u16;
        s.player.tick(&rules, marks, |_| fills = fills.saturating_add(1));
        s.trades = s.trades.saturating_add(fills);
        if s.player.status != Play::In {
            s.done_at = at as u32;
        }
        s.write(b);
    }
    let mut full = true;
    for (known, mark) in r.known.iter_mut().zip(marks) {
        match mark {
            Some(x) => *known = *x,
            None => full = false,
        }
    }
    r.max_gap = r.max_gap.max(gap(r.full_at, at));
    if full {
        r.full_at = at;
    }
    r.last_at = at;
    r.beats = r.beats.saturating_add(1);
    let mut raw = [0u8; 8 * MARKETS];
    for (x, m) in raw.chunks_exact_mut(8).zip(marks) {
        x.copy_from_slice(&m.unwrap_or(0).to_le_bytes());
    }
    log(r, &[&[0], &at.to_le_bytes(), &raw]);
}
fn gap(from: i64, to: i64) -> u32 {
    u32::try_from(to.saturating_sub(from).max(0)).unwrap_or(u32::MAX)
}

/// An order of one seat at the marks of the beat right before it.
pub fn order(r: &mut Round, seats: &mut [u8], seat: u8, o: &Order, marks: &Marks<MARKETS>) -> Result<[Option<Fill>; 2]> {
    let rules = rules_of(r);
    let b = seat_at(r, seats, seat)?;
    let mut s = Seat::read(b);
    require!(s.orders < MAX_ORDERS, RoundError::TooManyOrders);
    let mark = marks.get(o.market).copied().flatten();
    let fills = s.player.order(&rules, o, mark).map_err(refused)?;
    s.orders += 1;
    s.trades = s.trades.saturating_add(fills.iter().flatten().filter(|f| f.realized.is_some()).count() as u16);
    s.write(b);
    log(
        r,
        &[&[1, seat, o.market as u8, o.side as u8, o.leverage, o.reduce_only as u8], &o.qty.to_le_bytes()],
    );
    Ok(fills)
}
fn refused(x: Refusal) -> Error {
    match x {
        Refusal::NotPlaying => error!(RoundError::NotPlaying),
        Refusal::BadOrder => error!(RoundError::BadOrder),
        Refusal::NoPrice => error!(RoundError::NoPrice),
        Refusal::Leverage => error!(RoundError::Leverage),
        Refusal::NothingToReduce => error!(RoundError::NothingToReduce),
        Refusal::TooSmall => error!(RoundError::TooSmall),
        Refusal::Balance => error!(RoundError::Balance),
    }
}

/// True once nothing is left to play for, before the time is up.
pub fn decided(r: &Round, seats: &[u8]) -> bool {
    let count = |x: Play| {
        seats
            .chunks_exact(Seat::LEN)
            .take(r.seats as usize)
            .filter(|b| b[Seat::STATUS] == x as u8)
            .count()
    };
    match r.mode {
        RoundMode::OnTime => false,
        RoundMode::ProfitRace => count(Play::Finished) > 0,
        RoundMode::LastManStanding => count(Play::In) <= 1,
    }
}

type Standing = (Play, i128, u32);
/// Finishers by time, then who is still in by equity, then who went out, the latest first.
fn compare(a: &Standing, b: &Standing) -> Ordering {
    let rank = |s: &Standing| match s.0 {
        Play::Finished => 0,
        Play::In => 1,
        Play::Out => 2,
    };
    rank(a)
        .cmp(&rank(b))
        .then_with(|| match a.0 {
            Play::Finished => a.2.cmp(&b.2),
            Play::Out => b.2.cmp(&a.2),
            Play::In => Ordering::Equal,
        })
        .then_with(|| b.1.cmp(&a.1))
}

/// The end, once: what is open is closed at the last price seen, never at one from after the end, and everybody gets a place.
/// A round without a single beat has no result.
pub fn settle(r: &mut Round, seats: &mut [u8]) -> Result<()> {
    if r.beats == 0 {
        r.status = Status::Void;
        r.ended_at = r.ends_at;
        return Ok(());
    }
    let early = decided(r, seats);
    let rules = rules_of(r);
    let marks: Marks<MARKETS> = r.known.map(Some);
    let mut all = [(Play::Out, 0i128, 0u32); crate::MAX_SEATS];
    for (b, x) in taken(r, seats).zip(all.iter_mut()) {
        let mut s = Seat::read(b);
        let mut fills = 0u16;
        // What is held was bought at a price that has been seen.
        require!(s.player.finish(&rules, &marks, |_| fills = fills.saturating_add(1)), RoundError::NoPrice);
        s.trades = s.trades.saturating_add(fills);
        *x = (s.player.status, s.player.balance, s.done_at);
        s.write(b);
    }
    let all = &all[..r.seats as usize];
    for (b, x) in taken(r, seats).zip(all) {
        b[Seat::PLACE] = 1 + all.iter().filter(|y| compare(y, x) == Ordering::Less).count() as u8;
    }
    if early {
        r.ended_at = r.last_at;
    } else {
        r.ended_at = r.ends_at;
        r.max_gap = r.max_gap.max(gap(r.full_at, r.ends_at));
    }
    r.status = Status::Ended;
    Ok(())
}

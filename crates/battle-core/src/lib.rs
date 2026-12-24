//! The rules of a SIM trading round in whole numbers, for people and bots alike. The app plays the same rules in TypeScript, and
//! both must reach the same result to the last digit: `test-vectors/battle.v1.json` is the contract. Units and rounding are in
//! README.md. No clock, no market data, no allocation, no dependency, and no input makes it panic.
#![no_std]
#![forbid(unsafe_code)]
#![deny(clippy::arithmetic_side_effects)]

mod math;
use math::*;

/// Rates are counted in millionths: 450 is 0.045 %.
const PPM: u128 = 1_000_000;
/// Maintenance margin 0.5 %, as one part in 200.
const MAINT: u32 = 200;
/// The smallest trade that opens or adds: 1 USDC. Money is counted in millionths of a USDC.
pub const MIN_OPEN: u128 = 1_000_000;
pub const MAX_LEVERAGE: u8 = 50;
const MONEY_DECIMALS: u8 = 6;
const MAX_I64: u64 = i64::MAX as u64;
const BPS: i128 = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Long,
    Short,
}
impl Side {
    pub const fn other(self) -> Self {
        match self {
            Side::Long => Side::Short,
            Side::Short => Side::Long,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    OnTime,
    ProfitRace,
    LastManStanding,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    In,
    Out,
    Finished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Market {
    /// Decimals of a price and of a size on this market.
    pub price_decimals: u8,
    pub qty_decimals: u8,
    pub fee_ppm: u32,
}
impl Market {
    /// What price x size is divided by to get money. 1 to 10^24 for rules that are `valid`.
    fn unit(&self) -> u128 {
        let e = self
            .price_decimals
            .saturating_add(self.qty_decimals)
            .saturating_sub(MONEY_DECIMALS);
        10u128.pow(if e > 24 { 24 } else { e as u32 })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules<const M: usize> {
    pub markets: [Market; M],
    pub start_balance: u64,
    pub max_leverage: u8,
    /// Added to the price of a buy, taken off the price of a sell.
    pub spread_ppm: u32,
    pub mode: Mode,
    /// ProfitRace: the gain that finishes. LastManStanding: the loss that knocks out. In basis points of the start.
    pub line_bps: u32,
}
impl<const M: usize> Rules<M> {
    /// Check this once, when a round is made: the calculation is exact only for rules that pass.
    pub fn valid(&self) -> bool {
        self.start_balance > 0
            && self.start_balance <= MAX_I64
            && (1..=MAX_LEVERAGE).contains(&self.max_leverage)
            && (self.spread_ppm as u128) < PPM
            && match self.mode {
                Mode::OnTime => true,
                Mode::ProfitRace => self.line_bps > 0,
                Mode::LastManStanding => (1..BPS as u32).contains(&self.line_bps),
            }
            && self.markets.iter().all(|m| {
                let d = m.price_decimals.saturating_add(m.qty_decimals);
                (MONEY_DECIMALS..=MONEY_DECIMALS + 24).contains(&d) && m.fee_ppm as u128 <= PPM
            })
    }
}

/// An open position. `cost` is the exact sum of price x size of what is held, so nothing is lost to a rounded average entry
/// (cost / qty). The margin is cost / leverage and isn't stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub side: Side,
    pub qty: u64,
    pub cost: u128,
    pub leverage: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Player<const M: usize> {
    /// Includes the margin of open positions, not their unrealized result.
    pub balance: i128,
    /// One slot per market of the rules.
    pub positions: [Option<Position>; M],
    pub status: Status,
    /// The highest equity seen, and the largest fall from such a high, rounded up to a basis point.
    pub peak: i128,
    pub fall_bps: u32,
}

/// One mark per market. None, or 0: no price right now.
pub type Marks<const M: usize> = [Option<u64>; M];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Open,
    Add,
    Reduce,
    Close,
    Liquidation,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fill {
    pub market: usize,
    pub side: Side,
    pub qty: u64,
    /// Of a liquidation: the mark that triggered it.
    pub price: u64,
    pub fee: i128,
    /// Before fees; None where nothing was closed.
    pub realized: Option<i128>,
    pub kind: Kind,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Order {
    pub market: usize,
    pub side: Side,
    pub qty: u64,
    pub leverage: u8,
    /// Only ever shrinks what is open on the other side; a larger size is cut to the position.
    pub reduce_only: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NotPlaying,
    BadOrder,
    NoPrice,
    Leverage,
    NothingToReduce,
    TooSmall,
    Balance,
}

fn margin_of(m: &Market, cost: u128, leverage: u8) -> i128 {
    to_i128(div_ceil(cost, m.unit().saturating_mul(leverage as u128)))
}
fn gain_of(m: &Market, side: Side, qty: u64, cost: u128, price: u64) -> i128 {
    let now = mul(price, qty);
    let (plus, minus) = if side == Side::Long {
        (now, cost)
    } else {
        (cost, now)
    };
    floor_diff(plus, minus, m.unit())
}
fn fee_of(m: &Market, qty: u64, price: u64) -> i128 {
    to_i128(div_ceil(mul_ppm_ceil(mul(qty, price), m.fee_ppm), m.unit()))
}

/// The price a market order gets: the mark plus or minus the spread, rounded against the player. None: outside of what a price
/// can be.
pub fn fill_price<const M: usize>(rules: &Rules<M>, side: Side, mark: u64) -> Option<u64> {
    let spread = rules.spread_ppm as u128;
    let x = match side {
        Side::Long => div_ceil(
            (mark as u128).saturating_mul(PPM.saturating_add(spread)),
            PPM,
        ),
        Side::Short => div_floor(
            (mark as u128).saturating_mul(PPM.saturating_sub(spread)),
            PPM,
        ),
    };
    u64::try_from(x).ok().filter(|&p| p > 0)
}

/// entry x (1 - 1/leverage + 0.5 %) for a long, mirrored for a short, compared without dividing.
pub fn liquidated(p: &Position, mark: u64) -> bool {
    let lev = p.leverage as u32;
    let all = MAINT.saturating_mul(lev);
    let now = Wide::of(mul(mark, p.qty), all);
    match p.side {
        Side::Long => now <= Wide::of(p.cost, all.saturating_add(lev).saturating_sub(MAINT)),
        Side::Short => now >= Wide::of(p.cost, all.saturating_add(MAINT).saturating_sub(lev)),
    }
}

/// Return on the start balance in basis points, rounded down.
pub fn return_bps<const M: usize>(rules: &Rules<M>, equity: i128) -> i64 {
    let d = equity
        .saturating_sub(rules.start_balance as i128)
        .saturating_mul(BPS);
    let s = (rules.start_balance as i128).max(1);
    i64::try_from(d.div_euclid(s)).unwrap_or(if d < 0 { i64::MIN } else { i64::MAX })
}

impl<const M: usize> Player<M> {
    pub fn new(rules: &Rules<M>) -> Self {
        let b = rules.start_balance as i128;
        Player {
            balance: b,
            positions: [None; M],
            status: Status::In,
            peak: b,
            fall_bps: 0,
        }
    }

    pub fn available(&self, rules: &Rules<M>) -> i128 {
        let held = self.held().fold(0i128, |s, (i, x)| {
            s.saturating_add(margin_of(&rules.markets[i], x.cost, x.leverage))
        });
        self.balance.saturating_sub(held).max(0)
    }

    /// None when an open position has no price: a standing nobody measured is not a number.
    pub fn equity(&self, rules: &Rules<M>, marks: &Marks<M>) -> Option<i128> {
        self.held().try_fold(self.balance, |s, (i, x)| {
            Some(s.saturating_add(gain_of(
                &rules.markets[i],
                x.side,
                x.qty,
                x.cost,
                price_at(marks, i)?,
            )))
        })
    }

    /// A market order at `mark`. It does not look for a liquidation: call `tick` with the same mark first, or a position past its
    /// limit can still be closed at a loss above its margin.
    ///
    /// Size beyond an opposite position opens the other side. Refused as a whole or filled as a whole:
    /// after a refusal the player is as before. At most two fills, in the order they happen.
    pub fn order(
        &mut self,
        rules: &Rules<M>,
        o: &Order,
        mark: Option<u64>,
    ) -> Result<[Option<Fill>; 2], Refusal> {
        if self.status != Status::In {
            return Err(Refusal::NotPlaying);
        }
        let m = rules.markets.get(o.market).ok_or(Refusal::BadOrder)?;
        if o.qty == 0 || o.qty > MAX_I64 {
            return Err(Refusal::BadOrder);
        }
        if o.leverage < 1 || o.leverage > rules.max_leverage.min(MAX_LEVERAGE) {
            return Err(Refusal::Leverage);
        }
        let mark = mark
            .filter(|&x| x > 0 && x <= MAX_I64)
            .ok_or(Refusal::NoPrice)?;
        let price = fill_price(rules, o.side, mark).ok_or(Refusal::NoPrice)?;

        let pos = self.positions[o.market];
        let opposite = pos.filter(|p| p.side != o.side);
        if o.reduce_only && opposite.is_none() {
            return Err(Refusal::NothingToReduce);
        }
        if pos.is_some_and(|p| p.side == o.side && p.leverage != o.leverage) {
            return Err(Refusal::Leverage);
        }

        let mut next = *self;
        let mut fills = [None; 2];
        // Turning a position round can't use the margin its own close frees.
        let mut free = self.available(rules);
        let closing = opposite.map_or(0, |p| o.qty.min(p.qty));
        if let Some(p) = opposite {
            fills[0] = Some(next.close_part(rules, o.market, &p, closing, price));
            free = free.min(next.available(rules));
        }
        let opening = if o.reduce_only {
            0
        } else {
            o.qty.saturating_sub(closing)
        };
        if opening > 0 {
            let cost = mul(opening, price);
            if cost < MIN_OPEN.saturating_mul(m.unit()) {
                return Err(Refusal::TooSmall);
            }
            let held = next.positions[o.market];
            let (was_qty, was_cost) = held.map_or((0, 0), |h| (h.qty, h.cost));
            let qty = was_qty
                .checked_add(opening)
                .filter(|&q| q <= MAX_I64)
                .ok_or(Refusal::BadOrder)?;
            let all = was_cost.checked_add(cost).ok_or(Refusal::BadOrder)?;
            let fee = fee_of(m, opening, price);
            let was_margin = held.map_or(0, |h| margin_of(m, h.cost, h.leverage));
            if margin_of(m, all, o.leverage)
                .saturating_sub(was_margin)
                .saturating_add(fee)
                > free
            {
                return Err(Refusal::Balance);
            }
            next.positions[o.market] = Some(Position {
                side: o.side,
                qty,
                cost: all,
                leverage: o.leverage,
            });
            next.balance = next.balance.saturating_sub(fee);
            let fill = Fill {
                market: o.market,
                side: o.side,
                qty: opening,
                price,
                fee,
                realized: None,
                kind: if held.is_some() {
                    Kind::Add
                } else {
                    Kind::Open
                },
            };
            fills[usize::from(closing > 0)] = Some(fill);
        }
        *self = next;
        Ok(fills)
    }

    /// One beat: liquidations in market order, then the largest fall, then the line of the mode. Who crosses the line is closed out
    /// at these marks. A market without a price is left alone, and while an open position has none, neither the fall nor the line
    /// is judged.
    pub fn tick(&mut self, rules: &Rules<M>, marks: &Marks<M>, mut on_fill: impl FnMut(Fill)) {
        if self.status != Status::In {
            return;
        }
        for i in 0..M {
            let (Some(x), Some(mark)) = (self.positions[i], price_at(marks, i)) else {
                continue;
            };
            if !liquidated(&x, mark) {
                continue;
            }
            // The margin is gone, never more than the balance holds.
            let loss = margin_of(&rules.markets[i], x.cost, x.leverage).min(self.balance.max(0));
            self.positions[i] = None;
            self.balance = self.balance.saturating_sub(loss);
            on_fill(Fill {
                market: i,
                side: x.side.other(),
                qty: x.qty,
                price: mark,
                fee: 0,
                realized: Some(0i128.saturating_sub(loss)),
                kind: Kind::Liquidation,
            });
        }
        let Some(equity) = self.equity(rules, marks) else {
            return;
        };
        self.see(equity);
        let line = |bps: i128| (rules.start_balance as i128).saturating_mul(bps) / BPS;
        let status = match rules.mode {
            Mode::ProfitRace if equity >= line(BPS.saturating_add(rules.line_bps as i128)) => {
                Status::Finished
            }
            Mode::LastManStanding if equity <= line(BPS.saturating_sub(rules.line_bps as i128)) => {
                Status::Out
            }
            _ => return,
        };
        // Every open position has a price here, or there were no equity.
        if self.finish(rules, marks, on_fill) {
            self.status = status;
        }
    }

    /// The end of a round: everything is closed at the marks with the usual fee, without spread, and those fees count for the
    /// largest fall. False, and nothing done, when an open position has no price.
    /// The status stays as it is: that the round is over is for the caller to keep.
    pub fn finish(
        &mut self,
        rules: &Rules<M>,
        marks: &Marks<M>,
        mut on_fill: impl FnMut(Fill),
    ) -> bool {
        if self.held().any(|(i, _)| price_at(marks, i).is_none()) {
            return false;
        }
        for i in 0..M {
            if let (Some(x), Some(mark)) = (self.positions[i], price_at(marks, i)) {
                on_fill(self.close_part(rules, i, &x, x.qty, mark));
            }
        }
        self.see(self.balance);
        true
    }

    fn held(&self) -> impl Iterator<Item = (usize, &Position)> {
        self.positions
            .iter()
            .enumerate()
            .filter_map(|(i, x)| Some((i, x.as_ref()?)))
    }

    fn close_part(
        &mut self,
        rules: &Rules<M>,
        market: usize,
        pos: &Position,
        qty: u64,
        price: u64,
    ) -> Fill {
        let m = &rules.markets[market];
        let all = qty >= pos.qty;
        // What stays keeps the rounded-up share, so its margin never falls below its size.
        let cost = if all {
            pos.cost
        } else {
            share_floor(pos.cost, qty, pos.qty)
        };
        let realized = gain_of(m, pos.side, qty, cost, price);
        let fee = fee_of(m, qty, price);
        self.positions[market] = (!all).then(|| Position {
            qty: pos.qty.saturating_sub(qty),
            cost: pos.cost.saturating_sub(cost),
            ..*pos
        });
        self.balance = self.balance.saturating_add(realized).saturating_sub(fee);
        Fill {
            market,
            side: pos.side.other(),
            qty,
            price,
            fee,
            realized: Some(realized),
            kind: if all { Kind::Close } else { Kind::Reduce },
        }
    }

    fn see(&mut self, equity: i128) {
        self.peak = self.peak.max(equity);
        let fall = div_ceil(
            self.peak
                .saturating_sub(equity)
                .unsigned_abs()
                .saturating_mul(BPS as u128),
            self.peak.unsigned_abs(),
        );
        self.fall_bps = self.fall_bps.max(u32::try_from(fall).unwrap_or(u32::MAX));
    }
}

fn price_at<const M: usize>(marks: &Marks<M>, i: usize) -> Option<u64> {
    marks[i].filter(|&x| x > 0)
}

//! ARCADE DUEL rules, the Rust twin of `apps/web/lib/console/duel/engine.ts` in ChartRunner/chartrunner-v2.
//!
//! One step is 50 ms. Two ships (side 0 bottom, side 1 top), today's chart as terrain between them, 3 lives each,
//! 3:00. Everything is integer maths on a seeded mulberry32 generator, so the app and the on-chain referee compute
//! the same match from the same seed (the VRF value), terrain and inputs. `tests/vectors.rs` checks that against
//! states recorded from the TypeScript engine (`test-vectors/duel.json`).
//!
//! No floats, no allocation beyond `Vec`, no std-only APIs, so the program crate can use it as is.

#![cfg_attr(not(test), no_std)]
extern crate alloc;
use alloc::vec::Vec;

pub const TICK_MS: u32 = 50;
pub const MATCH_TICKS: u32 = 3 * 60 * 1000 / TICK_MS;
pub const LIVES: i32 = 3;

pub const FIELD_W: i32 = 320;
pub const FIELD_H: i32 = 240;
pub const HUD_H: i32 = 12;

pub const SHIP_W: i32 = 15;
pub const SHIP_H: i32 = 9;
pub const SHIP_Y: [i32; 2] = [FIELD_H - 6 - SHIP_H, HUD_H + 6];
pub const SHIP_SPEED: i32 = 4;

pub const BULLET_SPEED: i32 = 5;
pub const BULLET_W: i32 = 2;
pub const BULLET_H: i32 = 5;
pub const FIRE_COOLDOWN: i32 = 9;
pub const SHIELD_TICKS: i32 = 2000 / TICK_MS as i32;
pub const SHIELD_COOLDOWN: i32 = 10_000 / TICK_MS as i32;
pub const CHARGE_MAX: i32 = 6;
pub const SPECIAL_COST: i32 = 3;

pub const BAND_TOP: i32 = 76;
pub const BAND_BOTTOM: i32 = 164;
pub const CANDLE_PITCH: i32 = 10;
pub const CANDLE_W: i32 = 8;
pub const CANDLE_HP: u8 = 2;
pub const SCROLL_EVERY: i32 = 2;
pub const MIN_COVER: i32 = 8;

pub const BEAR_W: i32 = 11;
pub const BEAR_H: i32 = 9;
pub const BEAR_CHANCE_256: u32 = 96;

/// Terrain slots that scroll through over a whole match (same formula as the TypeScript engine).
pub const SLOTS: usize = {
    let px = MATCH_TICKS as i32 / SCROLL_EVERY + FIELD_W;
    ((px + CANDLE_PITCH - 1) / CANDLE_PITCH + 2) as usize
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerrainCandle {
    pub top: i32,
    pub bot: i32,
    pub green: bool,
}

/// One player's input for a step. On the wire it is one byte (see `from_bits`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DuelInput {
    pub left: bool,
    pub right: bool,
    pub fire: bool,
    pub shield: bool,
    pub special: bool,
}

impl DuelInput {
    /// bit 0 left, 1 right, 2 fire, 3 shield, 4 special.
    pub const fn from_bits(b: u8) -> Self {
        Self { left: b & 1 != 0, right: b & 2 != 0, fire: b & 4 != 0, shield: b & 8 != 0, special: b & 16 != 0 }
    }
    pub const fn bits(self) -> u8 {
        (self.left as u8) | (self.right as u8) << 1 | (self.fire as u8) << 2 | (self.shield as u8) << 3 | (self.special as u8) << 4
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ship {
    pub x: i32,
    pub lives: i32,
    pub hits: i32,
    pub fire_cd: i32,
    pub shield: i32,
    pub shield_cd: i32,
    pub charge: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bullet {
    pub x: i32,
    pub y: i32,
    pub owner: u8,
    pub pierce: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bear {
    pub x: i32,
    pub y: i32,
    pub target: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuelState {
    pub tick: u32,
    pub seed: u32,
    pub rng: u32,
    pub ships: [Ship; 2],
    pub bullets: Vec<Bullet>,
    pub bears: Vec<Bear>,
    pub slot_hp: Vec<u8>,
    pub over: bool,
    /// None while running or on a draw.
    pub winner: Option<u8>,
}

/// mulberry32: (next state, value).
pub fn next_rand(s: u32) -> (u32, u32) {
    let a = s.wrapping_add(0x6d2b_79f5);
    let mut t = a;
    t = (t ^ (t >> 15)).wrapping_mul(t | 1);
    t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
    (a, t ^ (t >> 14))
}

pub fn slot_x(slot: i32, tick: u32) -> i32 {
    slot * CANDLE_PITCH + 2 - (tick as i32) / SCROLL_EVERY
}

pub fn new_ship() -> Ship {
    Ship { x: (FIELD_W - SHIP_W) / 2, lives: LIVES, hits: 0, fire_cd: 0, shield: 0, shield_cd: 0, charge: 0 }
}

pub fn new_duel(seed: u32) -> DuelState {
    DuelState {
        tick: 0,
        seed,
        rng: seed,
        ships: [new_ship(), new_ship()],
        bullets: Vec::new(),
        bears: Vec::new(),
        slot_hp: alloc::vec![CANDLE_HP; SLOTS],
        over: false,
        winner: None,
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn overlap(ax: i32, ay: i32, aw: i32, ah: i32, bx: i32, by: i32, bw: i32, bh: i32) -> bool {
    ax < bx + bw && bx < ax + aw && ay < by + bh && by < ay + ah
}

#[inline]
fn clamp(v: i32, lo: i32, hi: i32) -> i32 {
    v.max(lo).min(hi)
}

/// JS `Math.floor(a / b)` for b > 0.
#[inline]
fn fdiv(a: i32, b: i32) -> i32 {
    a.div_euclid(b)
}

/// JS `Math.round(x / 2)` for integers (halves round up).
#[inline]
fn round_half(x: i32) -> i32 {
    fdiv(x + 1, 2)
}

fn winner_by_hits(s: &[Ship; 2]) -> Option<u8> {
    use core::cmp::Ordering::*;
    match s[0].hits.cmp(&s[1].hits) {
        Equal => None,
        Greater => Some(0),
        Less => Some(1),
    }
}

/// The match after one step. Mirrors `step()` in engine.ts line by line.
pub fn step(s: &DuelState, terrain: &[TerrainCandle], inputs: [DuelInput; 2]) -> DuelState {
    if s.over || terrain.is_empty() {
        return s.clone();
    }
    let mut rng = s.rng;
    let tick = s.tick + 1;
    let mut ships = s.ships;
    let mut slot_hp = s.slot_hp.clone();
    let mut shots: Vec<Bullet> = Vec::new();

    // 1. Ships act.
    for side in 0..2usize {
        let sh = &mut ships[side];
        let inp = inputs[side];
        sh.fire_cd = (sh.fire_cd - 1).max(0);
        sh.shield = (sh.shield - 1).max(0);
        sh.shield_cd = (sh.shield_cd - 1).max(0);
        let dx = inp.right as i32 - inp.left as i32;
        sh.x = clamp(sh.x + dx * SHIP_SPEED, 0, FIELD_W - SHIP_W);
        let muzzle_y = if side == 0 { SHIP_Y[0] - BULLET_H } else { SHIP_Y[1] + SHIP_H };
        let mid = sh.x + SHIP_W / 2;
        if inp.special && sh.charge >= SPECIAL_COST {
            sh.charge -= SPECIAL_COST;
            for off in [-6, 0, 6] {
                shots.push(Bullet { x: clamp(mid + off, 0, FIELD_W - BULLET_W), y: muzzle_y, owner: side as u8, pierce: true });
            }
            sh.fire_cd = FIRE_COOLDOWN;
        } else if inp.fire && sh.fire_cd == 0 {
            shots.push(Bullet { x: mid - 1, y: muzzle_y, owner: side as u8, pierce: false });
            sh.fire_cd = FIRE_COOLDOWN;
        }
        if inp.shield && sh.shield_cd == 0 {
            sh.shield = SHIELD_TICKS;
            sh.shield_cd = SHIELD_COOLDOWN;
        }
    }

    // 2. Red candles crossing the middle send bears.
    let mut bears = s.bears.clone();
    for slot in 0..slot_hp.len() {
        // `x + CANDLE_W / 2` compared with FIELD_W / 2; CANDLE_W is even, so this is exact.
        let before = slot_x(slot as i32, s.tick) + CANDLE_W / 2;
        let now = slot_x(slot as i32, tick) + CANDLE_W / 2;
        if !(before >= FIELD_W / 2 && now < FIELD_W / 2) {
            continue;
        }
        let c = terrain[slot % terrain.len()];
        if c.green || slot_hp[slot] == 0 {
            continue;
        }
        let (n, r) = next_rand(rng);
        rng = n;
        if (r & 0xff) >= BEAR_CHANCE_256 {
            continue;
        }
        let y = round_half(c.top + c.bot) - BEAR_H / 2;
        let x = clamp(slot_x(slot as i32, tick) + CANDLE_W / 2 - BEAR_W / 2, 0, FIELD_W - BEAR_W);
        bears.push(Bear { x, y, target: 0 });
        bears.push(Bear { x, y, target: 1 });
    }

    // 3. Bullets: candles, bears, ships.
    let mut bullets: Vec<Bullet> = Vec::new();
    let scrolled = tick as i32 / SCROLL_EVERY;
    let all = s.bullets.iter().map(|b| (*b, false)).chain(shots.iter().map(|b| (*b, true)));
    for (mut b, fresh) in all {
        if !fresh {
            b.y += if b.owner == 0 { -BULLET_SPEED } else { BULLET_SPEED };
        }
        if b.y + BULLET_H < HUD_H || b.y > FIELD_H {
            continue;
        }
        let mut gone = false;
        if !b.pierce && b.y + BULLET_H >= BAND_TOP && b.y <= BAND_BOTTOM {
            let first = fdiv(b.x + scrolled - 2 - CANDLE_W, CANDLE_PITCH).max(0) as usize;
            let mut slot = first;
            while slot <= first + 2 && slot < slot_hp.len() {
                if slot_hp[slot] > 0 {
                    let c = terrain[slot % terrain.len()];
                    let path_top = if b.owner == 0 { b.y } else { b.y - BULLET_SPEED };
                    if overlap(b.x, path_top, BULLET_W, BULLET_H + BULLET_SPEED, slot_x(slot as i32, tick), c.top, CANDLE_W, c.bot - c.top + 1) {
                        slot_hp[slot] -= 1;
                        if slot_hp[slot] == 0 && c.green {
                            let o = &mut ships[b.owner as usize];
                            o.charge = (o.charge + 1).min(CHARGE_MAX);
                        }
                        gone = true;
                        break;
                    }
                }
                slot += 1;
            }
        }
        if gone {
            continue;
        }
        if let Some(bi) = bears.iter().position(|br| overlap(b.x, b.y, BULLET_W, BULLET_H, br.x, br.y, BEAR_W, BEAR_H)) {
            bears.remove(bi);
            continue;
        }
        let foe = 1 - b.owner as usize;
        let f = ships[foe];
        if overlap(b.x, b.y, BULLET_W, BULLET_H, f.x, SHIP_Y[foe], SHIP_W, SHIP_H) {
            if hit_ship(&mut ships, foe) {
                ships[b.owner as usize].hits += 1;
            }
            continue;
        }
        bullets.push(b);
    }

    // 4. Bears walk.
    let mut keep: Vec<Bear> = Vec::new();
    for mut br in bears {
        let t = br.target as usize;
        br.y += if t == 0 { 1 } else { -1 };
        if tick.is_multiple_of(2) {
            br.x += ((ships[t].x + SHIP_W / 2) - (br.x + BEAR_W / 2)).signum();
        }
        if overlap(br.x, br.y, BEAR_W, BEAR_H, ships[t].x, SHIP_Y[t], SHIP_W, SHIP_H) {
            hit_ship(&mut ships, t);
            continue;
        }
        let past = if t == 0 { br.y > FIELD_H } else { br.y + BEAR_H < HUD_H };
        if !past {
            keep.push(br);
        }
    }

    // 5. The end.
    let (a, b) = (ships[0], ships[1]);
    let (over, winner) = if a.lives <= 0 || b.lives <= 0 {
        let w = if a.lives <= 0 && b.lives > 0 {
            Some(1)
        } else if b.lives <= 0 && a.lives > 0 {
            Some(0)
        } else {
            winner_by_hits(&ships)
        };
        (true, w)
    } else if tick >= MATCH_TICKS {
        (true, winner_by_hits(&ships))
    } else {
        (false, None)
    };

    DuelState { tick, seed: s.seed, rng, ships, bullets, bears: keep, slot_hp, over, winner }
}

fn hit_ship(ships: &mut [Ship; 2], side: usize) -> bool {
    let sh = &mut ships[side];
    if sh.shield > 0 || sh.lives <= 0 {
        return false;
    }
    sh.lives -= 1;
    true
}

/// Chart Pts each side gets back: the whole pot to the winner, the stake back on a draw. No house cut.
pub fn settle_pot(stake: u64, winner: Option<u8>) -> [u64; 2] {
    match winner {
        _ if stake == 0 => [0, 0],
        None => [stake, stake],
        Some(0) => [2 * stake, 0],
        Some(_) => [0, 2 * stake],
    }
}

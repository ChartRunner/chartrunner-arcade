//! Whole rounds as the app played them (its round.ts), played again on the bytes of a round account.
use battle_core::{Marks, Order, Side, Status as Play};
use chartrunner_rounds::table::{beat, decided, first_log, order, rules_of, settle, Seat};
use chartrunner_rounds::{Mode, Round, Status, MARKETS};
use anchor_lang::prelude::Pubkey;
use serde_json::Value;

fn key(n: u8) -> Pubkey {
    Pubkey::new_from_array([n; 32])
}
fn round(mode: Mode, line_bps: u16, max_leverage: u8, seats: u8, start: i64, length: i64) -> (Round, Vec<u8>) {
    let r = Round {
        version: 1,
        bump: 255,
        host: key(1),
        id: 1,
        validator: key(2),
        invite_only: false,
        mode,
        line_bps,
        max_leverage,
        max_seats: seats,
        seats,
        status: Status::Live,
        starts_at: start,
        ends_at: start + length,
        ended_at: 0,
        last_at: start,
        full_at: start,
        max_gap: 0,
        beats: 0,
        known: [0; MARKETS],
        log: [0; 32],
    };
    let mut table = vec![0u8; seats as usize * Seat::LEN];
    for (i, b) in table.chunks_exact_mut(Seat::LEN).enumerate() {
        Seat::new(key(10 + i as u8), key(100 + i as u8), 0, &rules_of(&r)).write(b);
    }
    (r, table)
}

/// What the program says where the app says something else.
fn refusal(e: &str) -> &str {
    match e {
        "not_playing" => "NotPlaying",
        "bad_order" => "BadOrder",
        "no_price" => "NoPrice",
        "leverage" => "Leverage",
        "nothing_to_reduce" => "NothingToReduce",
        "too_small" => "TooSmall",
        "balance" => "Balance",
        x => panic!("unknown refusal {x}"),
    }
}

fn play(v: &Value) {
    let n = |k: &str| v[k].as_i64().unwrap();
    let mode = match v["mode"].as_str().unwrap() {
        "on_time" => Mode::OnTime,
        "profit_race" => Mode::ProfitRace,
        _ => Mode::LastManStanding,
    };
    let (mut r, mut t) = round(mode, n("lineBps") as u16, n("maxLeverage") as u8, n("seats") as u8, n("start"), n("length"));
    let mut marks: Marks<MARKETS> = [None; MARKETS];
    for e in v["log"].as_array().unwrap() {
        let e = e.as_array().unwrap();
        if e.len() == 1 + MARKETS {
            assert!(!decided(&r, &t));
            marks = core::array::from_fn(|i| e[i + 1].as_str().map(|x| x.parse().unwrap()));
            beat(&mut r, &mut t, n("start") + e[0].as_i64().unwrap(), &marks);
            continue;
        }
        let u = |i: usize| e[i].as_u64().unwrap();
        let o = Order {
            market: u(1) as usize,
            side: if e[2].as_bool().unwrap() { Side::Short } else { Side::Long },
            qty: e[3].as_str().unwrap().parse().unwrap(),
            leverage: u(4) as u8,
            reduce_only: e[5].as_bool().unwrap(),
        };
        let before = (r.log, t.clone());
        match (order(&mut r, &mut t, u(0) as u8, &o, &marks), e[6].as_str().unwrap()) {
            (Ok(_), "ok") => assert_ne!(r.log, before.0),
            (Err(x), want) => {
                assert!(format!("{x:?}").contains(&format!("\"{}\"", refusal(want))), "{x:?}, not {want}");
                assert!((r.log, t.clone()) == before);
            }
            (Ok(_), want) => panic!("filled, not {want}"),
        }
    }
    settle(&mut r, &mut t).unwrap();
    assert_eq!((r.status, r.ended_at), (Status::Ended, n("endedAt")));
    assert_eq!((r.beats as i64, r.max_gap as i64), (n("beats"), n("maxGap")));
    for (i, (b, want)) in t.chunks_exact(Seat::LEN).zip(v["results"].as_array().unwrap()).enumerate() {
        let s = Seat::read(b);
        let status = match s.player.status {
            Play::In => "in",
            Play::Out => "out",
            Play::Finished => "finished",
        };
        let got = serde_json::json!([s.place, s.player.balance.to_string(), s.player.fall_bps, s.trades, status, s.orders]);
        assert_eq!(&got, want, "seat {i}");
        assert!(s.player.positions.iter().all(|p| p.is_none()));
        assert_eq!((s.owner, s.key), (key(10 + i as u8), key(100 + i as u8)));
    }
}

#[test]
fn plays_the_apps_rounds() {
    let all: Vec<Value> = serde_json::from_str(include_str!("../../../test-vectors/round.v1.json")).unwrap();
    assert!(all.len() >= 8);
    all.iter().for_each(play);
}

/// ROUNDS=<file> cargo test --release -p chartrunner_rounds more_rounds -- --ignored --nocapture
#[test]
#[ignore = "needs a file of rounds from the app"]
fn more_rounds() {
    let text = std::fs::read_to_string(std::env::var("ROUNDS").unwrap()).unwrap();
    text.lines().for_each(|l| play(&serde_json::from_str(l).unwrap()));
    println!("{} rounds, no difference", text.lines().count());
}

const PRICES: [u64; MARKETS] = [6_200_000_000_000, 210_000_000_000, 9_000_000_000, 3_000_000_000, 14_000_000, 60_000_000_000, 1_100_000_000, 40_000];

#[test]
fn a_seat_survives_its_bytes() {
    let (r, mut t) = round(Mode::OnTime, 0, 50, 2, 1000, 120);
    let mut s = Seat::read(&t[..Seat::LEN]);
    s.kind = 1;
    s.place = 7;
    s.orders = 299;
    s.trades = 65_000;
    s.done_at = u32::MAX;
    s.player.status = Play::Finished;
    s.player.balance = -5;
    s.player.peak = i128::MAX;
    s.player.fall_bps = 12_345;
    for (i, side) in [(0, Side::Long), (7, Side::Short)] {
        s.player.positions[i] = Some(battle_core::Position { side, qty: u64::MAX - 1, cost: u128::MAX - 3, leverage: 50 });
    }
    s.write(&mut t[..Seat::LEN]);
    assert_eq!(Seat::read(&t[..Seat::LEN]), s);
    // The neighbour is untouched.
    assert_eq!(Seat::read(&t[Seat::LEN..]), Seat::new(key(11), key(101), 0, &rules_of(&r)));
}

#[test]
fn a_round_nobody_watched_is_void() {
    let (mut r, mut t) = round(Mode::LastManStanding, 2000, 10, 3, 1000, 120);
    settle(&mut r, &mut t).unwrap();
    assert_eq!((r.status, r.ended_at), (Status::Void, 1120));
    assert!(t.chunks_exact(Seat::LEN).all(|b| Seat::read(b).place == 0));
}

#[test]
fn the_last_wait_counts() {
    let (mut r, mut t) = round(Mode::OnTime, 0, 10, 2, 1000, 120);
    beat(&mut r, &mut t, 1001, &PRICES.map(Some));
    let mut holes = PRICES.map(Some);
    holes[3] = None;
    beat(&mut r, &mut t, 1050, &holes);
    assert_eq!((r.max_gap, r.full_at, r.known), (49, 1001, PRICES));
    settle(&mut r, &mut t).unwrap();
    assert_eq!((r.max_gap, r.ended_at), (119, 1120));
}

#[test]
fn the_fingerprint_takes_in_everything() {
    let play = |seat: u8, qty: u64, last: u64| {
        let (mut r, mut t) = round(Mode::OnTime, 0, 10, 2, 1000, 120);
        r.log = first_log(&r, &key(9), &t);
        let mut p = PRICES;
        beat(&mut r, &mut t, 1000, &p.map(Some));
        let o = Order { market: 2, side: Side::Long, qty, leverage: 2, reduce_only: false };
        order(&mut r, &mut t, seat, &o, &p.map(Some)).unwrap();
        p[7] = last;
        beat(&mut r, &mut t, 1001, &p.map(Some));
        r.log
    };
    let one = play(0, 1_000_000, 40_000);
    assert_eq!(one, play(0, 1_000_000, 40_000));
    for other in [play(1, 1_000_000, 40_000), play(0, 1_000_001, 40_000), play(0, 1_000_000, 40_001)] {
        assert_ne!(one, other);
    }
    let (r, mut t) = round(Mode::OnTime, 0, 10, 2, 1000, 120);
    let start = first_log(&r, &key(9), &t);
    assert_ne!(start, first_log(&r, &key(8), &t));
    t[Seat::LEN + 40] ^= 1; // the second seat's play key
    assert_ne!(start, first_log(&r, &key(9), &t));
}

#[test]
fn a_seat_has_300_orders() {
    let (mut r, mut t) = round(Mode::OnTime, 0, 10, 2, 1000, 120);
    let marks = PRICES.map(Some);
    beat(&mut r, &mut t, 1000, &marks);
    for i in 0..301 {
        let o = Order { market: 2, side: if i % 2 == 0 { Side::Long } else { Side::Short }, qty: 1_000_000, leverage: 2, reduce_only: false };
        assert_eq!(order(&mut r, &mut t, 0, &o, &marks).is_ok(), i < 300, "order {i}");
    }
    assert!(order(&mut r, &mut t, 1, &Order { market: 2, side: Side::Long, qty: 1_000_000, leverage: 2, reduce_only: false }, &marks).is_ok());
    assert!(order(&mut r, &mut t, 2, &Order { market: 2, side: Side::Long, qty: 1_000_000, leverage: 2, reduce_only: false }, &marks).is_err());
}

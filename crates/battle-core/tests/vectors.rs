//! The contract with the app: the stored rounds must come out the same here, to the last digit, after every step.
//! `BATTLE_ROUNDS=<file>` plays more rounds of the same form, made by the app's version of the rules (README.md).
mod common;
use battle_core::*;
use common::Json;

const M: usize = 3;

fn side(s: &str) -> Side {
    match s {
        "long" => Side::Long,
        "short" => Side::Short,
        _ => panic!("{s}"),
    }
}
fn rules(j: &Json) -> Rules<M> {
    let markets: Vec<Market> = j
        .get("markets")
        .list()
        .iter()
        .map(|m| Market {
            price_decimals: m.get("priceDecimals").num(),
            qty_decimals: m.get("qtyDecimals").num(),
            fee_ppm: m.get("feePpm").num(),
        })
        .collect();
    let mode = match j.get("mode").text() {
        "on_time" => Mode::OnTime,
        "profit_race" => Mode::ProfitRace,
        "last_man_standing" => Mode::LastManStanding,
        x => panic!("{x}"),
    };
    Rules {
        markets: markets.try_into().unwrap(),
        start_balance: j.get("startBalance").num(),
        max_leverage: j.get("maxLeverage").num(),
        spread_ppm: j.get("spreadPpm").num(),
        mode,
        line_bps: j.get("lineBps").num(),
    }
}
fn player(j: &Json) -> Player<M> {
    let positions: Vec<Option<Position>> = j
        .get("positions")
        .list()
        .iter()
        .map(|p| {
            p.some().map(|p| {
                let p = p.list();
                Position {
                    side: side(p[0].text()),
                    qty: p[1].num(),
                    cost: p[2].num(),
                    leverage: p[3].num(),
                }
            })
        })
        .collect();
    let status = match j.get("status").text() {
        "in" => Status::In,
        "out" => Status::Out,
        "finished" => Status::Finished,
        x => panic!("{x}"),
    };
    Player {
        balance: j.get("balance").num(),
        positions: positions.try_into().unwrap(),
        status,
        peak: j.get("peak").num(),
        fall_bps: j.get("fallBps").num(),
    }
}
fn word(r: &Result<[Option<Fill>; 2], Refusal>) -> &'static str {
    match r {
        Ok(_) => "filled",
        Err(Refusal::NotPlaying) => "not_playing",
        Err(Refusal::BadOrder) => "bad_order",
        Err(Refusal::NoPrice) => "no_price",
        Err(Refusal::Leverage) => "leverage",
        Err(Refusal::NothingToReduce) => "nothing_to_reduce",
        Err(Refusal::TooSmall) => "too_small",
        Err(Refusal::Balance) => "balance",
    }
}
fn fill(f: &Fill) -> String {
    let side = if f.side == Side::Long {
        "long"
    } else {
        "short"
    };
    let kind = match f.kind {
        Kind::Open => "open",
        Kind::Add => "add",
        Kind::Reduce => "reduce",
        Kind::Close => "close",
        Kind::Liquidation => "liquidation",
    };
    let realized = f.realized.map_or("null".into(), |r| r.to_string());
    format!(
        "{} {side} {} {} {} {realized} {kind}",
        f.market, f.qty, f.price, f.fee
    )
}

/// Returns how many steps were compared.
fn play(rounds: &[Json]) -> usize {
    let mut steps = 0;
    for (n, round) in rounds.iter().enumerate() {
        let rules = rules(round.get("rules"));
        assert!(rules.valid());
        let mut p = Player::new(&rules);
        let mut marks = [None; M];
        for (k, step) in round.get("steps").list().iter().enumerate() {
            let at = format!("round {n}, step {k}");
            marks = std::array::from_fn(|i| step.get("marks").list()[i].some().map(|m| m.num()));
            let mut fills = vec![];
            if let Some(o) = step.get("order").some() {
                let o = o.list();
                let o = Order {
                    market: o[0].num(),
                    side: side(o[1].text()),
                    qty: o[2].num(),
                    leverage: o[3].num(),
                    reduce_only: o[4] == Json::Bool(true),
                };
                let before = p;
                let r = p.order(&rules, &o, marks.get(o.market).copied().flatten());
                assert_eq!(word(&r), step.get("result").text(), "{at}");
                match r {
                    Ok(f) => fills.extend(f.iter().flatten().map(fill)),
                    Err(_) => assert_eq!(p, before, "{at}: a refusal changes nothing"),
                }
            }
            p.tick(&rules, &marks, |f| fills.push(fill(&f)));
            assert_eq!(p, player(step.get("after")), "{at}");
            if let Some(f) = step.find("fills") {
                assert_eq!(
                    fills,
                    f.list()
                        .iter()
                        .map(|x| x.text().to_owned())
                        .collect::<Vec<_>>(),
                    "{at}"
                );
            }
            steps += 1;
        }
        let want = round.get("returnBps").some().map(|x| x.num::<i64>());
        assert_eq!(
            p.equity(&rules, &marks).map(|e| return_bps(&rules, e)),
            want,
            "round {n}"
        );
        if let Some(end) = round.find("finish") {
            let mut q = p;
            assert_eq!(
                q.finish(&rules, &marks, |_| {}),
                end.some().is_some(),
                "round {n}"
            );
            assert_eq!(q, end.some().map_or(p, player), "round {n}, the end");
        }
    }
    steps
}

#[test]
fn the_stored_rounds_come_out_the_same() {
    let file = Json::parse(include_str!("../../../test-vectors/battle.v1.json"));
    assert_eq!(file.get("version").text(), "1");
    let rounds = file.get("rounds").list();
    assert_eq!((rounds.len(), play(rounds)), (60, 1200));
}

#[test]
#[ignore = "needs a file from the app, see README.md"]
fn more_rounds_from_the_app() {
    let path = std::env::var("BATTLE_ROUNDS").expect("BATTLE_ROUNDS=<file>");
    let text = std::fs::read_to_string(path).unwrap();
    let rounds: Vec<Json> = text.lines().map(Json::parse).collect();
    println!("{} rounds, {} steps", rounds.len(), play(&rounds));
}

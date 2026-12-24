//! What the vectors don't show: missing prices, the edges of the number range, and rules nobody should make.
use battle_core::*;

const SOL: Market = Market {
    price_decimals: 8,
    qty_decimals: 6,
    fee_ppm: 450,
};
const RULES: Rules<2> = Rules {
    markets: [SOL, SOL],
    start_balance: 10_000_000_000,
    max_leverage: 50,
    spread_ppm: 0,
    mode: Mode::LastManStanding,
    line_bps: 2_000,
};
const P: u64 = 150 * 100_000_000;
const ORDER: Order = Order {
    market: 0,
    side: Side::Long,
    qty: 100_000_000,
    leverage: 10,
    reduce_only: false,
};

#[test]
fn a_position_without_a_price_is_not_judged() {
    let mut p = Player::new(&RULES);
    p.order(&RULES, &ORDER, Some(P)).unwrap();
    let before = p;
    for none in [None, Some(0)] {
        assert_eq!(p.order(&RULES, &ORDER, none), Err(Refusal::NoPrice));
        assert_eq!(p.equity(&RULES, &[none, Some(P)]), None);
        assert!(!p.finish(&RULES, &[none, Some(P)], |_| panic!()));
        p.tick(&RULES, &[none, Some(P)], |_| panic!());
        assert_eq!(p, before);
    }
}

#[test]
fn a_liquidation_costs_the_margin_and_the_line_knocks_out() {
    let rules = Rules {
        line_bps: 2_999,
        ..RULES
    };
    let mut p = Player::new(&rules);
    p.order(
        &rules,
        &Order {
            qty: 200_000_000,
            ..ORDER
        },
        Some(P),
    )
    .unwrap();
    // 30,000 USDC at 10x: margin 3,000, fee 13.50. Gone at entry x 0.905.
    let mut kinds = vec![];
    p.tick(&rules, &[Some(P / 1000 * 906), None], |f| {
        kinds.push(f.kind)
    });
    assert!(kinds.is_empty() && p.positions[0].is_some());
    p.tick(&rules, &[Some(P / 1000 * 905), None], |f| {
        kinds.push(f.kind)
    });
    assert_eq!(
        (kinds, p.balance, p.status),
        (vec![Kind::Liquidation], 6_986_500_000, Status::Out)
    );
    assert_eq!(p.order(&rules, &ORDER, Some(P)), Err(Refusal::NotPlaying));
}

#[test]
fn nothing_panics_at_the_edges() {
    let edges = [
        0,
        1,
        2,
        999,
        1_000_000,
        u32::MAX as u64,
        i64::MAX as u64 - 1,
        i64::MAX as u64,
        u64::MAX,
    ];
    let (mut filled, mut tried) = (0, 0);
    for (price_decimals, qty_decimals) in [(0, 6), (8, 6), (15, 15), (0, 0), (255, 255)] {
        for start_balance in [0, 1, 10_000_000_000, i64::MAX as u64, u64::MAX] {
            for (spread_ppm, fee_ppm) in [(0, 0), (999_999, 1_000_000), (u32::MAX, u32::MAX)] {
                for mode in [Mode::OnTime, Mode::ProfitRace, Mode::LastManStanding] {
                    let rules = Rules {
                        markets: [Market {
                            price_decimals,
                            qty_decimals,
                            fee_ppm,
                        }; 2],
                        start_balance,
                        max_leverage: 255,
                        spread_ppm,
                        mode,
                        line_bps: u32::MAX,
                    };
                    for a in edges {
                        for b in edges {
                            let mut p = Player::new(&rules);
                            for (market, side, qty, mark) in [
                                (0, Side::Long, a, b),
                                (1, Side::Short, b, a),
                                (0, Side::Short, b, b),
                                (0, Side::Long, a, a),
                                (2, Side::Long, a, b),
                            ] {
                                filled += usize::from(
                                    p.order(
                                        &rules,
                                        &Order {
                                            market,
                                            side,
                                            qty,
                                            leverage: 50,
                                            reduce_only: false,
                                        },
                                        Some(mark),
                                    )
                                    .is_ok(),
                                );
                                p.tick(&rules, &[Some(a), Some(b)], |_| {});
                                tried += 1;
                            }
                            p.finish(&rules, &[Some(b), Some(a)], |_| {});
                            return_bps(&rules, p.balance);
                        }
                    }
                }
            }
        }
    }
    assert!(filled > 1_000, "{filled} of {tried}");
}

#[test]
fn only_sound_rules_are_valid() {
    assert!(RULES.valid());
    for bad in [
        Rules {
            start_balance: 0,
            ..RULES
        },
        Rules {
            start_balance: u64::MAX,
            ..RULES
        },
        Rules {
            max_leverage: 0,
            ..RULES
        },
        Rules {
            max_leverage: 51,
            ..RULES
        },
        Rules {
            spread_ppm: 1_000_000,
            ..RULES
        },
        Rules {
            markets: [
                SOL,
                Market {
                    qty_decimals: 0,
                    price_decimals: 5,
                    ..SOL
                },
            ],
            ..RULES
        },
        Rules {
            markets: [
                SOL,
                Market {
                    price_decimals: 25,
                    ..SOL
                },
            ],
            ..RULES
        },
        Rules {
            markets: [
                SOL,
                Market {
                    fee_ppm: 1_000_001,
                    ..SOL
                },
            ],
            ..RULES
        },
    ] {
        assert!(!bad.valid(), "{bad:?}");
    }
}

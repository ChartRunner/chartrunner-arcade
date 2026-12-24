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
            line_bps: 0,
            ..RULES
        },
        Rules {
            line_bps: 10_000,
            ..RULES
        },
        Rules {
            line_bps: 0,
            mode: Mode::ProfitRace,
            ..RULES
        },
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

/// Whole USDC prices, no fee: every limit can be hit exactly.
const FLAT: Market = Market {
    price_decimals: 0,
    qty_decimals: 6,
    fee_ppm: 0,
};
const ONE: u64 = 1_000_000;
const MAX: u64 = i64::MAX as u64;
fn flat(mode: Mode, line_bps: u32) -> Rules<2> {
    Rules {
        markets: [FLAT, FLAT],
        start_balance: 1_000 * ONE,
        max_leverage: 50,
        spread_ppm: 0,
        mode,
        line_bps,
    }
}
fn order(side: Side, qty: u64, leverage: u8) -> Order {
    Order {
        market: 0,
        side,
        qty,
        leverage,
        reduce_only: false,
    }
}
fn with(rules: &Rules<2>, side: Side, leverage: u8, mark: u64) -> Player<2> {
    let mut p = Player::new(rules);
    p.order(rules, &order(side, ONE, leverage), Some(mark))
        .unwrap();
    p
}

#[test]
fn the_exact_line_counts() {
    // One piece at 1,000 USDC, so a price step of 1 is 10 basis points.
    for (mode, at, before, want) in [
        (Mode::ProfitRace, 1_100, 1_099, Status::Finished),
        (Mode::LastManStanding, 900, 901, Status::Out),
    ] {
        let rules = flat(mode, 1_000);
        let mut p = with(&rules, Side::Long, 1, 1_000);
        p.tick(&rules, &[Some(before), None], |_| panic!());
        assert_eq!(p.status, Status::In);
        p.tick(&rules, &[Some(at), None], |_| {});
        assert_eq!(p.status, want);
    }
}

#[test]
fn the_exact_liquidation_price_counts() {
    // At 10x: 1,000 x 0.905 for a long, x 1.095 for a short.
    let rules = flat(Mode::OnTime, 1);
    for (side, at, before) in [(Side::Long, 905, 906), (Side::Short, 1_095, 1_094)] {
        let mut p = with(&rules, side, 10, 1_000);
        p.tick(&rules, &[Some(before), None], |_| panic!());
        p.tick(&rules, &[Some(at), None], |f| {
            assert_eq!(
                (f.kind, f.realized),
                (Kind::Liquidation, Some(-100_000_000))
            )
        });
        assert_eq!((p.positions[0], p.balance), (None, 900_000_000));
    }
}

#[test]
fn a_liquidation_takes_no_more_than_there_is() {
    let rules = flat(Mode::OnTime, 1);
    let mut p = with(&rules, Side::Long, 10, 1_000);
    p.balance = 30;
    p.tick(&rules, &[Some(900), None], |f| {
        assert_eq!(f.realized, Some(-30))
    });
    assert_eq!(p.balance, 0);
}

#[test]
fn turning_round_cannot_use_the_margin_it_frees() {
    let rules = flat(Mode::OnTime, 1);
    let mut p = Player::new(&rules);
    p.order(&rules, &order(Side::Long, 800_000, 1), Some(1_000))
        .unwrap();
    // 800 of 1,000 USDC are margin: 200 are free for the new side.
    assert_eq!(
        p.clone()
            .order(&rules, &order(Side::Short, 1_000_001, 1), Some(1_000)),
        Err(Refusal::Balance)
    );
    assert!(p
        .order(&rules, &order(Side::Short, 1_000_000, 1), Some(1_000))
        .is_ok());
}

#[test]
fn the_smallest_trade_and_the_largest_numbers() {
    let rules = flat(Mode::OnTime, 1);
    let once = |rules: &Rules<2>, side, qty, mark| {
        Player::new(rules)
            .order(rules, &order(side, qty, 1), Some(mark))
            .err()
    };
    assert_eq!(
        once(&rules, Side::Long, ONE - 1, 1),
        Some(Refusal::TooSmall)
    );
    assert_eq!(once(&rules, Side::Long, ONE, 1), None, "exactly 1 USDC");
    // Prices and sizes end at 2^63 - 1, and so does the size of a position that grows.
    let huge = Rules {
        start_balance: MAX,
        ..rules
    };
    assert_eq!(once(&huge, Side::Short, 1, MAX), None);
    assert_eq!(once(&huge, Side::Short, 1, MAX + 1), Some(Refusal::NoPrice));
    assert_eq!(once(&huge, Side::Long, MAX + 1, 1), Some(Refusal::BadOrder));
    let mut p = Player::new(&huge);
    let half = order(Side::Long, MAX / 2 + 1, 50);
    p.order(&huge, &half, Some(1)).unwrap();
    assert_eq!(p.order(&huge, &half, Some(1)), Err(Refusal::BadOrder));
}

#[test]
fn what_does_not_fit_stops_at_the_largest_number() {
    let rules = Rules {
        start_balance: ONE,
        ..flat(Mode::OnTime, 1)
    };
    let mut p = with(&rules, Side::Short, 1, 1);
    // Closed a million times higher, without a beat in between.
    p.order(
        &rules,
        &Order {
            reduce_only: true,
            ..order(Side::Long, ONE, 1)
        },
        Some(ONE),
    )
    .unwrap();
    p.tick(&rules, &[None, None], |_| panic!());
    assert_eq!((p.balance, p.fall_bps), (-999_998_000_000, u32::MAX));
    assert_eq!(
        return_bps(
            &Rules {
                start_balance: 1,
                ..rules
            },
            i128::MAX
        ),
        i64::MAX
    );
}

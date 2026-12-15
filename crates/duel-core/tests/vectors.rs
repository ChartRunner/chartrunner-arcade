//! The Rust rules must replay matches recorded from the TypeScript engine bit for bit.
use duel_core::*;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JShip { x: i32, lives: i32, hits: i32, fire_cd: i32, shield: i32, shield_cd: i32, charge: i32 }
#[derive(Deserialize)]
struct JBullet { x: i32, y: i32, owner: u8, pierce: bool }
#[derive(Deserialize)]
struct JBear { x: i32, y: i32, target: u8 }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snap { tick: u32, rng: u32, ships: Vec<JShip>, bullets: Vec<JBullet>, bears: Vec<JBear>, slot_hp_sum: u32, over: bool, winner: Option<u8>, slot_hp: Option<Vec<u8>> }
#[derive(Deserialize)]
struct JTerrain { top: i32, bot: i32, green: bool }
#[derive(Deserialize)]
struct Match { seed: u32, terrain: Vec<JTerrain>, inputs: Vec<u16>, checkpoints: Vec<Snap>, #[serde(rename = "final")] fin: Snap }
#[derive(Deserialize)]
struct File { matches: Vec<Match> }

fn check(s: &DuelState, j: &Snap, ctx: &str) {
    assert_eq!(s.tick, j.tick, "{ctx} tick");
    assert_eq!(s.rng, j.rng, "{ctx} rng");
    for (a, b) in s.ships.iter().zip(&j.ships) {
        assert_eq!((a.x, a.lives, a.hits, a.fire_cd, a.shield, a.shield_cd, a.charge), (b.x, b.lives, b.hits, b.fire_cd, b.shield, b.shield_cd, b.charge), "{ctx} ship");
    }
    let bl: Vec<_> = s.bullets.iter().map(|b| (b.x, b.y, b.owner, b.pierce)).collect();
    let jb: Vec<_> = j.bullets.iter().map(|b| (b.x, b.y, b.owner, b.pierce)).collect();
    assert_eq!(bl, jb, "{ctx} bullets");
    let br: Vec<_> = s.bears.iter().map(|b| (b.x, b.y, b.target)).collect();
    let jr: Vec<_> = j.bears.iter().map(|b| (b.x, b.y, b.target)).collect();
    assert_eq!(br, jr, "{ctx} bears");
    assert_eq!(s.slot_hp.iter().map(|&h| h as u32).sum::<u32>(), j.slot_hp_sum, "{ctx} slot hp");
    if let Some(hp) = &j.slot_hp { assert_eq!(&s.slot_hp, hp, "{ctx} slot hp list"); }
    assert_eq!((s.over, s.winner), (j.over, j.winner), "{ctx} end");
}

#[test]
fn replays_typescript_matches() {
    let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../test-vectors/duel.json")).unwrap();
    let f: File = serde_json::from_str(&raw).unwrap();
    assert!(f.matches.len() >= 4);
    for m in &f.matches {
        let terrain: Vec<_> = m.terrain.iter().map(|t| TerrainCandle { top: t.top, bot: t.bot, green: t.green }).collect();
        let mut s = new_duel(m.seed);
        let mut cps = m.checkpoints.iter();
        for &inp in &m.inputs {
            s = step(&s, &terrain, [DuelInput::from_bits((inp & 31) as u8), DuelInput::from_bits((inp >> 5) as u8)]);
            if s.tick % 300 == 0 || s.over {
                check(&s, cps.next().expect("checkpoint"), &format!("seed {} tick {}", m.seed, s.tick));
            }
        }
        check(&s, &m.fin, &format!("seed {} final", m.seed));
    }
}

#[test]
fn input_bits_round_trip() {
    for b in 0u8..32 { assert_eq!(DuelInput::from_bits(b).bits(), b); }
}

#[test]
fn pot_has_no_cut() {
    assert_eq!(settle_pot(10, Some(0)), [20, 0]);
    assert_eq!(settle_pot(25, Some(1)), [0, 50]);
    assert_eq!(settle_pot(50, None), [50, 50]);
    assert_eq!(settle_pot(0, Some(0)), [0, 0]);
}

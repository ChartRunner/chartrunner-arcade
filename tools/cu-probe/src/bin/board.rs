//! cargo +1.97.1 run --release --bin board -- <chartrunner_arcade.so> <out.json>
//! Runs the board instructions on the base layer in LiteSVM (init_config → open_board → submit_scores ×2) and writes the
//! exact instruction bytes and the board account as test vectors for the app's encoder (chartrunner-v2 lib/arcade/board).
use litesvm::LiteSVM;
use sha2::{Digest, Sha256};
use solana_address::Address as Pubkey;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_signer::Signer;
use solana_transaction::Transaction;
use std::str::FromStr;

const SYSTEM: &str = "11111111111111111111111111111111";

fn disc(name: &str) -> Vec<u8> {
    Sha256::digest(format!("global:{name}").as_bytes())[..8].to_vec()
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
fn player(id: &str) -> [u8; 32] {
    Sha256::digest(format!("chartrunner-arcade:player:{id}").as_bytes()).into()
}
fn entries(list: &[(&str, u64, u8)]) -> Vec<u8> {
    let mut d = (list.len() as u32).to_le_bytes().to_vec();
    for (id, v, f) in list {
        d.extend_from_slice(&player(id));
        d.extend_from_slice(&v.to_le_bytes());
        d.push(*f);
    }
    d
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let program_id = Pubkey::from_str("CRArcade11111111111111111111111111111111111").unwrap();
    let system = Pubkey::from_str(SYSTEM).unwrap();
    let mut svm = LiteSVM::new();
    svm.add_program_from_file(program_id, &a[1]).unwrap();
    let admin = Keypair::new();
    svm.airdrop(&admin.pubkey(), 10_000_000_000).unwrap();
    let (config, _) = Pubkey::find_program_address(&[b"config"], &program_id);
    let (app, day, lower) = (1u8, 20261216u32, true);
    let (board, _) = Pubkey::find_program_address(&[b"board", &[app], &day.to_le_bytes()], &program_id);

    let mut send = |name: &str, ix: Instruction| {
        let tx = Transaction::new_signed_with_payer(&[ix], Some(&admin.pubkey()), &[&admin], svm.latest_blockhash());
        match svm.send_transaction(tx) {
            Ok(r) => println!("{name} OK: {} CU", r.compute_units_consumed),
            Err(e) => {
                println!("{name} FAILED: {:?}", e.err);
                for l in e.meta.logs {
                    println!("{l}");
                }
                std::process::exit(1);
            }
        }
        svm.expire_blockhash();
    };

    let mut d = disc("init_config");
    d.extend_from_slice(admin.pubkey().as_ref());
    send("init_config", Instruction { program_id, accounts: vec![AccountMeta::new(admin.pubkey(), true), AccountMeta::new(config, false), AccountMeta::new_readonly(system, false)], data: d });

    let mut open = disc("open_board");
    open.push(app);
    open.extend_from_slice(&day.to_le_bytes());
    open.push(lower as u8);
    send("open_board", Instruction { program_id, accounts: vec![AccountMeta::new(admin.pubkey(), true), AccountMeta::new_readonly(config, false), AccountMeta::new(board, false), AccountMeta::new_readonly(system, false)], data: open.clone() });

    let accts = vec![AccountMeta::new_readonly(admin.pubkey(), true), AccountMeta::new_readonly(config, false), AccountMeta::new(board, false)];
    let mut s1 = disc("submit_scores");
    s1.extend(entries(&[("user-a", 5400, 0), ("user-b", 4800, 1), ("user-c", 6000, 0)]));
    send("submit_scores 1", Instruction { program_id, accounts: accts.clone(), data: s1.clone() });
    let mut s2 = disc("submit_scores");
    s2.extend(entries(&[("user-a", 4700, 0), ("user-c", 6100, 0)]));
    send("submit_scores 2", Instruction { program_id, accounts: accts.clone(), data: s2.clone() });

    // A stranger may not write.
    let stranger = Keypair::new();
    svm.airdrop(&stranger.pubkey(), 1_000_000_000).unwrap();
    let mut bad = accts.clone();
    bad[0] = AccountMeta::new_readonly(stranger.pubkey(), true);
    let tx = Transaction::new_signed_with_payer(&[Instruction { program_id, accounts: bad, data: s2.clone() }], Some(&stranger.pubkey()), &[&stranger], svm.latest_blockhash());
    assert!(svm.send_transaction(tx).is_err(), "stranger wrote to the board");
    println!("stranger refused OK");

    let acc = svm.get_account(&board).unwrap();
    let out = format!(
        "{{\"program\":\"{program_id}\",\"config\":\"{config}\",\"board\":\"{board}\",\"app\":{app},\"day\":{day},\"openBoard\":\"{}\",\"submit1\":\"{}\",\"submit2\":\"{}\",\"account\":\"{}\",\"players\":{{\"user-a\":\"{}\",\"user-b\":\"{}\",\"user-c\":\"{}\"}}}}\n",
        hex(&open),
        hex(&s1),
        hex(&s2),
        hex(&acc.data),
        hex(&player("user-a")),
        hex(&player("user-b")),
        hex(&player("user-c"))
    );
    std::fs::write(&a[2], out).unwrap();
    println!("wrote {}", a[2]);
}

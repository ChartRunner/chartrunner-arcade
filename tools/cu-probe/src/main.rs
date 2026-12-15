//! cargo run --release -- <program.so> <duel-probe.bin> <duel-probe.json>
//! Loads the probe build of the program, puts a busy mid-match duel account in place and runs `tick` once.
use litesvm::LiteSVM;
use sha2::{Digest, Sha256};
use solana_account::Account;
use solana_address::Address as Pubkey;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_signer::Signer;
use solana_transaction::Transaction;

const INSTRUCTIONS_SYSVAR: &str = "Sysvar1nstructions1111111111111111111111111";
use std::str::FromStr;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let program_id = Pubkey::from_str("CRArcade11111111111111111111111111111111111").unwrap();
    let meta: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&a[3]).unwrap()).unwrap();
    let creator = Pubkey::from_str(meta["creator"].as_str().unwrap()).unwrap();
    let (pda, bump) = Pubkey::find_program_address(&[b"duel", creator.as_ref(), &1u64.to_le_bytes()], &program_id);
    let mut data = std::fs::read(&a[2]).unwrap();
    data[meta["bump_at"].as_u64().unwrap() as usize] = bump;

    let mut svm = LiteSVM::new();
    svm.add_program_from_file(program_id, &a[1]).unwrap();
    svm.set_account(pda, Account { lamports: 1_000_000_000, data, owner: program_id, executable: false, rent_epoch: 0 }).unwrap();
    let payer = Keypair::new();
    svm.airdrop(&payer.pubkey(), 1_000_000_000).unwrap();
    let disc = &Sha256::digest(b"global:tick")[..8];
    let ix = Instruction { program_id, accounts: vec![AccountMeta::new(pda, false), AccountMeta::new_readonly(Pubkey::from_str(INSTRUCTIONS_SYSVAR).unwrap(), false)], data: disc.to_vec() };
    let tx = Transaction::new_signed_with_payer(&[ix], Some(&payer.pubkey()), &[&payer], svm.latest_blockhash());
    match svm.send_transaction(tx) {
        Ok(r) => println!("tick OK: {} compute units ({} bullets, {} bears in the state)", r.compute_units_consumed, meta["bullets"], meta["bears"]),
        Err(e) => { println!("tick FAILED: {:?}", e.err); for l in e.meta.logs { println!("{l}"); } }
    }
}

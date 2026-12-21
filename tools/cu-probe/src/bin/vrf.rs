//! cargo +1.97.1 run --release --bin vrf -- <chartrunner_arcade.so>
//! Runs both VRF callbacks (day_seed_callback, seed_callback) in LiteSVM the way MagicBlock's oracle calls them: signed by
//! the VRF program's identity scoped to this program, within the oracle's 300,000 CU. Signature checks are off, since only
//! the VRF program can sign for that PDA. Fails when a callback runs out of compute, or when a foreign signer gets through.
use litesvm::LiteSVM;
use sha2::{Digest, Sha256};
use solana_account::Account;
use solana_address::Address as Pubkey;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signer::Signer;
use solana_transaction::Transaction;
use std::str::FromStr;

/// What the oracle sets on its devnet transactions (read 21 Dec 2026).
const ORACLE_CU_LIMIT: u32 = 300_000;
const COMPUTE_BUDGET: &str = "ComputeBudget111111111111111111111111111111";
const VRF: &str = "Vrf1RNUjXmQGjmQrQLvJHs9SNkvDJEsRVFPkfSQUwGz";

fn disc(kind: &str, name: &str) -> Vec<u8> {
    Sha256::digest(format!("{kind}:{name}").as_bytes())[..8].to_vec()
}

fn main() {
    let so = std::env::args().nth(1).expect("path to chartrunner_arcade.so");
    let program_id = Pubkey::from_str("hfWG7Ci2XjF9ywAZKdv2HqnwYsMV3xDxxoeeTUqZCVP").unwrap();
    let vrf = Pubkey::from_str(VRF).unwrap();
    let mut svm = LiteSVM::new().with_sigverify(false);
    svm.add_program_from_file(program_id, &so).unwrap();
    let payer = Keypair::new();
    svm.airdrop(&payer.pubkey(), 10_000_000_000).unwrap();

    let (identity, _) = Pubkey::find_program_address(&[b"identity", program_id.as_ref()], &vrf);
    let stranger = Keypair::new().pubkey();

    // DaySeed: day, seed, requested_at, filled_at, bump.
    let day = 20261221u32;
    let (day_seed, day_bump) = Pubkey::find_program_address(&[b"day_seed", &day.to_le_bytes()], &program_id);
    let mut day_data = disc("account", "DaySeed");
    day_data.extend_from_slice(&day.to_le_bytes());
    day_data.extend_from_slice(&[0; 32 + 8 + 8]);
    day_data.push(day_bump);

    // DuelRound: authority, id, status (0 open), seed, started_at, bots, bots_down, hits_given, hits_taken, won, bump.
    let round = Keypair::new().pubkey();
    let mut round_data = disc("account", "DuelRound");
    round_data.extend_from_slice(&[0; 32 + 8 + 1 + 32 + 8 + 1 + 1 + 2 + 1 + 1 + 1]);

    let randomness = [7u8; 32];
    let mut failed = false;
    for (name, target, data, seed_at) in [("day_seed_callback", day_seed, day_data, 12), ("seed_callback", round, round_data, 49)] {
        let account = Account { lamports: 10_000_000, data, owner: program_id, executable: false, rent_epoch: 0 };
        for (who, signer, may) in [("stranger", stranger, false), ("VRF identity", identity, true)] {
            svm.set_account(target, account.clone()).unwrap();
            let mut limit = vec![2u8];
            limit.extend_from_slice(&ORACLE_CU_LIMIT.to_le_bytes());
            let mut ix_data = disc("global", name);
            ix_data.extend_from_slice(&randomness);
            let ixs = [
                Instruction { program_id: Pubkey::from_str(COMPUTE_BUDGET).unwrap(), accounts: vec![], data: limit },
                Instruction { program_id, accounts: vec![AccountMeta::new_readonly(signer, true), AccountMeta::new(target, false)], data: ix_data },
            ];
            let mut msg = Message::new(&ixs, Some(&payer.pubkey()));
            msg.recent_blockhash = svm.latest_blockhash();
            let result = svm.send_transaction(Transaction::new_unsigned(msg));
            let filled = svm.get_account(&target).unwrap().data[seed_at..seed_at + 32] == randomness;
            let (ok, detail) = match &result {
                Ok(r) => (may && filled, format!("ran, seed written: {filled}, {} CU", r.compute_units_consumed)),
                Err(e) => {
                    // A stranger must be refused by the address check (ConstraintAddress 2012), not by running dry.
                    let by_check = e.meta.logs.iter().any(|l| l.contains("ConstraintAddress"));
                    (!may && by_check && !filled, format!("refused: {:?}, {} CU", e.err, e.meta.compute_units_consumed))
                }
            };
            println!("{} {name} by {who}: {detail}", if ok { "OK  " } else { "FAIL" });
            failed |= !ok;
            svm.expire_blockhash();
        }
    }
    if failed {
        std::process::exit(1);
    }
}

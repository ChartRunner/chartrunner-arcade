//! Shared by the LiteSVM runs of the money instructions (bin/stakes.rs, bin/prize.rs): a chain, wallets, a USDC-like token.
use litesvm::LiteSVM;
use sha2::{Digest, Sha256};
use solana_address::Address as Pubkey;
use solana_clock::Clock;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_signer::Signer;
use solana_transaction::Transaction;

pub const SYSTEM: &str = "11111111111111111111111111111111";
pub const TOKEN: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
pub const SOL_LAMPORTS: u64 = 1_000_000_000;

pub fn disc(name: &str) -> Vec<u8> {
    Sha256::digest(format!("global:{name}").as_bytes())[..8].to_vec()
}

pub struct T {
    pub svm: LiteSVM,
    pub program: Pubkey,
    pub system: Pubkey,
    pub token: Pubkey,
}

impl T {
    pub fn send(&mut self, ix: Instruction, signers: &[&Keypair]) -> Result<u64, String> {
        let tx = Transaction::new_signed_with_payer(&[ix], Some(&signers[0].pubkey()), signers, self.svm.latest_blockhash());
        let r = self.svm.send_transaction(tx);
        self.svm.expire_blockhash();
        match r {
            Ok(m) => Ok(m.compute_units_consumed),
            Err(e) => Err(format!("{:?} | {}", e.err, e.meta.logs.iter().filter(|l| l.contains("Error") || l.contains("failed")).cloned().collect::<Vec<_>>().join(" / "))),
        }
    }
    pub fn ok(&mut self, name: &str, ix: Instruction, signers: &[&Keypair]) {
        match self.send(ix, signers) {
            Ok(cu) => println!("ok   {name} ({cu} CU)"),
            Err(e) => {
                println!("FAIL {name}: expected success, got {e}");
                std::process::exit(1);
            }
        }
    }
    pub fn refused(&mut self, name: &str, ix: Instruction, signers: &[&Keypair], needle: &str) {
        match self.send(ix, signers) {
            Ok(_) => {
                println!("FAIL {name}: expected a refusal ({needle}), it went through");
                std::process::exit(1);
            }
            Err(e) if e.contains(needle) => println!("ok   {name} refused ({needle})"),
            Err(e) => {
                println!("FAIL {name}: refused, but not with {needle}: {e}");
                std::process::exit(1);
            }
        }
    }
    pub fn wallet(&mut self, sol: u64) -> Keypair {
        let k = Keypair::new();
        self.svm.airdrop(&k.pubkey(), sol * SOL_LAMPORTS).unwrap();
        k
    }
    /// Someone sends `amount` tokens from their account to any other token account.
    pub fn send_tokens(&mut self, owner: &Keypair, from: &Pubkey, to: &Pubkey, amount: u64) {
        let mut d = vec![3];
        d.extend_from_slice(&amount.to_le_bytes());
        let ix = Instruction { program_id: self.token, accounts: vec![AccountMeta::new(*from, false), AccountMeta::new(*to, false), AccountMeta::new_readonly(owner.pubkey(), true)], data: d };
        self.send(ix, &[owner]).unwrap();
    }
    pub fn lamports(&self, k: &Pubkey) -> u64 {
        self.svm.get_account(k).map(|a| a.lamports).unwrap_or(0)
    }
    pub fn token_balance(&self, k: &Pubkey) -> u64 {
        let d = self.svm.get_account(k).unwrap().data;
        u64::from_le_bytes(d[64..72].try_into().unwrap())
    }
    pub fn exists(&self, k: &Pubkey) -> bool {
        self.svm.get_account(k).map(|a| a.lamports > 0).unwrap_or(false)
    }
    pub fn set_time(&mut self, t: i64) {
        let mut c: Clock = self.svm.get_sysvar();
        c.unix_timestamp = t;
        self.svm.set_sysvar(&c);
    }
    pub fn none(&self) -> AccountMeta {
        AccountMeta::new_readonly(self.program, false)
    }
    // classic SPL token helpers (raw instructions)
    pub fn new_mint(&mut self, payer: &Keypair, decimals: u8) -> Pubkey {
        let mint = Keypair::new();
        let rent = self.svm.minimum_balance_for_rent_exemption(82);
        let mut create = vec![0, 0, 0, 0];
        create.extend_from_slice(&rent.to_le_bytes());
        create.extend_from_slice(&82u64.to_le_bytes());
        create.extend_from_slice(self.token.as_ref());
        let ix1 = Instruction { program_id: self.system, accounts: vec![AccountMeta::new(payer.pubkey(), true), AccountMeta::new(mint.pubkey(), true)], data: create };
        let mut init = vec![20, decimals];
        init.extend_from_slice(payer.pubkey().as_ref());
        init.push(0);
        let ix2 = Instruction { program_id: self.token, accounts: vec![AccountMeta::new(mint.pubkey(), false)], data: init };
        let tx = Transaction::new_signed_with_payer(&[ix1, ix2], Some(&payer.pubkey()), &[payer, &mint], self.svm.latest_blockhash());
        self.svm.send_transaction(tx).unwrap();
        self.svm.expire_blockhash();
        mint.pubkey()
    }
    pub fn token_account(&mut self, payer: &Keypair, mint: &Pubkey, owner: &Pubkey, amount: u64) -> Pubkey {
        let acc = Keypair::new();
        let rent = self.svm.minimum_balance_for_rent_exemption(165);
        let mut create = vec![0, 0, 0, 0];
        create.extend_from_slice(&rent.to_le_bytes());
        create.extend_from_slice(&165u64.to_le_bytes());
        create.extend_from_slice(self.token.as_ref());
        let ix1 = Instruction { program_id: self.system, accounts: vec![AccountMeta::new(payer.pubkey(), true), AccountMeta::new(acc.pubkey(), true)], data: create };
        let mut init = vec![18];
        init.extend_from_slice(owner.as_ref());
        let ix2 = Instruction { program_id: self.token, accounts: vec![AccountMeta::new(acc.pubkey(), false), AccountMeta::new_readonly(*mint, false)], data: init };
        let mut ixs = vec![ix1, ix2];
        if amount > 0 {
            let mut mt = vec![7];
            mt.extend_from_slice(&amount.to_le_bytes());
            ixs.push(Instruction { program_id: self.token, accounts: vec![AccountMeta::new(*mint, false), AccountMeta::new(acc.pubkey(), false), AccountMeta::new_readonly(payer.pubkey(), true)], data: mt });
        }
        let tx = Transaction::new_signed_with_payer(&ixs, Some(&payer.pubkey()), &[payer, &acc], self.svm.latest_blockhash());
        self.svm.send_transaction(tx).unwrap();
        self.svm.expire_blockhash();
        acc.pubkey()
    }
}

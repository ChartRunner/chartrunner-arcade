//! cargo +1.97.1 run --release --bin stakes -- <chartrunner_arcade.so built with --features stakes>
//! Runs the prepared pot instructions in LiteSVM: the off switch, a SOL pot (join, full, wrong referee, wrong recipient,
//! settle with fee), leave, lock + refund after the deadline (with stakes switched off again), and a USDC-like SPL pot
//! (allowlist, settle 50/50, a stranger's token account refused). Exits 1 on the first unexpected result.
use cu_probe::*;
use litesvm::LiteSVM;
use solana_address::Address as Pubkey;
use solana_instruction::{AccountMeta, Instruction};
use solana_signer::Signer;
use std::str::FromStr;

fn pot_args(id: u64, game: u8, stake: u64, seats: u8, join_until: i64, refund_after: i64) -> Vec<u8> {
    let mut d = id.to_le_bytes().to_vec();
    d.push(game);
    d.extend_from_slice(&stake.to_le_bytes());
    d.push(seats);
    d.extend_from_slice(&join_until.to_le_bytes());
    d.extend_from_slice(&refund_after.to_le_bytes());
    d
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let program = Pubkey::from_str("hfWG7Ci2XjF9ywAZKdv2HqnwYsMV3xDxxoeeTUqZCVP").unwrap();
    let mut t = T { svm: LiteSVM::new(), program, system: Pubkey::from_str(SYSTEM).unwrap(), token: Pubkey::from_str(TOKEN).unwrap() };
    t.svm.add_program_from_file(program, &a[1]).unwrap();
    let now: i64 = 1_800_000_000;
    t.set_time(now);
    let system = t.system;
    let token = t.token;

    let admin = t.wallet(10);
    let referee = t.wallet(1);
    let fee_wallet = t.wallet(1);
    let (alice, bob, carol) = (t.wallet(5), t.wallet(5), t.wallet(5));
    let (config, _) = Pubkey::find_program_address(&[b"config"], &program);
    let (stake_config, _) = Pubkey::find_program_address(&[b"stake_config"], &program);
    let pot_of = |creator: &Pubkey, id: u64| Pubkey::find_program_address(&[b"pot", creator.as_ref(), &id.to_le_bytes()], &program).0;

    let mut d = disc("init_config");
    d.extend_from_slice(admin.pubkey().as_ref());
    t.ok("init_config", Instruction { program_id: program, accounts: vec![AccountMeta::new(admin.pubkey(), true), AccountMeta::new(config, false), AccountMeta::new_readonly(system, false)], data: d }, &[&admin]);

    // A stranger may not create the stake config.
    let mut isc = disc("init_stake_config");
    isc.extend_from_slice(referee.pubkey().as_ref());
    isc.extend_from_slice(fee_wallet.pubkey().as_ref());
    let isc_accts = |who: &Pubkey| vec![AccountMeta::new(*who, true), AccountMeta::new_readonly(config, false), AccountMeta::new(stake_config, false), AccountMeta::new_readonly(system, false)];
    t.refused("init_stake_config by a stranger", Instruction { program_id: program, accounts: isc_accts(&carol.pubkey()), data: isc.clone() }, &[&carol], "NotAdmin");
    t.ok("init_stake_config (off)", Instruction { program_id: program, accounts: isc_accts(&admin.pubkey()), data: isc }, &[&admin]);

    let open_ix = |creator: &Pubkey, id: u64, args: Vec<u8>| {
        let mut d = disc("open_pot");
        d.extend(args);
        Instruction { program_id: program, accounts: vec![AccountMeta::new(*creator, true), AccountMeta::new_readonly(stake_config, false), AccountMeta::new(pot_of(creator, id), false), AccountMeta::new_readonly(system, false)], data: d }
    };
    let stake = SOL_LAMPORTS / 10;
    t.refused("open_pot while switched off", open_ix(&alice.pubkey(), 1, pot_args(1, 2, stake, 2, now + 600, now + 3_600)), &[&alice], "StakesOff");

    let set_ix = |t: &T, enabled: bool, fee: u16, mints: &[Pubkey]| {
        let mut d = disc("set_stake_config");
        d.push(enabled as u8);
        d.extend_from_slice(referee.pubkey().as_ref());
        d.extend_from_slice(&fee.to_le_bytes());
        d.extend_from_slice(fee_wallet.pubkey().as_ref());
        d.extend_from_slice(&(mints.len() as u32).to_le_bytes());
        for m in mints {
            d.extend_from_slice(m.as_ref());
        }
        let _ = t;
        Instruction { program_id: program, accounts: vec![AccountMeta::new_readonly(admin.pubkey(), true), AccountMeta::new(stake_config, false)], data: d }
    };
    let sol = Pubkey::new_from_array([0; 32]);
    let ix = set_ix(&t, true, 1_001, &[sol]);
    t.refused("fee above the 10 % cap", ix, &[&admin], "FeeTooHigh");
    let ix = set_ix(&t, true, 250, &[sol]);
    t.ok("set_stake_config (on, SOL, fee 2.5 %)", ix, &[&admin]);

    t.refused("pot for Daily Run (no pots there)", open_ix(&alice.pubkey(), 1, pot_args(1, 0, stake, 2, now + 600, now + 3_600)), &[&alice], "BadPot");
    t.refused("pot without time for the referee", open_ix(&alice.pubkey(), 1, pot_args(1, 2, stake, 2, now + 600, now + 700)), &[&alice], "BadPot");
    t.ok("open_pot SOL duel, 2 seats, 0.1 SOL", open_ix(&alice.pubkey(), 1, pot_args(1, 2, stake, 2, now + 600, now + 3_600)), &[&alice]);
    let pot1 = pot_of(&alice.pubkey(), 1);

    let join_ix = |player: &Pubkey, pot: Pubkey, tok: Option<(Pubkey, Pubkey)>| {
        let none = AccountMeta::new_readonly(program, false);
        let (pt, v, tp) = match tok {
            Some((pt, v)) => (AccountMeta::new(pt, false), AccountMeta::new(v, false), AccountMeta::new_readonly(token, false)),
            None => (none.clone(), none.clone(), none.clone()),
        };
        Instruction { program_id: program, accounts: vec![AccountMeta::new(*player, true), AccountMeta::new_readonly(stake_config, false), AccountMeta::new(pot, false), pt, v, tp, AccountMeta::new_readonly(system, false)], data: disc("join_pot") }
    };
    let rent1 = t.lamports(&pot1);
    t.ok("alice joins", join_ix(&alice.pubkey(), pot1, None), &[&alice]);
    t.refused("alice joins twice", join_ix(&alice.pubkey(), pot1, None), &[&alice], "AlreadySeated");
    t.ok("bob joins (pot full, locked)", join_ix(&bob.pubkey(), pot1, None), &[&bob]);
    assert_eq!(t.lamports(&pot1), rent1 + 2 * stake, "pot holds both stakes");
    t.refused("carol joins a full pot", join_ix(&carol.pubkey(), pot1, None), &[&carol], "PotClosed");

    let settle_ix = |signer: &Pubkey, creator: &Pubkey, pot: Pubkey, tok: Option<Pubkey>, winners: &[u8], shares: &[u16], rest: &[Pubkey]| {
        let mut d = disc("settle_pot");
        d.extend_from_slice(&(winners.len() as u32).to_le_bytes());
        d.extend_from_slice(winners);
        d.extend_from_slice(&(shares.len() as u32).to_le_bytes());
        for s in shares {
            d.extend_from_slice(&s.to_le_bytes());
        }
        let none = AccountMeta::new_readonly(program, false);
        let (v, tp) = match tok {
            Some(v) => (AccountMeta::new(v, false), AccountMeta::new_readonly(token, false)),
            None => (none.clone(), none),
        };
        let mut accounts = vec![AccountMeta::new_readonly(*signer, true), AccountMeta::new(*creator, false), AccountMeta::new(pot, false), v, tp];
        accounts.extend(rest.iter().map(|k| AccountMeta::new(*k, false)));
        Instruction { program_id: program, accounts, data: d }
    };
    t.refused("settle by a player", settle_ix(&bob.pubkey(), &alice.pubkey(), pot1, None, &[1], &[10_000], &[fee_wallet.pubkey(), bob.pubkey()]), &[&bob], "NotReferee");
    t.refused("settle paying carol (not seated)", settle_ix(&referee.pubkey(), &alice.pubkey(), pot1, None, &[1], &[10_000], &[fee_wallet.pubkey(), carol.pubkey()]), &[&referee], "WrongRecipients");
    t.refused("settle with the fee sent to bob", settle_ix(&referee.pubkey(), &alice.pubkey(), pot1, None, &[1], &[10_000], &[bob.pubkey(), bob.pubkey()]), &[&referee], "WrongRecipients");
    t.refused("settle seat 2 of 2", settle_ix(&referee.pubkey(), &alice.pubkey(), pot1, None, &[2], &[10_000], &[fee_wallet.pubkey(), bob.pubkey()]), &[&referee], "BadResult");
    let (bob0, fee0, alice0) = (t.lamports(&bob.pubkey()), t.lamports(&fee_wallet.pubkey()), t.lamports(&alice.pubkey()));
    t.ok("referee settles: bob wins", settle_ix(&referee.pubkey(), &alice.pubkey(), pot1, None, &[1], &[10_000], &[fee_wallet.pubkey(), bob.pubkey()]), &[&referee]);
    assert_eq!(t.lamports(&fee_wallet.pubkey()) - fee0, 5_000_000, "fee 2.5 % of 0.2 SOL");
    assert_eq!(t.lamports(&bob.pubkey()) - bob0, 195_000_000, "bob gets 0.195 SOL");
    assert_eq!(t.lamports(&alice.pubkey()) - alice0, rent1, "creator gets the rent back");
    assert!(!t.exists(&pot1), "pot closed");
    println!("ok   balances after settle: fee 0.005, bob +0.195, alice rent back, pot closed");

    // Leave before the pot fills.
    t.ok("open_pot 2 (heist, 4 seats)", open_ix(&alice.pubkey(), 2, pot_args(2, 4, stake, 4, now + 600, now + 3_600)), &[&alice]);
    let pot2 = pot_of(&alice.pubkey(), 2);
    let carol0 = t.lamports(&carol.pubkey());
    t.ok("carol joins pot 2", join_ix(&carol.pubkey(), pot2, None), &[&carol]);
    let none = t.none();
    let leave = Instruction { program_id: program, accounts: vec![AccountMeta::new(carol.pubkey(), true), AccountMeta::new(pot2, false), none.clone(), none.clone(), none.clone()], data: disc("leave_pot") };
    t.ok("carol leaves pot 2", leave, &[&carol]);
    assert!(carol0 - t.lamports(&carol.pubkey()) < 20_000, "carol got her stake back (minus fees)");
    t.ok("alice joins pot 2", join_ix(&alice.pubkey(), pot2, None), &[&alice]);
    t.ok("bob joins pot 2", join_ix(&bob.pubkey(), pot2, None), &[&bob]);
    let lock = |who: &Pubkey| Instruction { program_id: program, accounts: vec![AccountMeta::new_readonly(*who, true), AccountMeta::new(pot2, false)], data: disc("lock_pot") };
    t.refused("bob locks alice's pot", lock(&bob.pubkey()), &[&bob], "NotYourPot");
    t.ok("alice locks pot 2 with 2 of 4", lock(&alice.pubkey()), &[&alice]);

    let refund_ix = |caller: &Pubkey, creator: &Pubkey, pot: Pubkey, tok: Option<Pubkey>, rest: &[Pubkey]| {
        let none = AccountMeta::new_readonly(program, false);
        let (v, tp) = match tok {
            Some(v) => (AccountMeta::new(v, false), AccountMeta::new_readonly(token, false)),
            None => (none.clone(), none),
        };
        let mut accounts = vec![AccountMeta::new_readonly(*caller, true), AccountMeta::new(*creator, false), AccountMeta::new(pot, false), v, tp];
        accounts.extend(rest.iter().map(|k| AccountMeta::new(*k, false)));
        Instruction { program_id: program, accounts, data: disc("refund_pot") }
    };
    t.refused("refund before the deadline", refund_ix(&carol.pubkey(), &alice.pubkey(), pot2, None, &[alice.pubkey(), bob.pubkey()]), &[&carol], "RefundNotDue");
    // Switch stakes off again: the pot must still be refundable.
    let ix = set_ix(&t, false, 250, &[sol]);
    t.ok("stakes switched off again", ix, &[&admin]);
    t.set_time(now + 3_600);
    t.refused("settle after the referee's time", settle_ix(&referee.pubkey(), &alice.pubkey(), pot2, None, &[0], &[10_000], &[fee_wallet.pubkey(), alice.pubkey()]), &[&referee], "RefundDue");
    t.refused("refund in the wrong seat order", refund_ix(&carol.pubkey(), &alice.pubkey(), pot2, None, &[bob.pubkey(), alice.pubkey()]), &[&carol], "WrongRecipients");
    let bob0 = t.lamports(&bob.pubkey());
    t.ok("carol (anyone) triggers the refund", refund_ix(&carol.pubkey(), &alice.pubkey(), pot2, None, &[alice.pubkey(), bob.pubkey()]), &[&carol]);
    assert_eq!(t.lamports(&bob.pubkey()) - bob0, stake, "bob refunded in full");
    assert!(!t.exists(&pot2));
    println!("ok   refund paid in full with stakes switched off, pot closed");

    // SPL pot (a USDC-like mint, 6 decimals).
    let now = now + 3_600;
    let usdc = t.new_mint(&admin, 6);
    let ix = set_ix(&t, true, 0, &[sol]);
    t.ok("stakes on, SOL only, fee 0", ix, &[&admin]);
    let (pot3, _) = (pot_of(&alice.pubkey(), 3), ());
    let (vault3, _) = Pubkey::find_program_address(&[b"vault", pot3.as_ref()], &program);
    let open_tok = |id: u64, mint: Pubkey, args: Vec<u8>| {
        let mut d = disc("open_token_pot");
        d.extend(args);
        let pot = pot_of(&alice.pubkey(), id);
        let (vault, _) = Pubkey::find_program_address(&[b"vault", pot.as_ref()], &program);
        Instruction {
            program_id: program,
            accounts: vec![AccountMeta::new(alice.pubkey(), true), AccountMeta::new_readonly(stake_config, false), AccountMeta::new(pot, false), AccountMeta::new_readonly(mint, false), AccountMeta::new(vault, false), AccountMeta::new_readonly(token, false), AccountMeta::new_readonly(system, false)],
            data: d,
        }
    };
    let usdc_stake = 5_000_000; // 5 USDC
    t.refused("USDC pot before USDC is on the list", open_tok(3, usdc, pot_args(3, 5, usdc_stake, 2, now + 600, now + 3_600)), &[&alice], "MintNotAllowed");
    let ix = set_ix(&t, true, 0, &[sol, usdc]);
    t.ok("allowlist SOL + USDC", ix, &[&admin]);
    t.ok("open_token_pot (packs, 2 seats, 5 USDC)", open_tok(3, usdc, pot_args(3, 5, usdc_stake, 2, now + 600, now + 3_600)), &[&alice]);
    let a_tok = t.token_account(&admin, &usdc, &alice.pubkey(), 20_000_000);
    let b_tok = t.token_account(&admin, &usdc, &bob.pubkey(), 20_000_000);
    let c_tok = t.token_account(&admin, &usdc, &carol.pubkey(), 20_000_000);
    t.refused("bob pays with carol's token account", join_ix(&bob.pubkey(), pot3, Some((c_tok, vault3))), &[&bob], "WrongRecipients");
    t.ok("alice joins with USDC", join_ix(&alice.pubkey(), pot3, Some((a_tok, vault3))), &[&alice]);
    t.ok("bob joins with USDC", join_ix(&bob.pubkey(), pot3, Some((b_tok, vault3))), &[&bob]);
    assert_eq!(t.token_balance(&vault3), 2 * usdc_stake);
    t.refused("settle into carol's token account", settle_ix(&referee.pubkey(), &alice.pubkey(), pot3, Some(vault3), &[0, 1], &[5_000, 5_000], &[a_tok, c_tok]), &[&referee], "WrongRecipients");
    t.send_tokens(&carol, &c_tok, &vault3, 1); // A gift to the vault must not trap the stakes.
    t.ok("referee settles a draw 50/50, with a stranger's token in the vault", settle_ix(&referee.pubkey(), &alice.pubkey(), pot3, Some(vault3), &[0, 1], &[5_000, 5_000], &[a_tok, b_tok]), &[&referee]);
    assert_eq!(t.token_balance(&a_tok), 20_000_000);
    assert_eq!(t.token_balance(&b_tok), 20_000_001, "the gift goes to the last recipient");
    assert!(!t.exists(&pot3) && !t.exists(&vault3), "pot and vault closed");
    println!("ok   USDC draw paid back 5/5, vault and pot closed");

    // The same gift before a refund, with one player and with none.
    for (id, players) in [(4u64, 1usize), (5, 0)] {
        t.ok("open_token_pot", open_tok(id, usdc, pot_args(id, 5, usdc_stake, 2, now + 600, now + 3_600)), &[&alice]);
        let pot = pot_of(&alice.pubkey(), id);
        let vault = Pubkey::find_program_address(&[b"vault", pot.as_ref()], &program).0;
        let before = t.token_balance(&b_tok) + t.token_balance(&a_tok);
        if players == 1 {
            t.ok("bob joins", join_ix(&bob.pubkey(), pot, Some((b_tok, vault))), &[&bob]);
        }
        t.send_tokens(&carol, &c_tok, &vault, 7);
        t.set_time(now + 600);
        if players == 0 {
            t.refused("gift of an empty pot to carol", refund_ix(&carol.pubkey(), &alice.pubkey(), pot, Some(vault), &[c_tok]), &[&carol], "WrongRecipients");
        }
        let to = if players == 1 { b_tok } else { a_tok };
        t.ok("refund with a stranger's token in the vault", refund_ix(&carol.pubkey(), &alice.pubkey(), pot, Some(vault), &[to]), &[&carol]);
        assert_eq!(t.token_balance(&b_tok) + t.token_balance(&a_tok), before + 7);
        assert!(!t.exists(&pot) && !t.exists(&vault), "pot and vault closed");
        t.set_time(now);
    }

    // Ranked battle (game 16): one against one, never a group.
    t.refused("ranked pot with 3 seats", open_ix(&alice.pubkey(), 6, pot_args(6, 16, stake, 3, now + 600, now + 3_600)), &[&alice], "BadPot");
    t.ok("ranked pot with 2 seats", open_ix(&alice.pubkey(), 6, pot_args(6, 16, stake, 2, now + 600, now + 3_600)), &[&alice]);
    // A stake too small for an empty wallet could never be refunded to a player who spent everything else.
    let least = t.svm.minimum_balance_for_rent_exemption(0);
    t.refused("SOL stake below the rent minimum", open_ix(&alice.pubkey(), 7, pot_args(7, 2, least - 1, 2, now + 600, now + 3_600)), &[&alice], "BadPot");
    t.ok("SOL stake at the rent minimum", open_ix(&alice.pubkey(), 7, pot_args(7, 2, least, 2, now + 600, now + 3_600)), &[&alice]);
    println!("ALL STAKES CHECKS PASSED");
}

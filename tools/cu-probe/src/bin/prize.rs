//! cargo +1.97.1 run --release --bin prize -- <chartrunner_arcade.so built with --features stakes>
//! Runs the prepared prize vault in LiteSVM: the off switch, a prize from opening to the last payment, every way in which
//! somebody could take money too early or to the wrong place, a stopped award, a referee who never answers, and a winner who
//! never shows up. Exits 1 on the first unexpected result.
use cu_probe::*;
use litesvm::LiteSVM;
use solana_address::Address as Pubkey;
use solana_instruction::{AccountMeta, Instruction};
use solana_signer::Signer;
use std::str::FromStr;

const DAY: i64 = 24 * 60 * 60;
const USDC: u64 = 1_000_000;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let program = Pubkey::from_str("hfWG7Ci2XjF9ywAZKdv2HqnwYsMV3xDxxoeeTUqZCVP").unwrap();
    let mut t = T { svm: LiteSVM::new(), program, system: Pubkey::from_str(SYSTEM).unwrap(), token: Pubkey::from_str(TOKEN).unwrap() };
    t.svm.add_program_from_file(program, &a[1]).unwrap();
    let now: i64 = 1_800_000_000;
    t.set_time(now);
    let (system, token) = (t.system, t.token);

    let (admin, sponsor, referee, thief) = (t.wallet(10), t.wallet(5), t.wallet(1), t.wallet(1));
    let (alice, bob) = (t.wallet(1), t.wallet(1));
    let (config, _) = Pubkey::find_program_address(&[b"config"], &program);
    let (stake_config, _) = Pubkey::find_program_address(&[b"stake_config"], &program);
    let prize_of = |id: u64| Pubkey::find_program_address(&[b"prize", sponsor.pubkey().as_ref(), &id.to_le_bytes()], &program).0;
    let vault_of = |id: u64| Pubkey::find_program_address(&[b"vault", prize_of(id).as_ref()], &program).0;
    let nobody = Pubkey::new_from_array([0; 32]);

    let mut d = disc("init_config");
    d.extend_from_slice(admin.pubkey().as_ref());
    t.ok("init_config", Instruction { program_id: program, accounts: vec![AccountMeta::new(admin.pubkey(), true), AccountMeta::new(config, false), AccountMeta::new_readonly(system, false)], data: d }, &[&admin]);
    let mut d = disc("init_stake_config");
    d.extend_from_slice(referee.pubkey().as_ref());
    d.extend_from_slice(admin.pubkey().as_ref());
    t.ok("init_stake_config (off)", Instruction { program_id: program, accounts: vec![AccountMeta::new(admin.pubkey(), true), AccountMeta::new_readonly(config, false), AccountMeta::new(stake_config, false), AccountMeta::new_readonly(system, false)], data: d }, &[&admin]);

    let usdc = t.new_mint(&admin, 6);
    let other = t.new_mint(&admin, 6);
    let s_tok = t.token_account(&admin, &usdc, &sponsor.pubkey(), 10_000 * USDC);
    let s_other = t.token_account(&admin, &other, &sponsor.pubkey(), 10_000 * USDC);
    let a_tok = t.token_account(&admin, &usdc, &alice.pubkey(), 0);
    let b_tok = t.token_account(&admin, &usdc, &bob.pubkey(), 0);
    let t_tok = t.token_account(&admin, &usdc, &thief.pubkey(), 100);

    let set_ix = |enabled: bool| {
        let mut d = disc("set_stake_config");
        d.push(enabled as u8);
        d.extend_from_slice(referee.pubkey().as_ref());
        d.extend_from_slice(&0u16.to_le_bytes());
        d.extend_from_slice(admin.pubkey().as_ref());
        d.extend_from_slice(&1u32.to_le_bytes());
        d.extend_from_slice(usdc.as_ref());
        Instruction { program_id: program, accounts: vec![AccountMeta::new_readonly(admin.pubkey(), true), AccountMeta::new(stake_config, false)], data: d }
    };
    let open_ix = |id: u64, mint: Pubkey, from: Pubkey, amounts: &[u64], cup: [u8; 32], start: i64, end: i64, until: i64| {
        let mut d = disc("open_prize");
        d.extend_from_slice(&id.to_le_bytes());
        d.extend_from_slice(&cup);
        d.extend_from_slice(&(amounts.len() as u32).to_le_bytes());
        for x in amounts {
            d.extend_from_slice(&x.to_le_bytes());
        }
        for x in [start, end, until] {
            d.extend_from_slice(&x.to_le_bytes());
        }
        let accounts = vec![
            AccountMeta::new(sponsor.pubkey(), true),
            AccountMeta::new_readonly(stake_config, false),
            AccountMeta::new(prize_of(id), false),
            AccountMeta::new_readonly(mint, false),
            AccountMeta::new(vault_of(id), false),
            AccountMeta::new(from, false),
            AccountMeta::new_readonly(token, false),
            AccountMeta::new_readonly(system, false),
        ];
        Instruction { program_id: program, accounts, data: d }
    };
    let award_ix = |who: &Pubkey, id: u64, winners: &[Pubkey], result: [u8; 32]| {
        let mut d = disc("award_prize");
        d.extend_from_slice(&(winners.len() as u32).to_le_bytes());
        for w in winners {
            d.extend_from_slice(w.as_ref());
        }
        d.extend_from_slice(&result);
        Instruction { program_id: program, accounts: vec![AccountMeta::new_readonly(*who, true), AccountMeta::new(prize_of(id), false)], data: d }
    };
    let stop_ix = |who: &Pubkey, id: u64, next: &Pubkey| {
        let mut d = disc("stop_award");
        d.extend_from_slice(next.as_ref());
        Instruction { program_id: program, accounts: vec![AccountMeta::new_readonly(*who, true), AccountMeta::new_readonly(stake_config, false), AccountMeta::new(prize_of(id), false)], data: d }
    };
    let pay_ix = |caller: &Pubkey, id: u64, vault: Pubkey, place: u8, to: Pubkey| {
        let mut d = disc("pay_prize");
        d.push(place);
        Instruction { program_id: program, accounts: vec![AccountMeta::new_readonly(*caller, true), AccountMeta::new(prize_of(id), false), AccountMeta::new(vault, false), AccountMeta::new(to, false), AccountMeta::new_readonly(token, false)], data: d }
    };
    let close_ix = |caller: &Pubkey, id: u64, rent_to: Pubkey, to: Pubkey| {
        let accounts = vec![AccountMeta::new_readonly(*caller, true), AccountMeta::new(rent_to, false), AccountMeta::new(prize_of(id), false), AccountMeta::new(vault_of(id), false), AccountMeta::new(to, false), AccountMeta::new_readonly(token, false)];
        Instruction { program_id: program, accounts, data: disc("close_prize") }
    };

    let cup = [7u8; 32];
    let result = [9u8; 32];
    let three = [300 * USDC, 150 * USDC, 50 * USDC];
    let (start, end, until) = (now + DAY, now + 2 * DAY, now + 5 * DAY);
    let (sp, th) = (sponsor.pubkey(), thief.pubkey());

    // Opening.
    t.refused("open_prize while switched off", open_ix(1, usdc, s_tok, &three, cup, start, end, until), &[&sponsor], "StakesOff");
    t.ok("switched on, USDC allowed", set_ix(true), &[&admin]);
    t.refused("a currency that is not on the list", open_ix(1, other, s_other, &three, cup, start, end, until), &[&sponsor], "MintNotAllowed");
    t.refused("without a cup", open_ix(1, usdc, s_tok, &three, [0; 32], start, end, until), &[&sponsor], "BadPrize");
    t.refused("no time for the referee", open_ix(1, usdc, s_tok, &three, cup, start, end, end + DAY - 1), &[&sponsor], "BadPrize");
    t.refused("more than the sponsor has", open_ix(1, usdc, s_tok, &[10_001 * USDC], cup, start, end, until), &[&sponsor], "insufficient funds");
    t.refused("paid from another's account", open_ix(1, usdc, t_tok, &[50], cup, start, end, until), &[&sponsor], "owner does not match");
    t.refused("paid in another token", open_ix(1, usdc, s_other, &three, cup, start, end, until), &[&sponsor], "Mint");
    assert!(!t.exists(&prize_of(1)) && !t.exists(&vault_of(1)), "a refused opening leaves nothing behind");
    let rent0 = t.lamports(&sp);
    t.ok("open_prize 300/150/50 USDC", open_ix(1, usdc, s_tok, &three, cup, start, end, until), &[&sponsor]);
    assert_eq!((t.token_balance(&vault_of(1)), t.token_balance(&s_tok)), (500 * USDC, 9_500 * USDC));

    // Before the start: only the sponsor, all of it.
    t.refused("a stranger closes the prize", close_ix(&th, 1, sp, s_tok), &[&thief], "WrongTime");
    t.refused("the sponsor's money to a stranger", close_ix(&sp, 1, sp, t_tok), &[&sponsor], "WrongRecipients");
    t.refused("the rent to a stranger", close_ix(&sp, 1, th, s_tok), &[&sponsor], "WrongRecipients");
    t.ok("the sponsor takes it back before the start", close_ix(&sp, 1, sp, s_tok), &[&sponsor]);
    assert_eq!(t.token_balance(&s_tok), 10_000 * USDC);
    assert!(!t.exists(&prize_of(1)) && !t.exists(&vault_of(1)) && rent0 - t.lamports(&sp) < 30_000, "closed, rent back");

    // From the start on it is locked, whatever the switch says.
    t.ok("open_prize again", open_ix(2, usdc, s_tok, &three, cup, start, end, until), &[&sponsor]);
    t.ok("another prize", open_ix(3, usdc, s_tok, &three, cup, start, end, until), &[&sponsor]);
    t.ok("switched off", set_ix(false), &[&admin]);
    t.refused("award before the end", award_ix(&referee.pubkey(), 2, &[alice.pubkey(), bob.pubkey(), nobody], result), &[&referee], "WrongTime");
    t.set_time(start);
    t.refused("the sponsor takes it back after the start", close_ix(&sp, 2, sp, s_tok), &[&sponsor], "WrongTime");
    t.set_time(end);
    t.refused("payment without an award", pay_ix(&th, 2, vault_of(2), 0, t_tok), &[&thief], "WrongTime");
    t.refused("the sponsor awards", award_ix(&sp, 2, &[sp, bob.pubkey(), nobody], result), &[&sponsor], "NotReferee");
    t.refused("the admin awards", award_ix(&admin.pubkey(), 2, &[alice.pubkey(), bob.pubkey(), nobody], result), &[&admin], "NotReferee");
    t.refused("two winners for three places", award_ix(&referee.pubkey(), 2, &[alice.pubkey(), bob.pubkey()], result), &[&referee], "BadWinners");
    t.refused("one winner twice", award_ix(&referee.pubkey(), 2, &[alice.pubkey(), alice.pubkey(), nobody], result), &[&referee], "BadWinners");
    t.refused("award without a result", award_ix(&referee.pubkey(), 2, &[alice.pubkey(), bob.pubkey(), nobody], [0; 32]), &[&referee], "BadWinners");

    // A stolen referee key names the thief; the admin stops it during the review time.
    t.ok("a stolen key awards the thief", award_ix(&referee.pubkey(), 2, &[th, bob.pubkey(), nobody], result), &[&referee]);
    t.refused("second award on top", award_ix(&referee.pubkey(), 2, &[alice.pubkey(), bob.pubkey(), nobody], result), &[&referee], "WrongTime");
    t.set_time(end + DAY - 1);
    t.refused("the thief is paid during the review", pay_ix(&th, 2, vault_of(2), 0, t_tok), &[&thief], "WrongTime");
    t.refused("the sponsor stops the award", stop_ix(&sp, 2, &sp), &[&sponsor], "NotAdmin");
    t.ok("the admin stops the award, new referee", stop_ix(&admin.pubkey(), 2, &alice.pubkey()), &[&admin]);
    t.set_time(end + DAY);
    t.refused("the stopped award is paid", pay_ix(&th, 2, vault_of(2), 0, t_tok), &[&thief], "WrongTime");
    t.refused("the old referee awards again", award_ix(&referee.pubkey(), 2, &[th, bob.pubkey(), nobody], result), &[&referee], "NotReferee");
    t.ok("the new referee awards alice and bob, third place empty", award_ix(&alice.pubkey(), 2, &[alice.pubkey(), bob.pubkey(), nobody], result), &[&alice]);

    // Payment, one place at a time, by anyone.
    t.set_time(end + 2 * DAY);
    t.refused("stopping after the review", stop_ix(&admin.pubkey(), 2, &admin.pubkey()), &[&admin], "WrongTime");
    t.refused("alice's prize to the caller", pay_ix(&th, 2, vault_of(2), 0, t_tok), &[&thief], "WrongRecipients");
    t.refused("from another prize's vault", pay_ix(&th, 2, vault_of(3), 0, a_tok), &[&thief], "ConstraintSeeds");
    t.refused("the empty place", pay_ix(&th, 2, vault_of(2), 2, t_tok), &[&thief], "NothingToPay");
    t.refused("a fourth place", pay_ix(&th, 2, vault_of(2), 3, t_tok), &[&thief], "NothingToPay");
    t.ok("anyone pays the first place", pay_ix(&th, 2, vault_of(2), 0, a_tok), &[&thief]);
    t.refused("the first place twice", pay_ix(&th, 2, vault_of(2), 0, a_tok), &[&thief], "NothingToPay");
    t.refused("closing while bob is unpaid", close_ix(&sp, 2, sp, s_tok), &[&sponsor], "WrongTime");
    t.ok("the second place", pay_ix(&th, 2, vault_of(2), 1, b_tok), &[&thief]);
    assert_eq!((t.token_balance(&a_tok), t.token_balance(&b_tok), t.token_balance(&vault_of(2))), (300 * USDC, 150 * USDC, 50 * USDC));
    t.send_tokens(&thief, &t_tok, &vault_of(2), 5); // A gift to the vault must not trap the rest.
    let s0 = t.token_balance(&s_tok);
    t.ok("anyone closes it, the empty place goes back", close_ix(&th, 2, sp, s_tok), &[&thief]);
    assert_eq!(t.token_balance(&s_tok) - s0, 50 * USDC + 5);
    assert!(!t.exists(&prize_of(2)) && !t.exists(&vault_of(2)));

    // A referee who never answers.
    t.set_time(until - 1);
    t.refused("closing before the referee's deadline", close_ix(&sp, 3, sp, s_tok), &[&sponsor], "WrongTime");
    t.set_time(until);
    t.refused("award after the deadline", award_ix(&referee.pubkey(), 3, &[alice.pubkey(), bob.pubkey(), nobody], result), &[&referee], "WrongTime");
    let s0 = t.token_balance(&s_tok);
    t.ok("no award: all of it back to the sponsor", close_ix(&th, 3, sp, s_tok), &[&thief]);
    assert_eq!(t.token_balance(&s_tok) - s0, 500 * USDC);

    // An award in the last second is still reviewed; a winner who never takes the prize.
    let now = until;
    let (start, end, until) = (now + 1, now + 2, now + 2 + DAY);
    t.ok("switched on", set_ix(true), &[&admin]);
    let ten = [USDC; 10];
    t.ok("open_prize with ten places", open_ix(4, usdc, s_tok, &ten, cup, start, end, until), &[&sponsor]);
    t.refused("eleven places", open_ix(5, usdc, s_tok, &[USDC; 11], cup, start, end, until), &[&sponsor], "BadPrize");
    t.set_time(until - 1);
    let mut winners: Vec<Pubkey> = (0..9).map(|_| t.wallet(1).pubkey()).collect();
    winners.push(alice.pubkey());
    t.ok("award of ten places in the last second", award_ix(&referee.pubkey(), 4, &winners, result), &[&referee]);
    t.set_time(until);
    t.refused("the sponsor closes during the review", close_ix(&sp, 4, sp, s_tok), &[&sponsor], "WrongTime");
    let paid_from = until - 1 + DAY;
    t.set_time(paid_from);
    t.ok("the tenth place, the others are open", pay_ix(&th, 4, vault_of(4), 9, a_tok), &[&thief]);
    t.set_time(paid_from + 90 * DAY - 1);
    t.refused("closing before the claim time is over", close_ix(&sp, 4, sp, s_tok), &[&sponsor], "WrongTime");
    t.set_time(paid_from + 90 * DAY);
    let s0 = t.token_balance(&s_tok);
    t.ok("nine places nobody took go back", close_ix(&th, 4, sp, s_tok), &[&thief]);
    assert_eq!(t.token_balance(&s_tok) - s0, 9 * USDC);
    println!("ALL PRIZE CHECKS PASSED");
}

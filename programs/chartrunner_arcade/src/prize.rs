//! PRIZE VAULT (prepared, not live): a sponsor's cup prize, locked before the cup starts and paid by the program's rules.
//!
//! Same cargo feature and same switch as the pots (stakes.rs), so the deployed program does not have it.
//!
//! No custody: the sponsor pays the whole prize into the vault `["vault", prize]` when opening it. Nobody holds a key to it.
//!
//! ```text
//! open_prize   (sponsor)  the amounts per place are fixed here, the full sum moves into the vault
//! award_prize  (referee)  after the cup's end: one wallet per place, plus the hash of the published result
//! stop_award   (admin)    during the review time: takes a wrong award back and names a new referee
//! pay_prize    (anyone)   after the review time: one place, only to that winner's token account
//! close_prize  (sponsor before the start; anyone once it is over) the rest goes back to the sponsor
//! ```
//!
//! The sponsor cannot take the prize back between the start of the cup and the referee's deadline, and nobody can pay it
//! to a wallet that was not visible on-chain for the whole review time. A place is paid on its own, so one winner whose
//! account does not work holds up nobody else.
//!
//! The referee may name any wallet: the program cannot know who won. That is what the review time and `stop_award` are for.
//! Legal review and an audit are required before any mainnet use; see the README.

/// The prize PDA: `["prize", sponsor, id u64 le]`.
pub const PRIZE_SEED: &[u8] = b"prize";
pub const MAX_PLACES: usize = 10;
/// Between the award and the first payment: time to compare the award with the published result.
pub const REVIEW_SECONDS: i64 = 24 * 60 * 60;
/// The referee gets at least this long after the cup's end (winners are checked before they are named).
pub const MIN_AWARD_SECONDS: i64 = 24 * 60 * 60;
/// The sponsor's money is locked for the referee at most this long, counted from the opening.
pub const MAX_LOCK_SECONDS: i64 = 90 * 24 * 60 * 60;
/// How long an awarded place can be paid. Then what is left goes back to the sponsor.
pub const CLAIM_SECONDS: i64 = 90 * 24 * 60 * 60;

/// Whether a prize with these amounts and times may be opened; the sum of the amounts if so.
pub fn valid_prize(amounts: &[u64], now: i64, starts_at: i64, ends_at: i64, award_until: i64) -> Option<u64> {
    let times = now < starts_at
        && starts_at < ends_at
        && ends_at.checked_add(MIN_AWARD_SECONDS)? <= award_until
        && award_until <= now.checked_add(MAX_LOCK_SECONDS)?;
    if !times || amounts.is_empty() || amounts.len() > MAX_PLACES || amounts.contains(&0) {
        return None;
    }
    amounts.iter().try_fold(0u64, |sum, a| sum.checked_add(*a))
}

/// Where a prize stands in time. `payable_from` is 0 while no award stands.
#[derive(Clone, Copy, Debug)]
pub struct Times {
    pub starts_at: i64,
    pub ends_at: i64,
    pub award_until: i64,
    pub payable_from: i64,
}

impl Times {
    pub fn can_award(&self, now: i64) -> bool {
        self.payable_from == 0 && now >= self.ends_at && now < self.award_until
    }
    /// Once payments may have begun, an award is final.
    pub fn can_stop(&self, now: i64) -> bool {
        self.payable_from == 0 || now < self.payable_from
    }
    pub fn can_pay(&self, now: i64) -> bool {
        self.payable_from != 0 && now >= self.payable_from
    }
    /// Anyone may close: no award came in time, or an award is fully paid or was open long enough.
    pub fn is_over(&self, now: i64, all_paid: bool) -> bool {
        if self.payable_from == 0 {
            return now >= self.award_until;
        }
        now >= self.payable_from && (all_paid || now >= self.payable_from + CLAIM_SECONDS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 24 * 60 * 60;
    const NOW: i64 = 1_800_000_000;

    #[test]
    fn prize_rules() {
        let ok = |a: &[u64], s, e, u| valid_prize(a, NOW, NOW + s, NOW + e, NOW + u);
        assert_eq!(ok(&[300, 150, 50], DAY, 2 * DAY, 5 * DAY), Some(500));
        assert_eq!(ok(&[1; MAX_PLACES], DAY, 2 * DAY, 5 * DAY), Some(MAX_PLACES as u64));
        assert_eq!(ok(&[1; MAX_PLACES + 1], DAY, 2 * DAY, 5 * DAY), None, "too many places");
        assert_eq!(ok(&[], DAY, 2 * DAY, 5 * DAY), None, "no place");
        assert_eq!(ok(&[1, 0], DAY, 2 * DAY, 5 * DAY), None, "a place without a prize");
        assert_eq!(ok(&[u64::MAX, 1], DAY, 2 * DAY, 5 * DAY), None, "sum overflows");
        assert_eq!(ok(&[1], 0, 2 * DAY, 5 * DAY), None, "already started");
        assert_eq!(ok(&[1], DAY, DAY, 5 * DAY), None, "no duration");
        assert_eq!(ok(&[1], DAY, 2 * DAY, 3 * DAY - 1), None, "no time for the referee");
        assert_eq!(ok(&[1], DAY, 2 * DAY, MAX_LOCK_SECONDS + 1), None, "locked too long");
        assert_eq!(valid_prize(&[1], NOW, NOW + 1, i64::MAX, i64::MAX), None, "times overflow");
    }

    #[test]
    fn times_without_an_award() {
        let t = Times { starts_at: NOW, ends_at: NOW + DAY, award_until: NOW + 3 * DAY, payable_from: 0 };
        assert!(!t.can_award(NOW + DAY - 1), "the cup still runs");
        assert!(t.can_award(NOW + DAY) && t.can_award(NOW + 3 * DAY - 1));
        assert!(!t.can_award(NOW + 3 * DAY), "too late");
        assert!(!t.can_pay(NOW + 3 * DAY));
        assert!(!t.is_over(NOW + 3 * DAY - 1, true) && t.is_over(NOW + 3 * DAY, false));
    }

    #[test]
    fn times_with_an_award() {
        let paid_from = NOW + 4 * DAY;
        let t = Times { starts_at: NOW, ends_at: NOW + DAY, award_until: NOW + 3 * DAY + 1, payable_from: paid_from };
        assert!(!t.can_award(NOW + 3 * DAY), "an award stands until it is stopped");
        assert!(t.can_stop(paid_from - 1) && !t.can_stop(paid_from));
        assert!(!t.can_pay(paid_from - 1) && t.can_pay(paid_from));
        assert!(!t.is_over(paid_from - 1, true), "under review, although the referee's deadline is over");
        assert!(t.is_over(paid_from, true) && !t.is_over(paid_from, false));
        assert!(!t.is_over(paid_from + CLAIM_SECONDS - 1, false) && t.is_over(paid_from + CLAIM_SECONDS, false));
    }
}

// ---- On-chain part (feature `stakes` only) ----

#[cfg(feature = "stakes")]
pub use chain::*;

#[cfg(feature = "stakes")]
mod chain {
    use super::*;
    use crate::{create_vault, ArcadeError, StakeConfig, STAKE_CONFIG_SEED, VAULT_SEED};
    use anchor_lang::prelude::*;
    use anchor_spl::token::{self, CloseAccount, Mint, Token, TokenAccount, Transfer};

    /// A place the referee gave to nobody; its amount goes back to the sponsor.
    pub const NOBODY: Pubkey = Pubkey::new_from_array([0; 32]);

    #[account]
    #[derive(InitSpace)]
    pub struct Prize {
        pub sponsor: Pubkey,
        pub id: u64,
        /// Hash of the cup's public registration: which cup and which rules this prize belongs to.
        pub cup: [u8; 32],
        pub mint: Pubkey,
        /// Copied from the stake config when the prize opens; only `stop_award` replaces it.
        pub referee: Pubkey,
        pub starts_at: i64,
        pub ends_at: i64,
        pub award_until: i64,
        /// 0 while no award stands.
        pub payable_from: i64,
        /// Hash of the published result behind the award.
        pub result: [u8; 32],
        /// Per place, in base units of the mint.
        #[max_len(MAX_PLACES)]
        pub amounts: Vec<u64>,
        /// Per place; empty while no award stands.
        #[max_len(MAX_PLACES)]
        pub winners: Vec<Pubkey>,
        #[max_len(MAX_PLACES)]
        pub paid: Vec<bool>,
        pub bump: u8,
        pub vault_bump: u8,
    }

    impl Prize {
        fn times(&self) -> Times {
            Times { starts_at: self.starts_at, ends_at: self.ends_at, award_until: self.award_until, payable_from: self.payable_from }
        }
        fn all_paid(&self) -> bool {
            self.winners.iter().zip(&self.paid).all(|(w, paid)| *paid || *w == NOBODY)
        }
    }

    #[event]
    pub struct PrizeOpened {
        pub prize: Pubkey,
        pub cup: [u8; 32],
        pub sponsor: Pubkey,
        pub mint: Pubkey,
        pub amounts: Vec<u64>,
    }

    #[event]
    pub struct PrizeAwarded {
        pub prize: Pubkey,
        pub winners: Vec<Pubkey>,
        pub result: [u8; 32],
        pub payable_from: i64,
    }

    #[event]
    pub struct AwardStopped {
        pub prize: Pubkey,
        pub referee: Pubkey,
    }

    #[event]
    pub struct PrizePaid {
        pub prize: Pubkey,
        /// 0 is the first place.
        pub place: u8,
        pub winner: Pubkey,
        pub amount: u64,
    }

    #[event]
    pub struct PrizeClosed {
        pub prize: Pubkey,
        pub returned: u64,
    }

    // -- accounts --

    #[derive(Accounts)]
    #[instruction(id: u64)]
    pub struct OpenPrize<'info> {
        #[account(mut)]
        pub sponsor: Signer<'info>,
        #[account(seeds = [STAKE_CONFIG_SEED], bump = stake_config.bump)]
        pub stake_config: Box<Account<'info, StakeConfig>>,
        #[account(init, payer = sponsor, space = 8 + Prize::INIT_SPACE, seeds = [PRIZE_SEED, sponsor.key().as_ref(), &id.to_le_bytes()], bump)]
        pub prize: Box<Account<'info, Prize>>,
        pub mint: Box<Account<'info, Mint>>,
        /// CHECK: the vault PDA `["vault", prize]`, created here as a token account of `mint` owned by the prize.
        #[account(mut, seeds = [VAULT_SEED, prize.key().as_ref()], bump)]
        pub vault: UncheckedAccount<'info>,
        #[account(mut)]
        pub sponsor_token: Box<Account<'info, TokenAccount>>,
        pub token_program: Program<'info, Token>,
        pub system_program: Program<'info, System>,
    }

    #[derive(Accounts)]
    pub struct AwardPrize<'info> {
        #[account(address = prize.referee @ ArcadeError::NotReferee)]
        pub referee: Signer<'info>,
        #[account(mut, seeds = [PRIZE_SEED, prize.sponsor.as_ref(), &prize.id.to_le_bytes()], bump = prize.bump)]
        pub prize: Account<'info, Prize>,
    }

    #[derive(Accounts)]
    pub struct StopAward<'info> {
        #[account(address = stake_config.admin @ ArcadeError::NotAdmin)]
        pub admin: Signer<'info>,
        #[account(seeds = [STAKE_CONFIG_SEED], bump = stake_config.bump)]
        pub stake_config: Account<'info, StakeConfig>,
        #[account(mut, seeds = [PRIZE_SEED, prize.sponsor.as_ref(), &prize.id.to_le_bytes()], bump = prize.bump)]
        pub prize: Account<'info, Prize>,
    }

    #[derive(Accounts)]
    #[instruction(place: u8)]
    pub struct PayPrize<'info> {
        /// Anyone may trigger a payment that is due; they pay only the fee.
        pub caller: Signer<'info>,
        #[account(mut, seeds = [PRIZE_SEED, prize.sponsor.as_ref(), &prize.id.to_le_bytes()], bump = prize.bump)]
        pub prize: Account<'info, Prize>,
        #[account(mut, seeds = [VAULT_SEED, prize.key().as_ref()], bump = prize.vault_bump)]
        pub vault: Account<'info, TokenAccount>,
        /// Any token account of the prize's mint that belongs to the winner of this place (checked in the handler).
        #[account(mut)]
        pub winner_token: Account<'info, TokenAccount>,
        pub token_program: Program<'info, Token>,
    }

    #[derive(Accounts)]
    pub struct ClosePrize<'info> {
        /// The sponsor before the cup starts, anyone once the prize is over.
        pub caller: Signer<'info>,
        /// CHECK: receives the rent of the prize and its vault; must be the sponsor.
        #[account(mut, address = prize.sponsor @ ArcadeError::WrongRecipients)]
        pub sponsor: UncheckedAccount<'info>,
        #[account(mut, close = sponsor, seeds = [PRIZE_SEED, prize.sponsor.as_ref(), &prize.id.to_le_bytes()], bump = prize.bump)]
        pub prize: Account<'info, Prize>,
        #[account(mut, seeds = [VAULT_SEED, prize.key().as_ref()], bump = prize.vault_bump)]
        pub vault: Account<'info, TokenAccount>,
        #[account(mut, constraint = sponsor_token.owner == prize.sponsor && sponsor_token.mint == prize.mint @ ArcadeError::WrongRecipients)]
        pub sponsor_token: Account<'info, TokenAccount>,
        pub token_program: Program<'info, Token>,
    }

    // -- handlers --

    pub fn do_open_prize(ctx: Context<OpenPrize>, id: u64, cup: [u8; 32], amounts: Vec<u64>, starts_at: i64, ends_at: i64, award_until: i64) -> Result<()> {
        let c = &ctx.accounts.stake_config;
        require!(c.enabled, ArcadeError::StakesOff);
        let mint = ctx.accounts.mint.key();
        require!(c.mints.contains(&mint), ArcadeError::MintNotAllowed);
        require!(cup != [0; 32], ArcadeError::BadPrize);
        let now = Clock::get()?.unix_timestamp;
        let total = valid_prize(&amounts, now, starts_at, ends_at, award_until).ok_or(error!(ArcadeError::BadPrize))?;
        create_vault(
            &ctx.accounts.sponsor.to_account_info(),
            &ctx.accounts.vault.to_account_info(),
            ctx.bumps.vault,
            &ctx.accounts.mint.to_account_info(),
            &ctx.accounts.prize.to_account_info(),
            &ctx.accounts.token_program,
            &ctx.accounts.system_program,
        )?;
        token::transfer(
            CpiContext::new(
                ctx.accounts.token_program.key(),
                Transfer { from: ctx.accounts.sponsor_token.to_account_info(), to: ctx.accounts.vault.to_account_info(), authority: ctx.accounts.sponsor.to_account_info() },
            ),
            total,
        )?;
        let referee = c.referee;
        let sponsor = ctx.accounts.sponsor.key();
        let p = &mut ctx.accounts.prize;
        p.sponsor = sponsor;
        p.id = id;
        p.cup = cup;
        p.mint = mint;
        p.referee = referee;
        p.starts_at = starts_at;
        p.ends_at = ends_at;
        p.award_until = award_until;
        p.payable_from = 0;
        p.result = [0; 32];
        p.amounts = amounts.clone();
        p.winners = Vec::new();
        p.paid = Vec::new();
        p.bump = ctx.bumps.prize;
        p.vault_bump = ctx.bumps.vault;
        emit!(PrizeOpened { prize: p.key(), cup, sponsor, mint, amounts });
        Ok(())
    }

    /// One wallet per place, in order; `NOBODY` for a place without a winner. Nothing is paid yet.
    pub fn do_award_prize(ctx: Context<AwardPrize>, winners: Vec<Pubkey>, result: [u8; 32]) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let p = &mut ctx.accounts.prize;
        require!(p.times().can_award(now), ArcadeError::WrongTime);
        require!(winners.len() == p.amounts.len() && result != [0; 32], ArcadeError::BadWinners);
        for (i, w) in winners.iter().enumerate() {
            require!(*w == NOBODY || !winners[..i].contains(w), ArcadeError::BadWinners);
        }
        p.payable_from = now.checked_add(REVIEW_SECONDS).ok_or(error!(ArcadeError::Overflow))?;
        p.result = result;
        p.paid = vec![false; winners.len()];
        p.winners = winners.clone();
        emit!(PrizeAwarded { prize: p.key(), winners, result, payable_from: p.payable_from });
        Ok(())
    }

    /// Takes an award back that is still under review and names the referee from now on (the same one after a mistake, a new
    /// one after a stolen key). The admin cannot award or withdraw. If the referee's deadline is over, the sponsor gets the
    /// prize back.
    pub fn do_stop_award(ctx: Context<StopAward>, referee: Pubkey) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let p = &mut ctx.accounts.prize;
        require!(p.times().can_stop(now), ArcadeError::WrongTime);
        p.payable_from = 0;
        p.result = [0; 32];
        p.winners = Vec::new();
        p.paid = Vec::new();
        p.referee = referee;
        emit!(AwardStopped { prize: p.key(), referee });
        Ok(())
    }

    pub fn do_pay_prize(ctx: Context<PayPrize>, place: u8) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let p = &ctx.accounts.prize;
        require!(p.times().can_pay(now), ArcadeError::WrongTime);
        let i = place as usize;
        let winner = *p.winners.get(i).ok_or(error!(ArcadeError::NothingToPay))?;
        require!(winner != NOBODY && !p.paid[i], ArcadeError::NothingToPay);
        let to = &ctx.accounts.winner_token;
        require!(to.owner == winner && to.mint == p.mint, ArcadeError::WrongRecipients);
        let amount = p.amounts[i];
        send(p, &ctx.accounts.vault, to, &ctx.accounts.token_program, amount)?;
        let p = &mut ctx.accounts.prize;
        p.paid[i] = true;
        emit!(PrizePaid { prize: p.key(), place, winner, amount });
        Ok(())
    }

    pub fn do_close_prize(ctx: Context<ClosePrize>) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let p = &ctx.accounts.prize;
        let withdrawn = ctx.accounts.caller.key() == p.sponsor && now < p.starts_at;
        require!(withdrawn || p.times().is_over(now, p.all_paid()), ArcadeError::WrongTime);
        // The whole balance, not the sum of the open places: anyone can send tokens to a vault, and it closes only empty.
        let rest = ctx.accounts.vault.amount;
        send(p, &ctx.accounts.vault, &ctx.accounts.sponsor_token, &ctx.accounts.token_program, rest)?;
        let id = p.id.to_le_bytes();
        let seeds: &[&[u8]] = &[PRIZE_SEED, p.sponsor.as_ref(), &id, &[p.bump]];
        token::close_account(CpiContext::new_with_signer(
            ctx.accounts.token_program.key(),
            CloseAccount { account: ctx.accounts.vault.to_account_info(), destination: ctx.accounts.sponsor.to_account_info(), authority: p.to_account_info() },
            &[seeds],
        ))?;
        emit!(PrizeClosed { prize: p.key(), returned: rest });
        Ok(())
    }

    fn send<'info>(p: &Account<'info, Prize>, vault: &Account<'info, TokenAccount>, to: &Account<'info, TokenAccount>, tp: &Program<'info, Token>, amount: u64) -> Result<()> {
        if amount == 0 {
            return Ok(());
        }
        let id = p.id.to_le_bytes();
        let seeds: &[&[u8]] = &[PRIZE_SEED, p.sponsor.as_ref(), &id, &[p.bump]];
        token::transfer(
            CpiContext::new_with_signer(tp.key(), Transfer { from: vault.to_account_info(), to: to.to_account_info(), authority: p.to_account_info() }, &[seeds]),
            amount,
        )
    }
}

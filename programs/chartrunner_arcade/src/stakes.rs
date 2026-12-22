//! STAKES (prepared, not live): a pot per match that holds the players' own stakes until the result is in.
//!
//! Only compiled with the cargo feature `stakes`, which the default build (and so the deployed devnet program) does not
//! have. Even when compiled in, every instruction checks `StakeConfig.enabled`, which starts `false`.
//!
//! No custody: a stake moves from the player's wallet into the pot PDA `["pot", creator, id u64 le]`. Nobody holds a
//! key to it. It leaves only by the program's rules:
//!
//! ```text
//! open_pot (creator) → join_pot (each player pays the stake) … leave_pot (before the pot is locked)
//! settle_pot  (referee key only: winners + shares in basis points; fee to the fee wallet, rest to the winners)
//! refund_pot  (anyone, after `refund_after`: every player gets the stake back)
//! ```
//!
//! The referee can name winners only among the seated players and can never withdraw. Legal review (gambling licence,
//! KYC, geo blocks) and an audit are required before any mainnet use; see the README.
//!
//! Pure payout math here, tested without a validator; the instructions live in lib.rs.

/// The pot PDA: `["pot", creator, id u64 le]`.
pub const POT_SEED: &[u8] = b"pot";
/// The stake settings PDA: `["stake_config"]`.
pub const STAKE_CONFIG_SEED: &[u8] = b"stake_config";

/// Seats per pot: Duel 2, Pack Battles 2–4, Vault Heist / Draft Night up to 8, room to spare.
pub const MAX_SEATS: usize = 16;
pub const MIN_SEATS: u8 = 2;
/// Most winners a result may name (Draft Night pays a top 3).
pub const MAX_WINNERS: usize = 4;
pub const BPS: u16 = 10_000;
/// Hard ceiling for the fee, whatever the config says.
pub const MAX_FEE_BPS: u16 = 1_000;
/// A pot must give the referee at least this long and may not lock money for more than a week.
pub const MIN_REFUND_SECONDS: i64 = 10 * 60;
pub const MAX_REFUND_SECONDS: i64 = 7 * 24 * 60 * 60;

/// A ranked battle, one against one. Not a console game, so its id lies outside the board app ids (0..=board::MAX_APP).
pub const RANKED_BATTLE: u8 = 16;
/// Games that may open a pot (board app ids in the app: duel 2, heist 4, packs 5, draft 6), and the ranked battle.
pub const POT_GAMES: [u8; 5] = [2, 4, 5, 6, RANKED_BATTLE];

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PotStatus {
    /// Seats open; players may join and leave.
    Open = 0,
    /// Full (or closed by the creator): no joining or leaving; waiting for the result.
    Locked = 1,
    Settled = 2,
    Refunded = 3,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PayoutError {
    NoWinners,
    TooManyWinners,
    SharesNot100,
    DuplicateWinner,
    WinnerNotSeated,
    FeeTooHigh,
    Overflow,
}

/// What a settled pot pays: the fee, then one amount per winner (same order as given). Sums to `pot` exactly; the
/// rounding dust goes to the first winner.
#[derive(Debug, PartialEq, Eq)]
pub struct Payout {
    pub fee: u64,
    pub winners: Vec<u64>,
}

/// Splits `pot` (the sum of all stakes) by `shares` (basis points, summing to 10 000) after `fee_bps`.
/// `winners` are seat indices; each must be seated (< `seated`) and appear once.
pub fn payout(pot: u64, fee_bps: u16, seated: usize, winners: &[u8], shares: &[u16]) -> Result<Payout, PayoutError> {
    if fee_bps > MAX_FEE_BPS {
        return Err(PayoutError::FeeTooHigh);
    }
    if winners.is_empty() {
        return Err(PayoutError::NoWinners);
    }
    if winners.len() > MAX_WINNERS || winners.len() != shares.len() {
        return Err(PayoutError::TooManyWinners);
    }
    if shares.iter().map(|&s| s as u32).sum::<u32>() != BPS as u32 || shares.iter().any(|&s| s == 0) {
        return Err(PayoutError::SharesNot100);
    }
    for (i, w) in winners.iter().enumerate() {
        if (*w as usize) >= seated {
            return Err(PayoutError::WinnerNotSeated);
        }
        if winners[..i].contains(w) {
            return Err(PayoutError::DuplicateWinner);
        }
    }
    let fee = mul_bps(pot, fee_bps)?;
    let net = pot - fee;
    let mut out: Vec<u64> = shares.iter().map(|&s| mul_bps(net, s)).collect::<Result<_, _>>()?;
    let paid: u64 = out.iter().sum();
    out[0] += net - paid;
    Ok(Payout { fee, winners: out })
}

fn mul_bps(amount: u64, bps: u16) -> Result<u64, PayoutError> {
    let v = (amount as u128) * (bps as u128) / (BPS as u128);
    u64::try_from(v).map_err(|_| PayoutError::Overflow)
}

/// Whether a pot of this game, size and timing may be opened.
pub fn valid_pot(game: u8, seats: u8, stake: u64, now: i64, join_until: i64, refund_after: i64) -> bool {
    POT_GAMES.contains(&game)
        && (MIN_SEATS..=MAX_SEATS as u8).contains(&seats)
        && (game != RANKED_BATTLE || seats == 2)
        && stake > 0
        && join_until > now
        && refund_after >= join_until + MIN_REFUND_SECONDS
        && refund_after <= now + MAX_REFUND_SECONDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn winner_takes_all_without_fee() {
        assert_eq!(payout(2_000, 0, 2, &[1], &[10_000]), Ok(Payout { fee: 0, winners: vec![2_000] }));
    }

    #[test]
    fn fee_comes_off_the_top() {
        // 8 × 0.1 SOL, 2.5 % fee.
        let p = payout(800_000_000, 250, 8, &[3], &[10_000]).unwrap();
        assert_eq!(p.fee, 20_000_000);
        assert_eq!(p.winners, vec![780_000_000]);
    }

    #[test]
    fn top_three_split_sums_exactly() {
        let pot = 1_000_000_007;
        let p = payout(pot, 100, 8, &[5, 0, 7], &[5_000, 3_000, 2_000]).unwrap();
        assert_eq!(p.fee + p.winners.iter().sum::<u64>(), pot);
        assert!(p.winners[0] >= p.winners[1] && p.winners[1] >= p.winners[2]);
    }

    #[test]
    fn dust_goes_to_the_first_winner() {
        let p = payout(10, 0, 3, &[0, 1, 2], &[3_334, 3_333, 3_333]).unwrap();
        assert_eq!(p.winners, vec![4, 3, 3]);
    }

    #[test]
    fn referee_cannot_bend_the_split() {
        assert_eq!(payout(100, 0, 2, &[], &[]), Err(PayoutError::NoWinners));
        assert_eq!(payout(100, 0, 2, &[0], &[9_999]), Err(PayoutError::SharesNot100));
        assert_eq!(payout(100, 0, 2, &[0, 1], &[10_000, 0]), Err(PayoutError::SharesNot100));
        assert_eq!(payout(100, 0, 2, &[2], &[10_000]), Err(PayoutError::WinnerNotSeated));
        assert_eq!(payout(100, 0, 2, &[1, 1], &[5_000, 5_000]), Err(PayoutError::DuplicateWinner));
        assert_eq!(payout(100, 0, 8, &[0, 1, 2, 3, 4], &[2_000; 5]), Err(PayoutError::TooManyWinners));
        assert_eq!(payout(100, MAX_FEE_BPS + 1, 2, &[0], &[10_000]), Err(PayoutError::FeeTooHigh));
    }

    #[test]
    fn huge_pots_do_not_overflow() {
        let p = payout(u64::MAX, MAX_FEE_BPS, 2, &[0], &[10_000]).unwrap();
        assert_eq!(p.fee + p.winners[0], u64::MAX);
    }

    #[test]
    fn pot_rules() {
        let now = 1_800_000_000;
        assert!(valid_pot(2, 2, 1, now, now + 60, now + 60 + MIN_REFUND_SECONDS));
        assert!(!valid_pot(0, 2, 1, now, now + 60, now + 3_600), "Daily Run has no pots");
        assert!(!valid_pot(2, 1, 1, now, now + 60, now + 3_600), "one seat");
        assert!(valid_pot(RANKED_BATTLE, 2, 1, now, now + 60, now + 3_600));
        assert!(!valid_pot(RANKED_BATTLE, 3, 1, now, now + 60, now + 3_600), "a ranked battle has no groups");
        assert!(RANKED_BATTLE > crate::board::MAX_APP, "no board app may take this id");
        assert!(!valid_pot(2, 17, 1, now, now + 60, now + 3_600), "too many seats");
        assert!(!valid_pot(2, 2, 0, now, now + 60, now + 3_600), "zero stake");
        assert!(!valid_pot(2, 2, 1, now, now, now + 3_600), "join window over");
        assert!(!valid_pot(2, 2, 1, now, now + 60, now + 61), "no time for the referee");
        assert!(!valid_pot(2, 2, 1, now, now + 60, now + MAX_REFUND_SECONDS + 1), "locked too long");
    }
}

// ---- On-chain part (feature `stakes` only) ----

#[cfg(feature = "stakes")]
pub use chain::*;

#[cfg(feature = "stakes")]
mod chain {
    use super::*;
    use crate::{ArcadeError, Config, CONFIG_SEED};
    use anchor_lang::prelude::*;
    use anchor_lang::system_program;
    use anchor_lang::solana_program::program_pack::Pack;
    use anchor_spl::token::{self, CloseAccount, Mint, Token, TokenAccount, Transfer};

    /// Native SOL in `Pot.mint` and in the allowlist.
    pub const SOL: Pubkey = Pubkey::new_from_array([0; 32]);
    /// Currencies the allowlist may hold (Julian 16.12.: SOL and USDC; a future token only by config).
    pub const MAX_MINTS: usize = 4;

    #[account]
    #[derive(InitSpace)]
    pub struct StakeConfig {
        /// Who may change these settings: the arcade config's admin at the time of `init_stake_config`.
        pub admin: Pubkey,
        /// Master switch for new pots and new seats. Starts false. Settling, refunds and leaving work regardless,
        /// so switching off never traps a stake.
        pub enabled: bool,
        /// The only key that may report a result (the app server after its replay). It names winners; it cannot withdraw.
        pub referee: Pubkey,
        /// Fee on a settled pot in basis points; 0 by default, never above `MAX_FEE_BPS`.
        pub fee_bps: u16,
        pub fee_wallet: Pubkey,
        /// Currencies a pot may use: `SOL` (all zero) for native SOL, otherwise a classic SPL token mint.
        #[max_len(MAX_MINTS)]
        pub mints: Vec<Pubkey>,
        pub bump: u8,
    }

    #[account]
    #[derive(InitSpace)]
    pub struct Pot {
        pub creator: Pubkey,
        pub id: u64,
        /// Board app id of the game (duel 2, heist 4, packs 5, draft 6).
        pub game: u8,
        /// `SOL` or the SPL mint; the stakes of an SPL pot sit in the vault `["vault", pot]`.
        pub mint: Pubkey,
        /// Per player, in lamports or token base units.
        pub stake: u64,
        pub seats: u8,
        #[max_len(MAX_SEATS)]
        pub players: Vec<Pubkey>,
        pub status: u8,
        pub join_until: i64,
        pub refund_after: i64,
        /// Copied from the stake config when the pot opens, so nobody can change them under the players.
        pub referee: Pubkey,
        pub fee_bps: u16,
        pub fee_wallet: Pubkey,
        pub bump: u8,
        pub vault_bump: u8,
    }

    impl Pot {
        /// Sum of all stakes in the pot.
        pub fn total(&self) -> Result<u64> {
            self.stake.checked_mul(self.players.len() as u64).ok_or(error!(ArcadeError::Overflow))
        }
        pub fn is_sol(&self) -> bool {
            self.mint == SOL
        }
    }

    /// Vault PDAs: `["vault", pot or prize]`.
    pub const VAULT_SEED: &[u8] = b"vault";

    #[event]
    pub struct PotOpened {
        pub pot: Pubkey,
        pub game: u8,
        pub mint: Pubkey,
        pub stake: u64,
        pub seats: u8,
    }

    #[event]
    pub struct PotJoined {
        pub pot: Pubkey,
        pub player: Pubkey,
        pub seated: u8,
    }

    #[event]
    pub struct PotLeft {
        pub pot: Pubkey,
        pub player: Pubkey,
    }

    #[event]
    pub struct PotSettled {
        pub pot: Pubkey,
        pub winners: Vec<Pubkey>,
        pub amounts: Vec<u64>,
        pub fee: u64,
    }

    #[event]
    pub struct PotRefunded {
        pub pot: Pubkey,
        pub players: u8,
        pub stake: u64,
    }

    // -- accounts --

    #[derive(Accounts)]
    pub struct InitStakeConfig<'info> {
        #[account(mut, address = config.admin @ ArcadeError::NotAdmin)]
        pub admin: Signer<'info>,
        #[account(seeds = [CONFIG_SEED], bump = config.bump)]
        pub config: Account<'info, Config>,
        #[account(init, payer = admin, space = 8 + StakeConfig::INIT_SPACE, seeds = [STAKE_CONFIG_SEED], bump)]
        pub stake_config: Account<'info, StakeConfig>,
        pub system_program: Program<'info, System>,
    }

    #[derive(Accounts)]
    pub struct SetStakeConfig<'info> {
        #[account(address = stake_config.admin @ ArcadeError::NotAdmin)]
        pub admin: Signer<'info>,
        #[account(mut, seeds = [STAKE_CONFIG_SEED], bump = stake_config.bump)]
        pub stake_config: Account<'info, StakeConfig>,
    }

    #[derive(Accounts)]
    #[instruction(id: u64)]
    pub struct OpenPot<'info> {
        #[account(mut)]
        pub creator: Signer<'info>,
        #[account(seeds = [STAKE_CONFIG_SEED], bump = stake_config.bump)]
        pub stake_config: Account<'info, StakeConfig>,
        #[account(init, payer = creator, space = 8 + Pot::INIT_SPACE, seeds = [POT_SEED, creator.key().as_ref(), &id.to_le_bytes()], bump)]
        pub pot: Account<'info, Pot>,
        pub system_program: Program<'info, System>,
    }

    #[derive(Accounts)]
    #[instruction(id: u64)]
    pub struct OpenTokenPot<'info> {
        #[account(mut)]
        pub creator: Signer<'info>,
        #[account(seeds = [STAKE_CONFIG_SEED], bump = stake_config.bump)]
        pub stake_config: Account<'info, StakeConfig>,
        #[account(init, payer = creator, space = 8 + Pot::INIT_SPACE, seeds = [POT_SEED, creator.key().as_ref(), &id.to_le_bytes()], bump)]
        pub pot: Account<'info, Pot>,
        pub mint: Account<'info, Mint>,
        /// CHECK: the vault PDA `["vault", pot]`, created here as a token account of `mint` owned by the pot.
        #[account(mut, seeds = [VAULT_SEED, pot.key().as_ref()], bump)]
        pub vault: UncheckedAccount<'info>,
        pub token_program: Program<'info, Token>,
        pub system_program: Program<'info, System>,
    }

    #[derive(Accounts)]
    pub struct JoinPot<'info> {
        #[account(mut)]
        pub player: Signer<'info>,
        #[account(seeds = [STAKE_CONFIG_SEED], bump = stake_config.bump)]
        pub stake_config: Account<'info, StakeConfig>,
        #[account(mut, seeds = [POT_SEED, pot.creator.as_ref(), &pot.id.to_le_bytes()], bump = pot.bump)]
        pub pot: Account<'info, Pot>,
        /// SPL pots only: the player's token account of the pot's mint (checked in the handler), and the pot's vault.
        #[account(mut)]
        pub player_token: Option<Account<'info, TokenAccount>>,
        #[account(mut, seeds = [VAULT_SEED, pot.key().as_ref()], bump = pot.vault_bump)]
        pub vault: Option<Account<'info, TokenAccount>>,
        pub token_program: Option<Program<'info, Token>>,
        pub system_program: Program<'info, System>,
    }

    #[derive(Accounts)]
    pub struct LeavePot<'info> {
        #[account(mut)]
        pub player: Signer<'info>,
        #[account(mut, seeds = [POT_SEED, pot.creator.as_ref(), &pot.id.to_le_bytes()], bump = pot.bump)]
        pub pot: Account<'info, Pot>,
        #[account(mut)]
        pub player_token: Option<Account<'info, TokenAccount>>,
        #[account(mut, seeds = [VAULT_SEED, pot.key().as_ref()], bump = pot.vault_bump)]
        pub vault: Option<Account<'info, TokenAccount>>,
        pub token_program: Option<Program<'info, Token>>,
    }

    #[derive(Accounts)]
    pub struct LockPot<'info> {
        #[account(address = pot.creator @ ArcadeError::NotYourPot)]
        pub creator: Signer<'info>,
        #[account(mut, seeds = [POT_SEED, pot.creator.as_ref(), &pot.id.to_le_bytes()], bump = pot.bump)]
        pub pot: Account<'info, Pot>,
    }

    /// Remaining accounts: the fee recipient first (only when the fee is above 0), then one recipient per winner in
    /// the order given. A recipient is the wallet itself for SOL, its token account of the pot's mint for SPL.
    #[derive(Accounts)]
    pub struct SettlePot<'info> {
        #[account(address = pot.referee @ ArcadeError::NotReferee)]
        pub referee: Signer<'info>,
        /// CHECK: receives the pot's rent when it closes; must be the creator.
        #[account(mut, address = pot.creator @ ArcadeError::NotYourPot)]
        pub creator: UncheckedAccount<'info>,
        #[account(mut, close = creator, seeds = [POT_SEED, pot.creator.as_ref(), &pot.id.to_le_bytes()], bump = pot.bump)]
        pub pot: Account<'info, Pot>,
        #[account(mut, seeds = [VAULT_SEED, pot.key().as_ref()], bump = pot.vault_bump)]
        pub vault: Option<Account<'info, TokenAccount>>,
        pub token_program: Option<Program<'info, Token>>,
    }

    /// Remaining accounts: one recipient per seated player, in seat order (wallet for SOL, token account for SPL). For an SPL
    /// pot without players whose vault was sent tokens: a token account of the creator.
    #[derive(Accounts)]
    pub struct RefundPot<'info> {
        /// Anyone may trigger the refund once it is due; they pay only the fee.
        pub caller: Signer<'info>,
        /// CHECK: receives the pot's rent when it closes; must be the creator.
        #[account(mut, address = pot.creator @ ArcadeError::NotYourPot)]
        pub creator: UncheckedAccount<'info>,
        #[account(mut, close = creator, seeds = [POT_SEED, pot.creator.as_ref(), &pot.id.to_le_bytes()], bump = pot.bump)]
        pub pot: Account<'info, Pot>,
        #[account(mut, seeds = [VAULT_SEED, pot.key().as_ref()], bump = pot.vault_bump)]
        pub vault: Option<Account<'info, TokenAccount>>,
        pub token_program: Option<Program<'info, Token>>,
    }

    // -- handlers --

    pub fn do_init_stake_config(ctx: Context<InitStakeConfig>, referee: Pubkey, fee_wallet: Pubkey) -> Result<()> {
        let c = &mut ctx.accounts.stake_config;
        c.admin = ctx.accounts.admin.key();
        c.enabled = false;
        c.referee = referee;
        c.fee_bps = 0;
        c.fee_wallet = fee_wallet;
        c.mints = Vec::new();
        c.bump = ctx.bumps.stake_config;
        Ok(())
    }

    pub fn do_set_stake_config(ctx: Context<SetStakeConfig>, enabled: bool, referee: Pubkey, fee_bps: u16, fee_wallet: Pubkey, mints: Vec<Pubkey>) -> Result<()> {
        require!(fee_bps <= MAX_FEE_BPS, ArcadeError::FeeTooHigh);
        require!(mints.len() <= MAX_MINTS, ArcadeError::BadPot);
        let c = &mut ctx.accounts.stake_config;
        c.enabled = enabled;
        c.referee = referee;
        c.fee_bps = fee_bps;
        c.fee_wallet = fee_wallet;
        c.mints = mints;
        Ok(())
    }

    fn fill_pot(pot: &mut Pot, c: &StakeConfig, creator: Pubkey, id: u64, game: u8, mint: Pubkey, stake: u64, seats: u8, join_until: i64, refund_after: i64) -> Result<()> {
        require!(c.enabled, ArcadeError::StakesOff);
        require!(c.mints.contains(&mint), ArcadeError::MintNotAllowed);
        let now = Clock::get()?.unix_timestamp;
        require!(valid_pot(game, seats, stake, now, join_until, refund_after), ArcadeError::BadPot);
        // Solana refuses a payment that leaves the recipient below the rent minimum. With a smaller stake, one player with
        // an empty wallet would block the refund of everyone.
        require!(mint != SOL || stake >= Rent::get()?.minimum_balance(0), ArcadeError::BadPot);
        pot.creator = creator;
        pot.id = id;
        pot.game = game;
        pot.mint = mint;
        pot.stake = stake;
        pot.seats = seats;
        pot.players = Vec::new();
        pot.status = PotStatus::Open as u8;
        pot.join_until = join_until;
        pot.refund_after = refund_after;
        pot.referee = c.referee;
        pot.fee_bps = c.fee_bps;
        pot.fee_wallet = c.fee_wallet;
        Ok(())
    }

    pub fn do_open_pot(ctx: Context<OpenPot>, id: u64, game: u8, stake: u64, seats: u8, join_until: i64, refund_after: i64) -> Result<()> {
        let creator = ctx.accounts.creator.key();
        let pot = &mut ctx.accounts.pot;
        fill_pot(pot, &ctx.accounts.stake_config, creator, id, game, SOL, stake, seats, join_until, refund_after)?;
        pot.bump = ctx.bumps.pot;
        emit!(PotOpened { pot: pot.key(), game, mint: SOL, stake, seats });
        Ok(())
    }

    pub fn do_open_token_pot(ctx: Context<OpenTokenPot>, id: u64, game: u8, stake: u64, seats: u8, join_until: i64, refund_after: i64) -> Result<()> {
        let creator = ctx.accounts.creator.key();
        let mint = ctx.accounts.mint.key();
        require!(mint != SOL, ArcadeError::MintNotAllowed);
        let pot = &mut ctx.accounts.pot;
        fill_pot(pot, &ctx.accounts.stake_config, creator, id, game, mint, stake, seats, join_until, refund_after)?;
        pot.bump = ctx.bumps.pot;
        pot.vault_bump = ctx.bumps.vault;
        let pot_key = pot.key();
        create_vault(
            &ctx.accounts.creator.to_account_info(),
            &ctx.accounts.vault.to_account_info(),
            ctx.bumps.vault,
            &ctx.accounts.mint.to_account_info(),
            &ctx.accounts.pot.to_account_info(),
            &ctx.accounts.token_program,
            &ctx.accounts.system_program,
        )?;
        emit!(PotOpened { pot: pot_key, game, mint, stake, seats });
        Ok(())
    }

    pub fn do_join_pot(ctx: Context<JoinPot>) -> Result<()> {
        require!(ctx.accounts.stake_config.enabled, ArcadeError::StakesOff);
        let player = ctx.accounts.player.key();
        let pot = &ctx.accounts.pot;
        require!(pot.status == PotStatus::Open as u8, ArcadeError::PotClosed);
        require!(Clock::get()?.unix_timestamp < pot.join_until, ArcadeError::PotClosed);
        require!((pot.players.len() as u8) < pot.seats, ArcadeError::PotFull);
        require!(!pot.players.contains(&player), ArcadeError::AlreadySeated);
        let stake = pot.stake;
        if pot.is_sol() {
            system_program::transfer(
                CpiContext::new(
                    ctx.accounts.system_program.key(),
                    system_program::Transfer { from: ctx.accounts.player.to_account_info(), to: ctx.accounts.pot.to_account_info() },
                ),
                stake,
            )?;
        } else {
            let (from, vault, tp) = token_accounts(pot, player, &ctx.accounts.player_token, &ctx.accounts.vault, &ctx.accounts.token_program)?;
            token::transfer(
                CpiContext::new(tp.key(), Transfer { from: from.to_account_info(), to: vault.to_account_info(), authority: ctx.accounts.player.to_account_info() }),
                stake,
            )?;
        }
        let pot = &mut ctx.accounts.pot;
        pot.players.push(player);
        if pot.players.len() as u8 == pot.seats {
            pot.status = PotStatus::Locked as u8;
        }
        emit!(PotJoined { pot: pot.key(), player, seated: pot.players.len() as u8 });
        Ok(())
    }

    pub fn do_leave_pot(ctx: Context<LeavePot>) -> Result<()> {
        let player = ctx.accounts.player.key();
        let pot = &ctx.accounts.pot;
        require!(pot.status == PotStatus::Open as u8, ArcadeError::PotClosed);
        let seat = pot.players.iter().position(|p| *p == player).ok_or(error!(ArcadeError::NotSeated))?;
        let stake = pot.stake;
        if pot.is_sol() {
            pay_sol(&ctx.accounts.pot.to_account_info(), &ctx.accounts.player.to_account_info(), stake)?;
        } else {
            let (to, vault, tp) = token_accounts(pot, player, &ctx.accounts.player_token, &ctx.accounts.vault, &ctx.accounts.token_program)?;
            pay_token(pot, &ctx.accounts.pot.to_account_info(), vault, &to.to_account_info(), tp, stake)?;
        }
        ctx.accounts.pot.players.remove(seat);
        emit!(PotLeft { pot: ctx.accounts.pot.key(), player });
        Ok(())
    }

    /// The creator closes the seats early (e.g. Draft Night with 5 of 8): no more joining or leaving.
    pub fn do_lock_pot(ctx: Context<LockPot>) -> Result<()> {
        let pot = &mut ctx.accounts.pot;
        require!(pot.status == PotStatus::Open as u8, ArcadeError::PotClosed);
        require!(pot.players.len() as u8 >= MIN_SEATS, ArcadeError::PotNotReady);
        pot.status = PotStatus::Locked as u8;
        Ok(())
    }

    pub fn do_settle_pot<'info>(ctx: Context<'info, SettlePot<'info>>, winners: Vec<u8>, shares: Vec<u16>) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let pot = &ctx.accounts.pot;
        let ready = pot.status == PotStatus::Locked as u8 || (pot.status == PotStatus::Open as u8 && now >= pot.join_until);
        require!(ready && pot.players.len() as u8 >= MIN_SEATS, ArcadeError::PotNotReady);
        require!(now < pot.refund_after, ArcadeError::RefundDue);
        let total = pot.total()?;
        let p = payout(total, pot.fee_bps, pot.players.len(), &winners, &shares).map_err(|e| match e {
            PayoutError::FeeTooHigh => error!(ArcadeError::FeeTooHigh),
            PayoutError::Overflow => error!(ArcadeError::Overflow),
            _ => error!(ArcadeError::BadResult),
        })?;
        let rest = ctx.remaining_accounts;
        let fee_slots = if p.fee > 0 { 1 } else { 0 };
        require!(rest.len() == fee_slots + winners.len(), ArcadeError::WrongRecipients);
        let pot_info = ctx.accounts.pot.to_account_info();
        if p.fee > 0 {
            pay_to(pot, &pot_info, &ctx.accounts.vault, &ctx.accounts.token_program, &rest[0], pot.fee_wallet, p.fee)?;
        }
        let mut paid_to = Vec::with_capacity(winners.len());
        for (i, (seat, amount)) in winners.iter().zip(p.winners.iter()).enumerate() {
            let who = pot.players[*seat as usize];
            let gift = if i + 1 == winners.len() { gift(pot, &ctx.accounts.vault)? } else { 0 };
            pay_to(pot, &pot_info, &ctx.accounts.vault, &ctx.accounts.token_program, &rest[fee_slots + i], who, amount.checked_add(gift).ok_or(ArcadeError::Overflow)?)?;
            paid_to.push(who);
        }
        close_vault(pot, &pot_info, &ctx.accounts.vault, &ctx.accounts.token_program, &ctx.accounts.creator.to_account_info())?;
        emit!(PotSettled { pot: pot.key(), winners: paid_to, amounts: p.winners, fee: p.fee });
        Ok(())
    }

    pub fn do_refund_pot<'info>(ctx: Context<'info, RefundPot<'info>>) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let pot = &ctx.accounts.pot;
        // Due when the referee's time is over, or when the join window closed with too few players.
        let due = now >= pot.refund_after || (pot.status == PotStatus::Open as u8 && now >= pot.join_until && (pot.players.len() as u8) < MIN_SEATS);
        require!(due, ArcadeError::RefundNotDue);
        let rest = ctx.remaining_accounts;
        let pot_info = ctx.accounts.pot.to_account_info();
        let gift = gift(pot, &ctx.accounts.vault)?;
        if pot.players.is_empty() && gift > 0 {
            // Nobody to refund; the gift goes to the creator, whose rent would otherwise stay locked behind it.
            require!(rest.len() == 1, ArcadeError::WrongRecipients);
            pay_to(pot, &pot_info, &ctx.accounts.vault, &ctx.accounts.token_program, &rest[0], pot.creator, gift)?;
        } else {
            require!(rest.len() == pot.players.len(), ArcadeError::WrongRecipients);
        }
        for (i, who) in pot.players.iter().enumerate() {
            let extra = if i + 1 == pot.players.len() { gift } else { 0 };
            pay_to(pot, &pot_info, &ctx.accounts.vault, &ctx.accounts.token_program, &rest[i], *who, pot.stake.checked_add(extra).ok_or(ArcadeError::Overflow)?)?;
        }
        close_vault(pot, &pot_info, &ctx.accounts.vault, &ctx.accounts.token_program, &ctx.accounts.creator.to_account_info())?;
        emit!(PotRefunded { pot: pot.key(), players: pot.players.len() as u8, stake: pot.stake });
        Ok(())
    }

    // -- money movement --

    /// Creates the vault `["vault", owner]`: a token account of `mint` that only the program can move, as `owner` (a PDA).
    /// By hand, because Anchor's `init` for token accounts would pull in Token-2022.
    pub fn create_vault<'info>(
        payer: &AccountInfo<'info>,
        vault: &AccountInfo<'info>,
        bump: u8,
        mint: &AccountInfo<'info>,
        owner: &AccountInfo<'info>,
        token_program: &Program<'info, Token>,
        system_program: &Program<'info, System>,
    ) -> Result<()> {
        let seeds: &[&[u8]] = &[VAULT_SEED, owner.key.as_ref(), &[bump]];
        let space = anchor_spl::token::spl_token::state::Account::LEN;
        system_program::create_account(
            CpiContext::new_with_signer(system_program.key(), system_program::CreateAccount { from: payer.clone(), to: vault.clone() }, &[seeds]),
            Rent::get()?.minimum_balance(space),
            space as u64,
            &token::ID,
        )?;
        token::initialize_account3(CpiContext::new(
            token_program.key(),
            token::InitializeAccount3 { account: vault.clone(), mint: mint.clone(), authority: owner.clone() },
        ))
    }

    /// What the vault holds beyond the stakes. Anyone can send tokens to it, and a vault closes only when it is empty, so
    /// the gift leaves with the last payment; otherwise one token from a stranger would trap every stake.
    fn gift<'info>(pot: &Pot, vault: &Option<Account<'info, TokenAccount>>) -> Result<u64> {
        if pot.is_sol() {
            return Ok(0);
        }
        let Some(vault) = vault else { return err!(ArcadeError::WrongRecipients) };
        vault.amount.checked_sub(pot.total()?).ok_or(error!(ArcadeError::Overflow))
    }

    /// SPL pots: the player's own token account of the pot's mint, the vault and the token program, all required.
    fn token_accounts<'a, 'info>(
        pot: &Pot,
        player: Pubkey,
        user: &'a Option<Account<'info, TokenAccount>>,
        vault: &'a Option<Account<'info, TokenAccount>>,
        tp: &'a Option<Program<'info, Token>>,
    ) -> Result<(&'a Account<'info, TokenAccount>, &'a Account<'info, TokenAccount>, &'a Program<'info, Token>)> {
        match (user, vault, tp) {
            (Some(u), Some(v), Some(t)) if u.owner == player && u.mint == pot.mint => Ok((u, v, t)),
            _ => err!(ArcadeError::WrongRecipients),
        }
    }

    /// SOL out of the pot PDA (program-owned, so the program moves lamports directly). Only stakes ever leave; the
    /// rent stays until the account closes to the creator.
    fn pay_sol<'info>(pot: &AccountInfo<'info>, to: &AccountInfo<'info>, amount: u64) -> Result<()> {
        if amount == 0 {
            return Ok(());
        }
        pot.sub_lamports(amount)?;
        to.add_lamports(amount)?;
        Ok(())
    }

    fn pay_token<'info>(pot: &Pot, pot_info: &AccountInfo<'info>, vault: &Account<'info, TokenAccount>, to: &AccountInfo<'info>, tp: &Program<'info, Token>, amount: u64) -> Result<()> {
        if amount == 0 {
            return Ok(());
        }
        let id = pot.id.to_le_bytes();
        let seeds: &[&[u8]] = &[POT_SEED, pot.creator.as_ref(), &id, &[pot.bump]];
        token::transfer(
            CpiContext::new_with_signer(tp.key(), Transfer { from: vault.to_account_info(), to: to.clone(), authority: pot_info.clone() }, &[seeds]),
            amount,
        )
    }

    /// Pays `amount` to `owner`: `to` must be the owner's wallet (SOL pot) or a token account of the pot's mint that
    /// belongs to the owner (SPL pot). Anything else is refused, so a recipient list cannot redirect money.
    fn pay_to<'info>(
        pot: &Pot,
        pot_info: &AccountInfo<'info>,
        vault: &Option<Account<'info, TokenAccount>>,
        tp: &Option<Program<'info, Token>>,
        to: &AccountInfo<'info>,
        owner: Pubkey,
        amount: u64,
    ) -> Result<()> {
        require!(to.is_writable, ArcadeError::WrongRecipients);
        if pot.is_sol() {
            require_keys_eq!(to.key(), owner, ArcadeError::WrongRecipients);
            return pay_sol(pot_info, to, amount);
        }
        let (Some(vault), Some(tp)) = (vault, tp) else { return err!(ArcadeError::WrongRecipients) };
        require_keys_eq!(*to.owner, token::ID, ArcadeError::WrongRecipients);
        let acc = TokenAccount::try_deserialize(&mut &to.try_borrow_data()?[..])?;
        require!(acc.owner == owner && acc.mint == pot.mint, ArcadeError::WrongRecipients);
        pay_token(pot, pot_info, vault, to, tp, amount)
    }

    /// SPL pots: the emptied vault closes with the pot; its rent goes back to the creator.
    fn close_vault<'info>(
        pot: &Pot,
        pot_info: &AccountInfo<'info>,
        vault: &Option<Account<'info, TokenAccount>>,
        tp: &Option<Program<'info, Token>>,
        creator: &AccountInfo<'info>,
    ) -> Result<()> {
        if pot.is_sol() {
            return Ok(());
        }
        let (Some(vault), Some(tp)) = (vault, tp) else { return err!(ArcadeError::WrongRecipients) };
        let id = pot.id.to_le_bytes();
        let seeds: &[&[u8]] = &[POT_SEED, pot.creator.as_ref(), &id, &[pot.bump]];
        token::close_account(CpiContext::new_with_signer(
            tp.key(),
            CloseAccount { account: vault.to_account_info(), destination: creator.clone(), authority: pot_info.clone() },
            &[seeds],
        ))
    }
}

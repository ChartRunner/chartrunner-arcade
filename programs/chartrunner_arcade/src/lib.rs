//! chartrunner_arcade: the on-chain side of the ChartRunner OS minigames (Solana Blitz v11, MagicBlock).
//!
//! Devnet only. Chart Pts only: a `u64` in the player's PDA, not a token. No instruction buys, moves between players
//! or pays out Chart Pts (plan blitz11, section 3, the closed loop). `CHART_PTS_CLOSED` pins that.
//!
//! ARCADE DUEL (plan 16.12., 07-neuplan-chart-szene.md): a round on today's chart against NPC runner bots. The bots and
//! the shooting run in the app (lib/console/duel); the chain gives the round a fair seed and a record:
//!
//! ```text
//! base layer: create_round → delegate_round
//! ER:         request_seed (MagicBlock VRF) → seed_callback (round starts, the app spawns its bots from the seed)
//!             report (player or its session key, no wallet popup; within 3:00 + grace) → finish (commit + undelegate)
//! base layer: record (rounds and wins on the player account)
//! ```
//!
//! A round is PRACTICE: the result is the player's own report, so it never moves Chart Pts and never reaches a board.
//!
//! DAILY BOARDS (board.rs): open_board → delegate_board (validator commits every `commit_frequency_ms`) →
//! submit_scores (the app server, after its replay) … close_board (commit + undelegate after the UTC day).

use anchor_lang::prelude::*;
use ephemeral_rollups_sdk::anchor::{commit, delegate, ephemeral, vrf, vrf_callback};
use ephemeral_rollups_sdk::cpi::DelegateConfig;
use ephemeral_rollups_sdk::ephem::MagicIntentBundleBuilder;
use ephemeral_rollups_sdk::vrf::consts::{program_identity_pubkey, scoped_vrf_identity_const};
use ephemeral_rollups_sdk::vrf::instructions::{create_request_randomness_ix_const, RequestRandomnessParams};
use ephemeral_rollups_sdk::vrf::types::SerializableAccountMeta;
use session_keys::{SessionTokenV2, ValidityCheckerV2};

pub mod board;
pub mod prize;
pub mod seed;
pub mod stakes;
#[cfg(feature = "stakes")]
pub use prize::*;
#[cfg(feature = "stakes")]
pub use stakes::*;
use seed::{day_start, DAY_SEED, SEED_LEAD_SECONDS};
use board::{merge, valid_day, BoardEntry, BOARD_SEED, BOARD_SIZE, MAX_APP};

declare_id!("hfWG7Ci2XjF9ywAZKdv2HqnwYsMV3xDxxoeeTUqZCVP");

/// This program's VRF identity (the request is signed with it; the callback comes back from the VRF program).
const PROGRAM_IDENTITY: Pubkey = program_identity_pubkey(&ID);

/// The identity the VRF program signs our callbacks with (scoped to this program). A `const` on purpose: the field that
/// `#[vrf_callback]` adds by itself derives this PDA at runtime, which no compute limit covers, so no callback ever ran
/// (devnet, 16-21 Dec 2026). Every callback struct therefore declares `vrf_program_identity` first, with this address.
pub const VRF_CALLBACK_IDENTITY: Pubkey = Pubkey::new_from_array(scoped_vrf_identity_const(&ID).0);

/// Chart Pts are a closed loop. Do not flip without a new legal review (plan blitz11, section 3).
pub const CHART_PTS_CLOSED: bool = true;

pub const CONFIG_SEED: &[u8] = b"config";
pub const PLAYER_SEED: &[u8] = b"player";
pub const ROUND_SEED: &[u8] = b"round";

/// The most Chart Pts the server may mirror onto a player in one call (OS daily cap, handoff 01-os E).
pub const MAX_GRANT: u64 = 300;
/// The app's round (lib/console/duel/rules.ts DUEL_RULES): 3:00, two bots, three lives.
pub const ROUND_SECONDS: i64 = 180;
pub const ROUND_GRACE_SECONDS: i64 = 60;
pub const ROUND_BOTS: u8 = 2;
pub const LIVES: u8 = 3;

#[ephemeral]
#[program]
pub mod chartrunner_arcade {
    use super::*;

    /// Once: who may mirror earned Chart Pts and write the daily boards (the app server's scorer key).
    pub fn init_config(ctx: Context<InitConfig>, admin: Pubkey) -> Result<()> {
        require!(CHART_PTS_CLOSED, ArcadeError::ClosedLoop);
        let c = &mut ctx.accounts.config;
        c.admin = admin;
        c.bump = ctx.bumps.config;
        Ok(())
    }

    pub fn init_player(ctx: Context<InitPlayer>) -> Result<()> {
        let p = &mut ctx.accounts.player;
        p.authority = ctx.accounts.authority.key();
        p.bump = ctx.bumps.player;
        Ok(())
    }

    /// The server mirrors Chart Pts a player earned in the app. Capped per call; never bought, never from another player.
    pub fn grant_pts(ctx: Context<GrantPts>, amount: u64) -> Result<()> {
        require!(amount > 0 && amount <= MAX_GRANT, ArcadeError::GrantTooLarge);
        let p = &mut ctx.accounts.player;
        p.chart_pts = p.chart_pts.checked_add(amount).ok_or(ArcadeError::Overflow)?;
        Ok(())
    }

    // ---- Arcade Duel rounds ----

    /// Base layer: a new round of the player (any id the client picks, unique per player).
    pub fn create_round(ctx: Context<CreateRound>, id: u64) -> Result<()> {
        let r = &mut ctx.accounts.round;
        r.authority = ctx.accounts.authority.key();
        r.id = id;
        r.status = RoundStatus::Open as u8;
        r.bots = ROUND_BOTS;
        r.bump = ctx.bumps.round;
        Ok(())
    }

    /// Base layer: hand the round to the ER (VRF, report and finish run there, gasless for the player).
    pub fn delegate_round(ctx: Context<DelegateRound>, id: u64) -> Result<()> {
        let status = {
            let data = ctx.accounts.pda.try_borrow_data()?;
            DuelRound::try_deserialize(&mut &data[..])?.status
        };
        require!(status == RoundStatus::Open as u8, ArcadeError::WrongStatus);
        ctx.accounts.delegate_pda(
            &ctx.accounts.authority,
            &[ROUND_SEED, ctx.accounts.authority.key().as_ref(), &id.to_le_bytes()],
            DelegateConfig { validator: ctx.remaining_accounts.first().map(|a| a.key()), ..Default::default() },
        )?;
        Ok(())
    }

    /// On the ER: ask MagicBlock VRF for the round's seed (where the bots spawn, how they think).
    pub fn request_seed(ctx: Context<RequestSeed>, client_seed: u8) -> Result<()> {
        require!(ctx.accounts.round.status == RoundStatus::Open as u8, ArcadeError::WrongStatus);
        require_keys_eq!(ctx.accounts.round.authority, ctx.accounts.payer.key(), ArcadeError::NotYourRound);
        let ix = create_request_randomness_ix_const(
            RequestRandomnessParams {
                payer: ctx.accounts.payer.key(),
                oracle_queue: ctx.accounts.oracle_queue.key(),
                callback_program_id: ID,
                callback_discriminator: instruction::SeedCallback::DISCRIMINATOR.to_vec(),
                caller_seed: [client_seed; 32],
                accounts_metas: Some(vec![SerializableAccountMeta { pubkey: ctx.accounts.round.key(), is_signer: false, is_writable: true }]),
                ..Default::default()
            },
            PROGRAM_IDENTITY,
        );
        ctx.accounts.invoke_signed_vrf(&ctx.accounts.payer.to_account_info(), &ix)?;
        Ok(())
    }

    /// VRF callback: the seed is in, the 3:00 start now.
    pub fn seed_callback(ctx: Context<SeedCallback>, randomness: [u8; 32]) -> Result<()> {
        let r = &mut ctx.accounts.round;
        require!(r.status == RoundStatus::Open as u8, ArcadeError::WrongStatus);
        r.seed = randomness;
        r.started_at = Clock::get()?.unix_timestamp;
        r.status = RoundStatus::Running as u8;
        Ok(())
    }

    /// The player's own result (wallet or session key), once, inside the round's time. Practice: self-reported.
    pub fn report(ctx: Context<Report>, bots_down: u8, hits_given: u16, hits_taken: u8) -> Result<()> {
        let authority = signer_of(&ctx.accounts.signer, &ctx.accounts.session_token)?;
        let r = &mut ctx.accounts.round;
        require_keys_eq!(r.authority, authority, ArcadeError::NotYourRound);
        require!(r.status == RoundStatus::Running as u8, ArcadeError::WrongStatus);
        require!(Clock::get()?.unix_timestamp <= r.started_at + ROUND_SECONDS + ROUND_GRACE_SECONDS, ArcadeError::TooLate);
        require!(bots_down <= r.bots && hits_taken <= LIVES && hits_given <= (r.bots as u16) * (LIVES as u16), ArcadeError::BadResult);
        r.bots_down = bots_down;
        r.hits_given = hits_given;
        r.hits_taken = hits_taken;
        r.won = bots_down == r.bots && hits_taken < LIVES;
        r.status = RoundStatus::Reported as u8;
        Ok(())
    }

    /// On the ER, after the report or the round's time: write it back to Solana and release it. Anyone may call it.
    pub fn finish(ctx: Context<Finish>) -> Result<()> {
        let r = &mut ctx.accounts.round;
        let late = r.status == RoundStatus::Running as u8 && Clock::get()?.unix_timestamp > r.started_at + ROUND_SECONDS + ROUND_GRACE_SECONDS;
        require!(r.status == RoundStatus::Reported as u8 || late, ArcadeError::WrongStatus);
        if late {
            r.status = RoundStatus::Expired as u8;
        }
        r.exit(&crate::ID)?;
        MagicIntentBundleBuilder::new(
            ctx.accounts.payer.to_account_info(),
            ctx.accounts.magic_context.to_account_info(),
            ctx.accounts.magic_program.to_account_info(),
        )
        .commit_and_undelegate(&[ctx.accounts.round.to_account_info()])
        .build_and_invoke()?;
        Ok(())
    }

    /// Base layer, after `finish`: count the round on the player account. Once. No Chart Pts move.
    pub fn record(ctx: Context<Record>) -> Result<()> {
        let r = &mut ctx.accounts.round;
        require!(r.status == RoundStatus::Reported as u8 || r.status == RoundStatus::Expired as u8, ArcadeError::WrongStatus);
        let p = &mut ctx.accounts.player;
        p.duel_rounds = p.duel_rounds.saturating_add(1);
        if r.status == RoundStatus::Reported as u8 && r.won {
            p.duel_wins = p.duel_wins.saturating_add(1);
        }
        r.status = RoundStatus::Recorded as u8;
        emit!(DuelRecorded { round: r.key(), player: r.authority, bots_down: r.bots_down, won: r.won });
        Ok(())
    }

    // ---- Daily boards (board.rs): the server verifies, the chain counts ----

    /// Base layer, admin: the board of one app and UTC day (YYYYMMDD). `lower_wins` for time boards (Daily Race).
    pub fn open_board(ctx: Context<OpenBoard>, app: u8, day: u32, lower_wins: bool) -> Result<()> {
        require!(app <= MAX_APP, ArcadeError::BadBoard);
        require!(valid_day(day), ArcadeError::BadBoard);
        let clock = Clock::get()?;
        let b = &mut ctx.accounts.board;
        b.app = app;
        b.day = day;
        b.lower_wins = lower_wins;
        b.closed = false;
        b.submissions = 0;
        b.updated_at = clock.unix_timestamp;
        b.updated_slot = clock.slot;
        b.entries = Vec::new();
        b.bump = ctx.bumps.board;
        Ok(())
    }

    /// Base layer, admin: hand the board to the ER for the day. The validator commits it to Solana every
    /// `commit_frequency_ms`, so the base layer never lags far behind.
    pub fn delegate_board(ctx: Context<DelegateBoard>, app: u8, day: u32, commit_frequency_ms: u32) -> Result<()> {
        require!(commit_frequency_ms >= 60_000, ArcadeError::BadBoard);
        ctx.accounts.delegate_pda(
            &ctx.accounts.admin,
            &[BOARD_SEED, &[app], &day.to_le_bytes()],
            DelegateConfig { commit_frequency_ms, validator: ctx.remaining_accounts.first().map(|a| a.key()) },
        )?;
        Ok(())
    }

    /// On the ER (or the base layer before delegation), admin only: results the server has already replayed and verified.
    pub fn submit_scores(ctx: Context<SubmitScores>, scores: Vec<BoardEntry>) -> Result<()> {
        require!(!scores.is_empty() && scores.len() <= BOARD_SIZE, ArcadeError::BadBoard);
        let b = &mut ctx.accounts.board;
        require!(!b.closed, ArcadeError::BoardClosed);
        let lower = b.lower_wins;
        merge(&mut b.entries, &scores, lower, BOARD_SIZE);
        b.submissions = b.submissions.saturating_add(scores.len() as u32);
        let clock = Clock::get()?;
        b.updated_at = clock.unix_timestamp;
        b.updated_slot = clock.slot;
        Ok(())
    }

    /// Base layer, admin, from `SEED_LEAD_SECONDS` before the day: ask MagicBlock VRF for the Daily Run seed of `day`.
    /// Creates the `DaySeed` PDA on the first call; may be repeated until the callback has filled it (a lost request).
    pub fn request_day_seed(ctx: Context<RequestDaySeed>, day: u32) -> Result<()> {
        require!(valid_day(day), ArcadeError::BadBoard);
        require!(Clock::get()?.unix_timestamp >= day_start(day) - SEED_LEAD_SECONDS, ArcadeError::TooEarly);
        let s = &mut ctx.accounts.day_seed;
        require!(s.filled_at == 0, ArcadeError::SeedFilled);
        s.day = day;
        s.bump = ctx.bumps.day_seed;
        s.requested_at = Clock::get()?.unix_timestamp;
        let ix = create_request_randomness_ix_const(
            RequestRandomnessParams {
                payer: ctx.accounts.admin.key(),
                oracle_queue: ctx.accounts.oracle_queue.key(),
                callback_program_id: ID,
                callback_discriminator: instruction::DaySeedCallback::DISCRIMINATOR.to_vec(),
                caller_seed: day_start(day).to_le_bytes().repeat(4).try_into().unwrap_or([0; 32]),
                accounts_metas: Some(vec![SerializableAccountMeta { pubkey: s.key(), is_signer: false, is_writable: true }]),
                ..Default::default()
            },
            PROGRAM_IDENTITY,
        );
        ctx.accounts.invoke_signed_vrf(&ctx.accounts.admin.to_account_info(), &ix)?;
        Ok(())
    }

    /// VRF callback: the day's seed is in and never changes again.
    pub fn day_seed_callback(ctx: Context<DaySeedCallback>, randomness: [u8; 32]) -> Result<()> {
        let s = &mut ctx.accounts.day_seed;
        require!(s.filled_at == 0, ArcadeError::SeedFilled);
        s.seed = randomness;
        s.filled_at = Clock::get()?.unix_timestamp;
        Ok(())
    }

    /// On the ER after the day, admin: freeze the board, commit it to Solana and give it back to the base layer.
    pub fn close_board(ctx: Context<CloseBoard>) -> Result<()> {
        let clock = Clock::get()?;
        ctx.accounts.board.closed = true;
        ctx.accounts.board.updated_at = clock.unix_timestamp;
        ctx.accounts.board.updated_slot = clock.slot;
        ctx.accounts.board.exit(&crate::ID)?;
        MagicIntentBundleBuilder::new(
            ctx.accounts.admin.to_account_info(),
            ctx.accounts.magic_context.to_account_info(),
            ctx.accounts.magic_program.to_account_info(),
        )
        .commit_and_undelegate(&[ctx.accounts.board.to_account_info()])
        .build_and_invoke()?;
        Ok(())
    }

    // ---- STAKES (stakes.rs): prepared, not live. Only with the cargo feature `stakes`, then off until the config says on ----

    #[cfg(feature = "stakes")]
    pub fn init_stake_config(ctx: Context<InitStakeConfig>, referee: Pubkey, fee_wallet: Pubkey) -> Result<()> {
        stakes::do_init_stake_config(ctx, referee, fee_wallet)
    }

    #[cfg(feature = "stakes")]
    pub fn set_stake_config(ctx: Context<SetStakeConfig>, enabled: bool, referee: Pubkey, fee_bps: u16, fee_wallet: Pubkey, mints: Vec<Pubkey>) -> Result<()> {
        stakes::do_set_stake_config(ctx, enabled, referee, fee_bps, fee_wallet, mints)
    }

    #[cfg(feature = "stakes")]
    pub fn open_pot(ctx: Context<OpenPot>, id: u64, game: u8, stake: u64, seats: u8, join_until: i64, refund_after: i64) -> Result<()> {
        stakes::do_open_pot(ctx, id, game, stake, seats, join_until, refund_after)
    }

    #[cfg(feature = "stakes")]
    pub fn open_token_pot(ctx: Context<OpenTokenPot>, id: u64, game: u8, stake: u64, seats: u8, join_until: i64, refund_after: i64) -> Result<()> {
        stakes::do_open_token_pot(ctx, id, game, stake, seats, join_until, refund_after)
    }

    #[cfg(feature = "stakes")]
    pub fn join_pot(ctx: Context<JoinPot>) -> Result<()> {
        stakes::do_join_pot(ctx)
    }

    #[cfg(feature = "stakes")]
    pub fn leave_pot(ctx: Context<LeavePot>) -> Result<()> {
        stakes::do_leave_pot(ctx)
    }

    #[cfg(feature = "stakes")]
    pub fn lock_pot(ctx: Context<LockPot>) -> Result<()> {
        stakes::do_lock_pot(ctx)
    }

    #[cfg(feature = "stakes")]
    pub fn settle_pot<'info>(ctx: Context<'info, SettlePot<'info>>, winners: Vec<u8>, shares: Vec<u16>) -> Result<()> {
        stakes::do_settle_pot(ctx, winners, shares)
    }

    #[cfg(feature = "stakes")]
    pub fn refund_pot<'info>(ctx: Context<'info, RefundPot<'info>>) -> Result<()> {
        stakes::do_refund_pot(ctx)
    }

    // ---- PRIZE VAULT (prize.rs): same feature, same switch ----

    #[cfg(feature = "stakes")]
    pub fn open_prize(ctx: Context<OpenPrize>, id: u64, cup: [u8; 32], amounts: Vec<u64>, starts_at: i64, ends_at: i64, award_until: i64) -> Result<()> {
        prize::do_open_prize(ctx, id, cup, amounts, starts_at, ends_at, award_until)
    }

    #[cfg(feature = "stakes")]
    pub fn award_prize(ctx: Context<AwardPrize>, winners: Vec<Pubkey>, result: [u8; 32]) -> Result<()> {
        prize::do_award_prize(ctx, winners, result)
    }

    #[cfg(feature = "stakes")]
    pub fn stop_award(ctx: Context<StopAward>, referee: Pubkey) -> Result<()> {
        prize::do_stop_award(ctx, referee)
    }

    #[cfg(feature = "stakes")]
    pub fn pay_prize(ctx: Context<PayPrize>, place: u8) -> Result<()> {
        prize::do_pay_prize(ctx, place)
    }

    #[cfg(feature = "stakes")]
    pub fn close_prize(ctx: Context<ClosePrize>) -> Result<()> {
        prize::do_close_prize(ctx)
    }
}

/// The player behind a signer: the wallet itself, or the wallet a valid session key belongs to.
fn signer_of<'info>(signer: &Signer<'info>, token: &Option<Account<'info, SessionTokenV2>>) -> Result<Pubkey> {
    match token {
        Some(t) => {
            let ok = t.validate(ValidityCheckerV2 { session_token: t.clone(), session_signer: signer.clone(), authority: t.authority, target_program: crate::ID })?;
            require!(ok, ArcadeError::BadSession);
            Ok(t.authority)
        }
        None => Ok(signer.key()),
    }
}

#[repr(u8)]
pub enum RoundStatus {
    Open = 0,
    Running = 1,
    Reported = 2,
    Expired = 3,
    Recorded = 4,
}

#[account]
#[derive(InitSpace)]
pub struct Config {
    pub admin: Pubkey,
    pub bump: u8,
}

#[account]
#[derive(InitSpace)]
pub struct Player {
    pub authority: Pubkey,
    /// Chart Pts on-chain: mirrored by the server from what the player earned in the app. No transfer, no payout.
    pub chart_pts: u64,
    pub duel_rounds: u32,
    pub duel_wins: u32,
    pub bump: u8,
}

#[account]
#[derive(InitSpace)]
pub struct DuelRound {
    pub authority: Pubkey,
    pub id: u64,
    pub status: u8,
    /// VRF output: the app spawns its bots from it (lib/console/duel/npcs.ts spawnNpcs).
    pub seed: [u8; 32],
    pub started_at: i64,
    pub bots: u8,
    pub bots_down: u8,
    pub hits_given: u16,
    pub hits_taken: u8,
    pub won: bool,
    pub bump: u8,
}

#[account]
#[derive(InitSpace)]
pub struct DayBoard {
    pub app: u8,
    /// UTC date as YYYYMMDD.
    pub day: u32,
    pub lower_wins: bool,
    pub closed: bool,
    /// Verified results the server sent (including ones that did not change the board).
    pub submissions: u32,
    /// Cluster time and slot of the last write (submit or close), for "updated at" on the app's boards.
    pub updated_at: i64,
    pub updated_slot: u64,
    #[max_len(BOARD_SIZE)]
    pub entries: Vec<BoardEntry>,
    pub bump: u8,
}

#[account]
#[derive(InitSpace)]
pub struct DaySeed {
    /// UTC date as YYYYMMDD.
    pub day: u32,
    /// VRF output; the app's simulation seed is its first four bytes, little endian (seed::sim_seed).
    pub seed: [u8; 32],
    pub requested_at: i64,
    /// 0 until the VRF callback has run.
    pub filled_at: i64,
    pub bump: u8,
}

#[vrf]
#[derive(Accounts)]
#[instruction(day: u32)]
pub struct RequestDaySeed<'info> {
    #[account(mut, address = config.admin @ ArcadeError::NotAdmin)]
    pub admin: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(init_if_needed, payer = admin, space = 8 + DaySeed::INIT_SPACE, seeds = [DAY_SEED, &day.to_le_bytes()], bump)]
    pub day_seed: Account<'info, DaySeed>,
    /// CHECK: validated by the VRF program.
    #[account(mut)]
    pub oracle_queue: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

#[vrf_callback]
#[derive(Accounts)]
pub struct DaySeedCallback<'info> {
    /// The VRF program's signature on the callback.
    #[account(address = VRF_CALLBACK_IDENTITY)]
    pub vrf_program_identity: Signer<'info>,
    #[account(mut, seeds = [DAY_SEED, &day_seed.day.to_le_bytes()], bump = day_seed.bump)]
    pub day_seed: Account<'info, DaySeed>,
}

#[event]
pub struct DuelRecorded {
    pub round: Pubkey,
    pub player: Pubkey,
    pub bots_down: u8,
    pub won: bool,
}

#[derive(Accounts)]
pub struct InitConfig<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(init, payer = payer, space = 8 + Config::INIT_SPACE, seeds = [CONFIG_SEED], bump)]
    pub config: Account<'info, Config>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct InitPlayer<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(init, payer = authority, space = 8 + Player::INIT_SPACE, seeds = [PLAYER_SEED, authority.key().as_ref()], bump)]
    pub player: Account<'info, Player>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct GrantPts<'info> {
    #[account(address = config.admin @ ArcadeError::NotAdmin)]
    pub admin: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(mut, seeds = [PLAYER_SEED, player.authority.as_ref()], bump = player.bump)]
    pub player: Account<'info, Player>,
}

#[derive(Accounts)]
#[instruction(id: u64)]
pub struct CreateRound<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(init, payer = authority, space = 8 + DuelRound::INIT_SPACE, seeds = [ROUND_SEED, authority.key().as_ref(), &id.to_le_bytes()], bump)]
    pub round: Account<'info, DuelRound>,
    pub system_program: Program<'info, System>,
}

#[delegate]
#[derive(Accounts)]
#[instruction(id: u64)]
pub struct DelegateRound<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    /// CHECK: the round PDA of (authority, id); read by hand before the delegation CPI.
    #[account(mut, del, seeds = [ROUND_SEED, authority.key().as_ref(), &id.to_le_bytes()], bump)]
    pub pda: UncheckedAccount<'info>,
}

#[vrf]
#[derive(Accounts)]
pub struct RequestSeed<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(seeds = [ROUND_SEED, round.authority.as_ref(), &round.id.to_le_bytes()], bump = round.bump)]
    pub round: Account<'info, DuelRound>,
    /// CHECK: validated by the VRF program.
    #[account(mut)]
    pub oracle_queue: UncheckedAccount<'info>,
}

/// `#[vrf]` requests are scoped: the VRF program signs the callback with this program's scoped identity, which
/// is checked here as `vrf_program_identity` (declared by hand, see `VRF_CALLBACK_IDENTITY`).
#[vrf_callback]
#[derive(Accounts)]
pub struct SeedCallback<'info> {
    /// The VRF program's signature on the callback.
    #[account(address = VRF_CALLBACK_IDENTITY)]
    pub vrf_program_identity: Signer<'info>,
    #[account(mut)]
    pub round: Account<'info, DuelRound>,
}

#[derive(Accounts)]
pub struct Report<'info> {
    /// The player's wallet, or the session key it signed once.
    pub signer: Signer<'info>,
    #[account(mut, seeds = [ROUND_SEED, round.authority.as_ref(), &round.id.to_le_bytes()], bump = round.bump)]
    pub round: Account<'info, DuelRound>,
    pub session_token: Option<Account<'info, SessionTokenV2>>,
}

#[commit]
#[derive(Accounts)]
pub struct Finish<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(mut, seeds = [ROUND_SEED, round.authority.as_ref(), &round.id.to_le_bytes()], bump = round.bump)]
    pub round: Account<'info, DuelRound>,
}

#[derive(Accounts)]
pub struct Record<'info> {
    #[account(mut, seeds = [ROUND_SEED, round.authority.as_ref(), &round.id.to_le_bytes()], bump = round.bump)]
    pub round: Account<'info, DuelRound>,
    #[account(mut, seeds = [PLAYER_SEED, round.authority.as_ref()], bump = player.bump)]
    pub player: Account<'info, Player>,
}

#[derive(Accounts)]
#[instruction(app: u8, day: u32)]
pub struct OpenBoard<'info> {
    #[account(mut, address = config.admin @ ArcadeError::NotAdmin)]
    pub admin: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(init, payer = admin, space = 8 + DayBoard::INIT_SPACE, seeds = [BOARD_SEED, &[app], &day.to_le_bytes()], bump)]
    pub board: Account<'info, DayBoard>,
    pub system_program: Program<'info, System>,
}

#[delegate]
#[derive(Accounts)]
#[instruction(app: u8, day: u32)]
pub struct DelegateBoard<'info> {
    #[account(mut, address = config.admin @ ArcadeError::NotAdmin)]
    pub admin: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    /// CHECK: the board PDA of (app, day); the seeds are checked, the delegation CPI owns it afterwards.
    #[account(mut, del, seeds = [BOARD_SEED, &[app], &day.to_le_bytes()], bump)]
    pub pda: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct SubmitScores<'info> {
    #[account(address = config.admin @ ArcadeError::NotAdmin)]
    pub admin: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(mut, seeds = [BOARD_SEED, &[board.app], &board.day.to_le_bytes()], bump = board.bump)]
    pub board: Account<'info, DayBoard>,
}

#[commit]
#[derive(Accounts)]
pub struct CloseBoard<'info> {
    #[account(mut, address = config.admin @ ArcadeError::NotAdmin)]
    pub admin: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,
    #[account(mut, seeds = [BOARD_SEED, &[board.app], &board.day.to_le_bytes()], bump = board.bump)]
    pub board: Account<'info, DayBoard>,
}

#[error_code]
pub enum ArcadeError {
    #[msg("Chart Pts must stay a closed loop")]
    ClosedLoop,
    #[msg("Only the configured admin may do this")]
    NotAdmin,
    #[msg("Grant is zero or above the daily cap")]
    GrantTooLarge,
    #[msg("The round is not in the right phase")]
    WrongStatus,
    #[msg("Not your round")]
    NotYourRound,
    #[msg("Session key invalid or expired")]
    BadSession,
    #[msg("The round's time is over")]
    TooLate,
    #[msg("Result out of the round's range")]
    BadResult,
    #[msg("Arithmetic overflow")]
    Overflow,
    #[msg("Board app, day or batch invalid")]
    BadBoard,
    #[msg("The board of this day is closed")]
    BoardClosed,
    #[msg("The day has not begun yet")]
    TooEarly,
    #[msg("The day's seed is already drawn")]
    SeedFilled,
    // STAKES (feature `stakes`); appended so the codes above stay the same.
    #[msg("Stakes are switched off")]
    StakesOff,
    #[msg("This currency is not allowed for pots")]
    MintNotAllowed,
    #[msg("Pot game, seats, stake or timing invalid")]
    BadPot,
    #[msg("Fee above the hard cap")]
    FeeTooHigh,
    #[msg("The pot takes no more players")]
    PotClosed,
    #[msg("All seats are taken")]
    PotFull,
    #[msg("Already seated in this pot")]
    AlreadySeated,
    #[msg("Not seated in this pot")]
    NotSeated,
    #[msg("Only the pot's creator may do this")]
    NotYourPot,
    #[msg("The pot is not ready for a result")]
    PotNotReady,
    #[msg("Only the pot's referee may report the result")]
    NotReferee,
    #[msg("The referee's time is over; the pot can only be refunded")]
    RefundDue,
    #[msg("The refund is not due yet")]
    RefundNotDue,
    #[msg("Recipient accounts do not match the seats")]
    WrongRecipients,
    // PRIZE VAULT (feature `stakes`)
    #[msg("Prize amounts, cup or timing invalid")]
    BadPrize,
    #[msg("The winners do not fit the prize")]
    BadWinners,
    #[msg("Not possible at this time")]
    WrongTime,
    #[msg("This place is already paid or was not awarded")]
    NothingToPay,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_fit() {
        assert!(8 + DayBoard::INIT_SPACE < 10_240, "{}", DayBoard::INIT_SPACE);
        assert!(8 + DuelRound::INIT_SPACE < 200, "{}", DuelRound::INIT_SPACE);
    }

    #[test]
    fn round_matches_the_app() {
        // lib/console/duel/rules.ts: matchMs 180_000, npcs 2, lives PVP_LIVES (3).
        assert_eq!((ROUND_SECONDS, ROUND_BOTS, LIVES), (180, 2, 3));
    }

    #[test]
    fn chart_pts_stay_closed() {
        assert!(CHART_PTS_CLOSED);
    }
}

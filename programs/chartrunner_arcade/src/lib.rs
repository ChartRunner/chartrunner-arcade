//! chartrunner_arcade: the on-chain side of the ChartRunner OS minigames (Solana Blitz v11, MagicBlock).
//!
//! Devnet only. Chart Pts only: a `u64` in the player's PDA, not a token. There is no instruction that moves Chart
//! Pts between players except a match result, none that buys them and none that pays them out (plan blitz11,
//! section 3, the closed loop). `CHART_PTS_CLOSED` pins that; if it is ever false, every game must be re-assessed.
//!
//! This first module is ARCADE DUEL (handoff blitz11/02):
//!
//! ```text
//! base layer: create_duel (stake held in the match) → join_duel → delegate_duel
//! ER:         request_seed (VRF) → seed_callback (match starts) → schedule_ticks (Hydra crank, 3:00 + margin)
//!             submit_input (player or its session key, no wallet popup) … tick (crank only) … finish (commit + undelegate)
//! base layer: settle (pot to the winner, refund on a draw; the app's server reads this for chart_ledger)
//! ```
//!
//! DAILY BOARDS (board.rs): open_board → delegate_board (validator commits every `commit_frequency_ms`) →
//! submit_scores (server, after its replay) … close_board (commit + undelegate after the UTC day).
//!
//! The referee is `duel_core::step`, the same rules the app runs (checked against recorded app matches).

use anchor_lang::prelude::*;
use anchor_lang::solana_program::sysvar::SysvarId;
use anchor_lang::system_program::{transfer, Transfer};
use duel_core::{DuelInput, DuelState, TerrainCandle};
use ephemeral_rollups_sdk::anchor::{commit, delegate, ephemeral, vrf};
use ephemeral_rollups_sdk::consts::{EPHEMERAL_VAULT_ID, MAGIC_PROGRAM_ID};
use ephemeral_rollups_sdk::cpi::DelegateConfig;
use ephemeral_rollups_sdk::crank::hydra::{ephemeral as hydra_cpi, find_ephemeral_crank_pda, require_hydra_crank, CreateArgs};
use ephemeral_rollups_sdk::ephem::MagicIntentBundleBuilder;
use ephemeral_rollups_sdk::ephemeral_accounts::rent as ephemeral_rent;
use ephemeral_rollups_sdk::vrf::consts::program_identity_pubkey;
use ephemeral_rollups_sdk::vrf::instructions::{create_request_randomness_ix_const, RequestRandomnessParams};
use ephemeral_rollups_sdk::vrf::types::SerializableAccountMeta;
use hydra_api::instruction::{SchedMeta, ScheduledIx};
use hydra_api::state::{crank_account_size, region_len_for};
use session_keys::{SessionTokenV2, ValidityCheckerV2};

pub mod board;
use board::{merge, valid_day, BoardEntry, BOARD_SEED, BOARD_SIZE, MAX_APP};

// Placeholder: `anchor keys sync` writes the real program id before the first devnet deploy.
declare_id!("CRArcade11111111111111111111111111111111111");

/// This program's VRF identity (the request is signed with it; the callback comes back from the VRF program).
const PROGRAM_IDENTITY: Pubkey = program_identity_pubkey(&ID);

/// Chart Pts are a closed loop. Do not flip without a new legal review (plan blitz11, section 3).
pub const CHART_PTS_CLOSED: bool = true;

pub const CONFIG_SEED: &[u8] = b"config";
pub const PLAYER_SEED: &[u8] = b"player";
pub const DUEL_SEED: &[u8] = b"duel";

/// Stakes a duel accepts (handoff 02, open question 1: proposal, Julian decides).
pub const DUEL_STAKES: [u64; 3] = [10, 25, 50];
/// The most Chart Pts the server may mirror onto a player in one call (OS daily cap, handoff 01-os E).
pub const MAX_GRANT: u64 = 300;
/// Steps the crank advances per run: 2 × 50 ms = the handoff's 100 ms input cadence.
pub const STEPS_PER_TICK: u32 = 2;
/// Terrain candles stored with a match (the daily chart has 120).
pub const MAX_TERRAIN: usize = 128;
/// Upper bounds for the stored match state. Far above what the rules produce (about 32 bullets and a handful of bears).
pub const MAX_BULLETS: usize = 64;
pub const MAX_BEARS: usize = 64;

#[ephemeral]
#[program]
pub mod chartrunner_arcade {
    use super::*;

    /// Once: who may mirror earned Chart Pts from the app's ledger onto player accounts.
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

    /// Open a duel. The creator's stake moves from their player account into the match (no house cut, ever).
    pub fn create_duel(ctx: Context<CreateDuel>, id: u64, stake: u64, terrain: Vec<[u8; 3]>) -> Result<()> {
        require!(DUEL_STAKES.contains(&stake), ArcadeError::BadStake);
        require!(terrain.len() >= 10 && terrain.len() <= MAX_TERRAIN, ArcadeError::BadTerrain);
        for t in &terrain {
            let (top, bot) = (t[0] as i32, t[1] as i32);
            require!(top >= duel_core::BAND_TOP && bot <= duel_core::BAND_BOTTOM && bot > top && t[2] <= 1, ArcadeError::BadTerrain);
        }
        let p = &mut ctx.accounts.player;
        p.chart_pts = p.chart_pts.checked_sub(stake).ok_or(ArcadeError::NotEnoughPts)?;

        // The match pays the ephemeral rent of its crank on the ER, where no wallet can: top it up now.
        let info = ctx.accounts.duel.to_account_info();
        let (metas, data) = scheduled_tick(&info.key());
        let needed = Rent::get()?.minimum_balance(info.data_len()) + ephemeral_rent(crank_account_size(region_len_for(metas.len(), data.len())) as u32);
        let missing = needed.saturating_sub(info.lamports());
        if missing > 0 {
            transfer(CpiContext::new(ctx.accounts.system_program.key(), Transfer { from: ctx.accounts.authority.to_account_info(), to: info }), missing)?;
        }

        let d = &mut ctx.accounts.duel;
        d.id = id;
        d.creator = ctx.accounts.authority.key();
        d.players = [ctx.accounts.authority.key(), Pubkey::default()];
        d.stake = stake;
        d.status = Status::Open as u8;
        d.terrain = terrain;
        d.bump = ctx.bumps.duel;
        Ok(())
    }

    /// The creator takes an open duel back before anyone joined; the stake returns.
    pub fn cancel_duel(ctx: Context<CancelDuel>) -> Result<()> {
        let d = &mut ctx.accounts.duel;
        require!(d.status == Status::Open as u8, ArcadeError::WrongStatus);
        let p = &mut ctx.accounts.player;
        p.chart_pts = p.chart_pts.checked_add(d.stake).ok_or(ArcadeError::Overflow)?;
        d.status = Status::Cancelled as u8;
        Ok(())
    }

    /// The second player puts in the same stake.
    pub fn join_duel(ctx: Context<JoinDuel>) -> Result<()> {
        let d = &mut ctx.accounts.duel;
        require!(d.status == Status::Open as u8, ArcadeError::WrongStatus);
        require_keys_neq!(d.creator, ctx.accounts.authority.key(), ArcadeError::SamePlayer);
        let p = &mut ctx.accounts.player;
        p.chart_pts = p.chart_pts.checked_sub(d.stake).ok_or(ArcadeError::NotEnoughPts)?;
        d.players[1] = ctx.accounts.authority.key();
        d.status = Status::Ready as u8;
        Ok(())
    }

    /// Hand the match to the Ephemeral Rollup. Only a ready match, only one of its players.
    pub fn delegate_duel(ctx: Context<DelegateDuel>) -> Result<()> {
        let (creator, id, status, players) = {
            let data = ctx.accounts.pda.try_borrow_data()?;
            let d = DuelMatch::try_deserialize(&mut &data[..])?;
            (d.creator, d.id, d.status, d.players)
        };
        require!(status == Status::Ready as u8, ArcadeError::WrongStatus);
        require!(players.contains(&ctx.accounts.payer.key()), ArcadeError::NotAPlayer);
        ctx.accounts.delegate_pda(
            &ctx.accounts.payer,
            &[DUEL_SEED, creator.as_ref(), &id.to_le_bytes()],
            DelegateConfig { validator: ctx.remaining_accounts.first().map(|a| a.key()), ..Default::default() },
        )?;
        Ok(())
    }

    /// On the ER: ask MagicBlock VRF for the match seed (bears, everything random in the match).
    pub fn request_seed(ctx: Context<RequestSeed>, client_seed: u8) -> Result<()> {
        let d = &ctx.accounts.duel;
        require!(d.status == Status::Ready as u8, ArcadeError::WrongStatus);
        require!(d.players.contains(&ctx.accounts.payer.key()), ArcadeError::NotAPlayer);
        let ix = create_request_randomness_ix_const(RequestRandomnessParams {
            payer: ctx.accounts.payer.key(),
            oracle_queue: ctx.accounts.oracle_queue.key(),
            callback_program_id: ID,
            callback_discriminator: instruction::SeedCallback::DISCRIMINATOR.to_vec(),
            caller_seed: [client_seed; 32],
            accounts_metas: Some(vec![SerializableAccountMeta { pubkey: ctx.accounts.duel.key(), is_signer: false, is_writable: true }]),
            ..Default::default()
        }, PROGRAM_IDENTITY);
        ctx.accounts.invoke_signed_vrf(&ctx.accounts.payer.to_account_info(), &ix)?;
        Ok(())
    }

    /// VRF callback: the seed is in, the match starts at step 0.
    pub fn seed_callback(ctx: Context<SeedCallback>, randomness: [u8; 32]) -> Result<()> {
        let d = &mut ctx.accounts.duel;
        require!(d.status == Status::Ready as u8, ArcadeError::WrongStatus);
        let seed = u32::from_le_bytes([randomness[0], randomness[1], randomness[2], randomness[3]]);
        d.game = GameState::from_core(&duel_core::new_duel(seed));
        d.inputs = [0, 0];
        d.start_slot = Clock::get()?.slot;
        d.status = Status::Running as u8;
        Ok(())
    }

    /// On the ER: the crank that drives the match. Runs every `interval_slots` until 3:00 plus `margin` runs.
    pub fn schedule_ticks(ctx: Context<ScheduleTicks>, seed: [u8; 32], interval_slots: u64, margin: u64) -> Result<()> {
        require!(ctx.accounts.duel.status == Status::Running as u8, ArcadeError::WrongStatus);
        require!(ctx.accounts.duel.players.contains(&ctx.accounts.payer.key()), ArcadeError::NotAPlayer);
        require!(ctx.accounts.duel.crank == Pubkey::default(), ArcadeError::CrankExists);
        require!(interval_slots > 0, ArcadeError::BadCrank);
        let duel_key = ctx.accounts.duel.key();
        let (expected, _) = find_ephemeral_crank_pda(&duel_key.to_bytes(), &seed);
        require_keys_eq!(ctx.accounts.crank.key(), Pubkey::new_from_array(expected.to_bytes()), ArcadeError::BadCrank);
        let (metas, data) = scheduled_tick(&duel_key);
        let runs = (duel_core::MATCH_TICKS / STEPS_PER_TICK) as u64 + margin;
        let (creator, id, bump) = (ctx.accounts.duel.creator, ctx.accounts.duel.id, ctx.accounts.duel.bump);
        hydra_cpi::create(
            &ctx.accounts.duel.to_account_info(),
            &ctx.accounts.crank.to_account_info(),
            &ctx.accounts.vault.to_account_info(),
            &ctx.accounts.magic_program.to_account_info(),
            &CreateArgs {
                seed,
                authority: ctx.accounts.payer.key().to_bytes(),
                start_slot: Clock::get()?.slot + interval_slots,
                interval_slots,
                remaining: runs,
                priority_tip: 0,
                cu_limit: 0,
                scheduled: &[ScheduledIx { program_id: crate::ID.to_bytes(), metas: &metas, data: &data }],
            },
            &[&[DUEL_SEED, creator.as_ref(), &id.to_le_bytes(), &[bump]]],
        )?;
        ctx.accounts.duel.crank = ctx.accounts.crank.key();
        Ok(())
    }

    /// A player's held keys, by the player's wallet or its session key (one popup at join, none in the match).
    pub fn submit_input(ctx: Context<SubmitInput>, bits: u8) -> Result<()> {
        require!(bits < 32, ArcadeError::BadInput);
        let d = &ctx.accounts.duel;
        require!(d.status == Status::Running as u8, ArcadeError::WrongStatus);
        let authority = match &ctx.accounts.session_token {
            Some(token) => {
                let ok = token.validate(ValidityCheckerV2 {
                    session_token: token.clone(),
                    session_signer: ctx.accounts.signer.clone(),
                    authority: token.authority,
                    target_program: crate::ID,
                })?;
                require!(ok, ArcadeError::BadSession);
                token.authority
            }
            None => ctx.accounts.signer.key(),
        };
        let side = d.players.iter().position(|p| *p == authority).ok_or(ArcadeError::NotAPlayer)?;
        // Shield and special act once: keep a press until a tick consumed it.
        let d = &mut ctx.accounts.duel;
        let keep = d.inputs[side] & 0b11000;
        d.inputs[side] = bits | keep;
        Ok(())
    }

    /// Crank only: advance the match by STEPS_PER_TICK steps with the players' latest keys. Stops by itself at the end.
    pub fn tick(ctx: Context<Tick>) -> Result<()> {
        #[cfg(not(feature = "cu-probe"))]
        require_hydra_crank(&ctx.accounts.instructions_sysvar.to_account_info(), &ctx.accounts.duel.crank, 0)?;
        let d = &mut ctx.accounts.duel;
        if d.status != Status::Running as u8 {
            return Ok(());
        }
        let terrain: Vec<TerrainCandle> = d.terrain.iter().map(|t| TerrainCandle { top: t[0] as i32, bot: t[1] as i32, green: t[2] == 1 }).collect();
        let mut s = d.game.to_core();
        for _ in 0..STEPS_PER_TICK {
            if s.over {
                break;
            }
            let inputs = [DuelInput::from_bits(d.inputs[0]), DuelInput::from_bits(d.inputs[1])];
            s = duel_core::step(&s, &terrain, inputs);
            d.inputs = [d.inputs[0] & 0b00111, d.inputs[1] & 0b00111];
        }
        require!(s.bullets.len() <= MAX_BULLETS && s.bears.len() <= MAX_BEARS, ArcadeError::StateTooLarge);
        if s.over {
            d.status = Status::Over as u8;
        }
        d.game = GameState::from_core(&s);
        Ok(())
    }

    /// On the ER, after the end: write the result back to Solana and release the match. Anyone may call it.
    pub fn finish(ctx: Context<Finish>) -> Result<()> {
        require!(ctx.accounts.duel.status == Status::Over as u8, ArcadeError::WrongStatus);
        MagicIntentBundleBuilder::new(
            ctx.accounts.payer.to_account_info(),
            ctx.accounts.magic_context.to_account_info(),
            ctx.accounts.magic_program.to_account_info(),
        )
        .commit_and_undelegate(&[ctx.accounts.duel.to_account_info()])
        .build_and_invoke()?;
        Ok(())
    }

    // ---- Daily boards (board.rs): the server verifies, the chain counts ----

    /// Base layer, admin: the board of one app and UTC day (YYYYMMDD). `lower_wins` for time boards (Daily Race).
    pub fn open_board(ctx: Context<OpenBoard>, app: u8, day: u32, lower_wins: bool) -> Result<()> {
        require!(app <= MAX_APP, ArcadeError::BadBoard);
        require!(valid_day(day), ArcadeError::BadBoard);
        let b = &mut ctx.accounts.board;
        b.app = app;
        b.day = day;
        b.lower_wins = lower_wins;
        b.closed = false;
        b.submissions = 0;
        let clock = Clock::get()?;
        b.updated_at = clock.unix_timestamp;
        b.updated_slot = clock.slot;
        b.entries = Vec::new();
        b.bump = ctx.bumps.board;
        Ok(())
    }

    /// Base layer, admin: hand the board to the ER for the day. The validator commits it to Solana every
    /// `commit_frequency_ms` (the app's daily commit, or shorter), so the base layer never lags far behind.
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

    /// Base layer, after `finish`: the pot to the winner, the stakes back on a draw. Once.
    pub fn settle(ctx: Context<Settle>) -> Result<()> {
        let d = &mut ctx.accounts.duel;
        require!(d.status == Status::Over as u8, ArcadeError::WrongStatus);
        let winner = match d.game.winner {
            0 => Some(0),
            1 => Some(1),
            _ => None,
        };
        let pay = duel_core::settle_pot(d.stake, winner);
        let (a, b) = (&mut ctx.accounts.player0, &mut ctx.accounts.player1);
        a.chart_pts = a.chart_pts.checked_add(pay[0]).ok_or(ArcadeError::Overflow)?;
        b.chart_pts = b.chart_pts.checked_add(pay[1]).ok_or(ArcadeError::Overflow)?;
        match winner {
            Some(0) => {
                a.duel_wins += 1;
                b.duel_losses += 1;
            }
            Some(_) => {
                b.duel_wins += 1;
                a.duel_losses += 1;
            }
            None => {}
        }
        d.status = Status::Settled as u8;
        emit!(DuelSettled { duel: d.key(), winner: d.game.winner, stake: d.stake, players: d.players, hits: [d.game.ships[0].hits, d.game.ships[1].hits] });
        Ok(())
    }
}

/// The instruction the crank runs. Hydra rejects signers in scheduled instructions; the sysvar authenticates the crank.
fn scheduled_tick(duel: &Pubkey) -> ([SchedMeta; 2], Vec<u8>) {
    (
        [SchedMeta::writable(duel.to_bytes()), SchedMeta::readonly(Instructions::id().to_bytes())],
        anchor_lang::InstructionData::data(&crate::instruction::Tick {}),
    )
}

#[repr(u8)]
pub enum Status {
    Open = 0,
    Ready = 1,
    Running = 2,
    Over = 3,
    Settled = 4,
    Cancelled = 5,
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
    /// Chart Pts on-chain: earned in the app (mirrored by the server) or won in a match. No transfer, no payout.
    pub chart_pts: u64,
    pub duel_wins: u32,
    pub duel_losses: u32,
    pub bump: u8,
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Default, InitSpace)]
pub struct ShipS {
    pub x: i16,
    pub lives: i8,
    pub hits: u8,
    pub fire_cd: i16,
    pub shield: i16,
    pub shield_cd: i16,
    pub charge: i8,
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, InitSpace)]
pub struct BulletS {
    pub x: i16,
    pub y: i16,
    pub owner: u8,
    pub pierce: bool,
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, InitSpace)]
pub struct BearS {
    pub x: i16,
    pub y: i16,
    pub target: u8,
}

/// The match as stored: `duel_core::DuelState` in small integers.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Default, InitSpace)]
pub struct GameState {
    pub tick: u32,
    pub seed: u32,
    pub rng: u32,
    pub ships: [ShipS; 2],
    #[max_len(64)]
    pub bullets: Vec<BulletS>,
    #[max_len(64)]
    pub bears: Vec<BearS>,
    #[max_len(220)]
    pub slot_hp: Vec<u8>,
    pub over: bool,
    /// 0 or 1, 2 = draw or still running.
    pub winner: u8,
}

impl GameState {
    pub fn from_core(s: &DuelState) -> Self {
        let ship = |x: &duel_core::Ship| ShipS { x: x.x as i16, lives: x.lives as i8, hits: x.hits as u8, fire_cd: x.fire_cd as i16, shield: x.shield as i16, shield_cd: x.shield_cd as i16, charge: x.charge as i8 };
        GameState {
            tick: s.tick,
            seed: s.seed,
            rng: s.rng,
            ships: [ship(&s.ships[0]), ship(&s.ships[1])],
            bullets: s.bullets.iter().map(|b| BulletS { x: b.x as i16, y: b.y as i16, owner: b.owner, pierce: b.pierce }).collect(),
            bears: s.bears.iter().map(|b| BearS { x: b.x as i16, y: b.y as i16, target: b.target }).collect(),
            slot_hp: s.slot_hp.clone(),
            over: s.over,
            winner: s.winner.unwrap_or(2),
        }
    }

    pub fn to_core(&self) -> DuelState {
        let ship = |x: &ShipS| duel_core::Ship { x: x.x as i32, lives: x.lives as i32, hits: x.hits as i32, fire_cd: x.fire_cd as i32, shield: x.shield as i32, shield_cd: x.shield_cd as i32, charge: x.charge as i32 };
        DuelState {
            tick: self.tick,
            seed: self.seed,
            rng: self.rng,
            ships: [ship(&self.ships[0]), ship(&self.ships[1])],
            bullets: self.bullets.iter().map(|b| duel_core::Bullet { x: b.x as i32, y: b.y as i32, owner: b.owner, pierce: b.pierce }).collect(),
            bears: self.bears.iter().map(|b| duel_core::Bear { x: b.x as i32, y: b.y as i32, target: b.target }).collect(),
            slot_hp: self.slot_hp.clone(),
            over: self.over,
            winner: match self.winner {
                0 => Some(0),
                1 => Some(1),
                _ => None,
            },
        }
    }
}

#[account]
#[derive(InitSpace)]
pub struct DuelMatch {
    pub id: u64,
    pub creator: Pubkey,
    /// Side 0 (creator, bottom) and side 1 (joiner, top).
    pub players: [Pubkey; 2],
    /// Chart Pts each player put in. The pot is twice this; the house takes nothing.
    pub stake: u64,
    pub status: u8,
    pub crank: Pubkey,
    pub start_slot: u64,
    /// Today's chart as terrain: [top, bottom, green] per candle, in field pixels.
    #[max_len(128)]
    pub terrain: Vec<[u8; 3]>,
    /// Latest held keys per side (bits as in duel_core::DuelInput).
    pub inputs: [u8; 2],
    pub game: GameState,
    pub bump: u8,
}

#[event]
pub struct DuelSettled {
    pub duel: Pubkey,
    pub winner: u8,
    pub stake: u64,
    pub players: [Pubkey; 2],
    pub hits: [u8; 2],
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
pub struct CreateDuel<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(mut, seeds = [PLAYER_SEED, authority.key().as_ref()], bump = player.bump)]
    pub player: Account<'info, Player>,
    #[account(init, payer = authority, space = 8 + DuelMatch::INIT_SPACE, seeds = [DUEL_SEED, authority.key().as_ref(), &id.to_le_bytes()], bump)]
    pub duel: Account<'info, DuelMatch>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct CancelDuel<'info> {
    pub authority: Signer<'info>,
    #[account(mut, seeds = [PLAYER_SEED, authority.key().as_ref()], bump = player.bump)]
    pub player: Account<'info, Player>,
    #[account(mut, has_one = creator @ ArcadeError::NotAPlayer, seeds = [DUEL_SEED, creator.key().as_ref(), &duel.id.to_le_bytes()], bump = duel.bump)]
    pub duel: Account<'info, DuelMatch>,
    /// CHECK: must be the signer; named for has_one.
    #[account(address = authority.key())]
    pub creator: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct JoinDuel<'info> {
    pub authority: Signer<'info>,
    #[account(mut, seeds = [PLAYER_SEED, authority.key().as_ref()], bump = player.bump)]
    pub player: Account<'info, Player>,
    #[account(mut, seeds = [DUEL_SEED, duel.creator.as_ref(), &duel.id.to_le_bytes()], bump = duel.bump)]
    pub duel: Account<'info, DuelMatch>,
}

#[delegate]
#[derive(Accounts)]
pub struct DelegateDuel<'info> {
    pub payer: Signer<'info>,
    /// CHECK: the duel PDA, read by hand before the delegation CPI (Anchor must not write it back after).
    #[account(mut, del)]
    pub pda: UncheckedAccount<'info>,
}

#[vrf]
#[derive(Accounts)]
pub struct RequestSeed<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(seeds = [DUEL_SEED, duel.creator.as_ref(), &duel.id.to_le_bytes()], bump = duel.bump)]
    pub duel: Account<'info, DuelMatch>,
    /// CHECK: validated by the VRF program.
    #[account(mut)]
    pub oracle_queue: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct SeedCallback<'info> {
    /// Only the VRF program signs with its identity.
    #[account(address = ephemeral_rollups_sdk::vrf::consts::VRF_PROGRAM_IDENTITY)]
    pub vrf_program_identity: Signer<'info>,
    #[account(mut)]
    pub duel: Account<'info, DuelMatch>,
}

#[derive(Accounts)]
pub struct ScheduleTicks<'info> {
    pub payer: Signer<'info>,
    #[account(mut, seeds = [DUEL_SEED, duel.creator.as_ref(), &duel.id.to_le_bytes()], bump = duel.bump)]
    pub duel: Account<'info, DuelMatch>,
    /// CHECK: Hydra crank PDA [b"crank", duel, seed], checked in the handler.
    #[account(mut)]
    pub crank: UncheckedAccount<'info>,
    /// CHECK: ephemeral rent vault.
    #[account(mut, address = EPHEMERAL_VAULT_ID)]
    pub vault: UncheckedAccount<'info>,
    /// CHECK: Magic program.
    #[account(address = MAGIC_PROGRAM_ID)]
    pub magic_program: UncheckedAccount<'info>,
    /// CHECK: Hydra ephemeral program, invoked via CPI.
    #[account(address = hydra_api::ephemeral::ID)]
    pub hydra_program: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct SubmitInput<'info> {
    /// The player's wallet, or the session key it signed once.
    pub signer: Signer<'info>,
    #[account(mut, seeds = [DUEL_SEED, duel.creator.as_ref(), &duel.id.to_le_bytes()], bump = duel.bump)]
    pub duel: Account<'info, DuelMatch>,
    pub session_token: Option<Account<'info, SessionTokenV2>>,
}

#[derive(Accounts)]
pub struct Tick<'info> {
    #[account(mut, seeds = [DUEL_SEED, duel.creator.as_ref(), &duel.id.to_le_bytes()], bump = duel.bump)]
    pub duel: Account<'info, DuelMatch>,
    /// CHECK: instructions sysvar, read to verify the Hydra crank caller.
    #[account(address = Instructions::id())]
    pub instructions_sysvar: UncheckedAccount<'info>,
}

#[commit]
#[derive(Accounts)]
pub struct Finish<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(mut, seeds = [DUEL_SEED, duel.creator.as_ref(), &duel.id.to_le_bytes()], bump = duel.bump)]
    pub duel: Account<'info, DuelMatch>,
}

#[derive(Accounts)]
pub struct Settle<'info> {
    #[account(mut, seeds = [DUEL_SEED, duel.creator.as_ref(), &duel.id.to_le_bytes()], bump = duel.bump)]
    pub duel: Account<'info, DuelMatch>,
    #[account(mut, seeds = [PLAYER_SEED, duel.players[0].as_ref()], bump = player0.bump)]
    pub player0: Account<'info, Player>,
    #[account(mut, seeds = [PLAYER_SEED, duel.players[1].as_ref()], bump = player1.bump)]
    pub player1: Account<'info, Player>,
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
    #[msg("Only the configured admin may mirror Chart Pts")]
    NotAdmin,
    #[msg("Grant is zero or above the daily cap")]
    GrantTooLarge,
    #[msg("Stake must be 10, 25 or 50 Chart Pts")]
    BadStake,
    #[msg("Terrain does not fit the chart band")]
    BadTerrain,
    #[msg("Not enough Chart Pts")]
    NotEnoughPts,
    #[msg("The match is not in the right phase")]
    WrongStatus,
    #[msg("Not a player of this match")]
    NotAPlayer,
    #[msg("You cannot join your own duel")]
    SamePlayer,
    #[msg("Session key invalid or expired")]
    BadSession,
    #[msg("Input bits out of range")]
    BadInput,
    #[msg("Crank account or interval invalid")]
    BadCrank,
    #[msg("The match already has a crank")]
    CrankExists,
    #[msg("Match state exceeds the stored bounds")]
    StateTooLarge,
    #[msg("Arithmetic overflow")]
    Overflow,
    #[msg("Board app, day or batch invalid")]
    BadBoard,
    #[msg("The board of this day is closed")]
    BoardClosed,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_state_round_trips_a_whole_match() {
        let terrain: Vec<TerrainCandle> = (0..120).map(|i| TerrainCandle { top: 90 + (i % 30), bot: 100 + (i % 30), green: i % 3 != 0 }).collect();
        let mut s = duel_core::new_duel(42);
        let mut max_b = 0;
        let mut max_r = 0;
        while !s.over {
            let t = s.tick;
            let a = DuelInput::from_bits(if t % 120 < 60 { 1 | 4 } else { 2 | 4 } | if t % 97 == 0 { 8 } else { 0 } | if t % 53 == 0 { 16 } else { 0 });
            let b = DuelInput::from_bits(if t % 150 < 75 { 2 | 4 } else { 1 | 4 });
            s = duel_core::step(&s, &terrain, [a, b]);
            max_b = max_b.max(s.bullets.len());
            max_r = max_r.max(s.bears.len());
            assert_eq!(GameState::from_core(&s).to_core(), s, "tick {}", s.tick);
        }
        assert!(max_b <= MAX_BULLETS && max_r <= MAX_BEARS, "bullets {max_b} bears {max_r}");
    }

    /// Writes a busy mid-match duel account for the compute-unit probe (tools/cu-probe). Run with --ignored.
    #[test]
    #[ignore]
    fn dump_probe_account() {
        let terrain: Vec<[u8; 3]> = (0..120).map(|i| [90 + (i % 30) as u8, 100 + (i % 30) as u8, (i % 3 != 0) as u8]).collect();
        let core_t: Vec<TerrainCandle> = terrain.iter().map(|t| TerrainCandle { top: t[0] as i32, bot: t[1] as i32, green: t[2] == 1 }).collect();
        let mut s = duel_core::new_duel(7);
        let mut best = s.clone();
        while !s.over && s.tick < 1500 {
            let t = s.tick;
            let a = DuelInput::from_bits(if t % 120 < 60 { 1 | 4 } else { 2 | 4 });
            let b = DuelInput::from_bits(if t % 150 < 75 { 2 | 4 } else { 1 | 4 });
            s = duel_core::step(&s, &core_t, [a, b]);
            if !s.over && s.bullets.len() + s.bears.len() > best.bullets.len() + best.bears.len() {
                best = s.clone();
            }
        }
        let d = DuelMatch {
            id: 1,
            creator: Pubkey::new_unique(),
            players: [Pubkey::new_unique(), Pubkey::new_unique()],
            stake: 10,
            status: Status::Running as u8,
            crank: Pubkey::default(),
            start_slot: 0,
            terrain,
            inputs: [5, 6],
            game: GameState::from_core(&best),
            bump: 255,
        };
        let mut data = Vec::new();
        d.try_serialize(&mut data).unwrap();
        let bump_at = data.len() - 1;
        data.resize(8 + DuelMatch::INIT_SPACE, 0);
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/duel-probe.bin"), &data).unwrap();
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/duel-probe.json"), format!("{{\"creator\":\"{}\",\"bump_at\":{},\"bullets\":{},\"bears\":{}}}", d.creator, bump_at, best.bullets.len(), best.bears.len())).unwrap();
    }

    #[test]
    fn match_account_fits() {
        assert!(duel_core::SLOTS <= 220);
        assert!(8 + DuelMatch::INIT_SPACE < 10_240, "{}", DuelMatch::INIT_SPACE);
    }

    #[test]
    fn board_account_fits() {
        assert!(8 + DayBoard::INIT_SPACE < 10_240, "{}", DayBoard::INIT_SPACE);
    }

    #[test]
    fn chart_pts_stay_closed() {
        assert!(CHART_PTS_CLOSED);
        assert_eq!(DUEL_STAKES, [10, 25, 50]);
    }
}

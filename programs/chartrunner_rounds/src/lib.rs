//! chartrunner_rounds: SIM trading rounds with play money, calculated on a MagicBlock Ephemeral Rollup.
//!
//! Devnet only. Nothing here has a value: every seat starts with the same 10,000 play USDC, no token moves, there is no stake
//! and no payout. A program of its own, apart from chartrunner_arcade and its daily boards.
//!
//! ```text
//! Solana:  open_round -> join_round (each player's wallet names a play key) -> delegate_round
//! rollup:  start_clock, tick (a beat a second, anybody may send it), order (play key, no wallet popup)
//!          ... the first tick after the end settles ... release_round (commit and undelegate)
//! Solana:  the result stands; close_round gives the rent back a day later
//! rollup gone: rescue_round, and an hour later the rent is back with the host, without a result
//! ```
//!
//! What a beat and an order do is in table.rs, the rules of a trade in crates/battle-core.

use anchor_lang::prelude::*;
use anchor_lang::solana_program::instruction::{AccountMeta, Instruction};
use anchor_lang::solana_program::program::invoke_signed;
use anchor_lang::system_program::{transfer, Transfer};
use battle_core::{Marks, Order, Side};
use ephemeral_rollups_sdk::anchor::{commit, delegate, ephemeral};
use ephemeral_rollups_sdk::consts::{DELEGATION_PROGRAM_ID, EPHEMERAL_VAULT_ID};
use ephemeral_rollups_sdk::cpi::DelegateConfig;
use ephemeral_rollups_sdk::crank::hydra::{ephemeral as hydra, find_ephemeral_crank_pda};
use ephemeral_rollups_sdk::ephem::MagicIntentBundleBuilder;

pub mod table;
use table::{beat, decided, first_log, rules_of, seat_at, settle, Seat, FEEDS};

declare_id!("EJs3U3VfnUs1nYHGNeEVCx12jCCbryiF1wr9Rnag89qk");

pub const ROUND_SEED: &[u8] = b"round";
pub const MARKETS: usize = 8;
pub const MAX_SEATS: usize = 32;
pub const MIN_SECONDS: i64 = 120;
pub const MAX_SECONDS: i64 = 3_600;
/// A round can be announced at most this long ahead.
pub const MAX_WAIT_SECONDS: i64 = 86_400;
/// How long a result stays on Solana before the host may take the rent back.
pub const KEEP_SECONDS: i64 = 86_400;
/// So long after its end a round still on the rollup may be fetched without the rollup. The delegation program waits another hour.
pub const RESCUE_SECONDS: i64 = 3_600;

/// MagicBlock's pricing oracle (Pyth Lazer). Its accounts hold prices only on the rollup.
pub const ORACLE: Pubkey = pubkey!("PriCems5tHihc6UDXDjzjeawomAwBduWMGAi8ZUjppd");
const PRICE_AT: usize = 73;
const PUBLISHED_AT: usize = 93;
/// An older price is none.
pub const MAX_AGE_SECONDS: i64 = 2;

/// The scheduler of the rollup, which sends our ticks.
pub const HYDRA: Pubkey = pubkey!("eHyd5BU8QffvHi4GnXwxrK4WpS7pM2x9UGKHBWii7mf");
/// Who signs our events (Anchor's `event_cpi`).
const EVENT_AUTHORITY: Pubkey = EVENT_AUTHORITY_AND_BUMP.0;
const CLOCK_SEED: [u8; 32] = [0; 32];
/// 0.4 s on a rollup with 10 ms slots, 2 s on one with 50 ms. A tick too early does nothing.
const CLOCK_SLOTS: u64 = 40;
/// The most there is. A beat that wins the round for one seat and closes 32 x 8 positions takes about half of it.
const CLOCK_COMPUTE: u32 = 1_400_000;
/// What the round pays for its clock on the rollup, with room to spare. The rest comes back with the rent.
const CLOCK_LAMPORTS: u64 = 100_000;

#[ephemeral]
#[program]
pub mod chartrunner_rounds {
    use super::*;

    /// Solana: a new round. The host pays the rent and gets it back with `close_round`.
    pub fn open_round(ctx: Context<OpenRound>, id: u64, plan: Plan) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let r = &mut ctx.accounts.round;
        r.version = 1;
        r.bump = ctx.bumps.round;
        r.host = ctx.accounts.host.key();
        r.id = id;
        require!(plan.validator != Pubkey::default(), RoundError::BadPlan);
        r.validator = plan.validator;
        r.invite_only = plan.invite_only;
        r.mode = plan.mode;
        r.line_bps = plan.line_bps;
        r.max_leverage = plan.max_leverage;
        r.max_seats = plan.max_seats;
        r.starts_at = plan.starts_at;
        r.ends_at = plan.ends_at;
        require!((2..=MAX_SEATS as u8).contains(&plan.max_seats), RoundError::BadPlan);
        // The line means nothing when the clock decides, so it has to be 0 there.
        require!((plan.mode == Mode::OnTime) == (plan.line_bps == 0), RoundError::BadPlan);
        require!(rules_of(r).valid(), RoundError::BadPlan);
        require!(plan.starts_at > now && plan.starts_at - now <= MAX_WAIT_SECONDS, RoundError::BadPlan);
        require!(
            plan.ends_at.checked_sub(plan.starts_at).is_some_and(|s| (MIN_SECONDS..=MAX_SECONDS).contains(&s)),
            RoundError::BadPlan
        );
        transfer(
            CpiContext::new(
                ctx.accounts.system_program.key(),
                Transfer { from: ctx.accounts.host.to_account_info(), to: ctx.accounts.round.to_account_info() },
            ),
            CLOCK_LAMPORTS,
        )
    }

    /// Solana, before the start: the player's wallet takes a seat and names the key that may trade for it in this round.
    /// `plan` is what the player agreed to: a host can close an empty round and open it again under the same id.
    pub fn join_round(ctx: Context<JoinRound>, key: Pubkey, kind: u8, plan: Plan) -> Result<()> {
        let r = &mut ctx.accounts.round;
        require!(plan == r.plan(), RoundError::OtherPlan);
        require!(r.status == Status::Open && Clock::get()?.unix_timestamp < r.starts_at, RoundError::Started);
        require!(r.seats < r.max_seats, RoundError::Full);
        require!(kind <= 1 && key != Pubkey::default(), RoundError::BadPlan);
        if r.invite_only {
            require!(ctx.accounts.host.as_ref().is_some_and(|h| h.key() == r.host), RoundError::NotInvited);
        }
        let owner = ctx.accounts.player.key();
        let seat = r.seats;
        r.seats += 1;
        let rules = rules_of(r);
        let info = r.to_account_info();
        let mut data = info.try_borrow_mut_data()?;
        let seats = &mut data[Round::SEATS_AT..];
        require!(
            !seats.chunks_exact(Seat::LEN).take(seat as usize).any(|s| s[..32] == *owner.as_ref()),
            RoundError::AlreadySeated
        );
        Seat::new(owner, key, kind, &rules).write(seat_at(r, seats, seat)?);
        Ok(())
    }

    /// Solana: hand the round to the rollup named in it. The host any time, everybody else from the start on. No seat after this.
    pub fn delegate_round(ctx: Context<DelegateRound>, host: Pubkey, id: u64) -> Result<()> {
        let validator = {
            let info = &ctx.accounts.pda;
            let mut data = info.try_borrow_mut_data()?;
            let mut r = Round::try_deserialize(&mut &data[..])?;
            let now = Clock::get()?.unix_timestamp;
            require!(r.status == Status::Open && now < r.ends_at, RoundError::Started);
            require!(ctx.accounts.payer.key() == r.host || now >= r.starts_at, RoundError::TooEarly);
            require!(r.seats >= 2, RoundError::TooFew);
            r.status = Status::Live;
            r.last_at = r.starts_at;
            r.full_at = r.starts_at;
            r.log = first_log(&r, info.key, &data[Round::SEATS_AT..]);
            r.try_serialize(&mut &mut data[..])?;
            r.validator
        };
        ctx.accounts.delegate_pda(
            &ctx.accounts.payer,
            &[ROUND_SEED, host.as_ref(), &id.to_le_bytes()],
            DelegateConfig { validator: Some(validator), ..Default::default() },
        )?;
        Ok(())
    }

    /// Rollup, once: let the rollup's scheduler send the ticks. The round pays. Without it a round runs just the same as long as
    /// somebody sends ticks.
    pub fn start_clock(ctx: Context<StartClock>) -> Result<()> {
        let r = &ctx.accounts.round;
        require!(r.status == Status::Live, RoundError::NotLive);
        let clock = Clock::get()?;
        let left = r.ends_at.saturating_sub(clock.unix_timestamp).max(0) as u64 + 60;
        let mut accounts = vec![AccountMeta::new(r.key(), false), AccountMeta::new_readonly(EVENT_AUTHORITY, false), AccountMeta::new_readonly(ID, false)];
        accounts.extend(FEEDS.iter().map(|f| AccountMeta::new_readonly(f.0, false)));
        let tick = Instruction { program_id: ID, accounts, data: instruction::Tick::DISCRIMINATOR.to_vec() };
        // At 10 ms a slot. On a slower rollup the clock would outlive the round, and `release_round` stops it.
        let data = clock_data(&r.key(), clock.slot, left * 100 / CLOCK_SLOTS, &tick);
        let ix = Instruction {
            program_id: HYDRA,
            accounts: vec![
                AccountMeta::new(r.key(), true),
                AccountMeta::new(ctx.accounts.clock.key(), false),
                AccountMeta::new(EPHEMERAL_VAULT_ID, false),
                AccountMeta::new_readonly(ctx.accounts.magic_program.key(), false),
            ],
            data,
        };
        let infos = [
            r.to_account_info(),
            ctx.accounts.clock.to_account_info(),
            ctx.accounts.vault.to_account_info(),
            ctx.accounts.magic_program.to_account_info(),
        ];
        invoke_signed(&ix, &infos, &[&[ROUND_SEED, r.host.as_ref(), &r.id.to_le_bytes(), &[r.bump]]])?;
        Ok(())
    }

    /// Rollup, anybody: at most one beat a second, and the end once it is due. Does nothing when there is nothing to do, so that the
    /// scheduler never stumbles over it. Remaining accounts: the eight feeds in the order of `FEEDS`.
    pub fn tick<'info>(ctx: Context<'info, Tick<'info>>) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let r = &mut ctx.accounts.round;
        if r.status != Status::Live || now < r.starts_at || (now < r.ends_at && r.beats > 0 && now <= r.last_at) {
            return Ok(());
        }
        let info = r.to_account_info();
        let mut data = info.try_borrow_mut_data()?;
        let seats = &mut data[Round::SEATS_AT..];
        if now < r.ends_at {
            let marks = read_marks(ctx.remaining_accounts, now)?;
            beat(r, seats, now, &marks);
            emit_cpi!(Beat { round: info.key(), n: r.beats, at: now, marks: marks.map(|m| m.unwrap_or(0)) });
            if !decided(r, seats) {
                return Ok(());
            }
        }
        settle(r, seats)?;
        emit_cpi!(Ended { round: info.key(), at: r.ended_at, void: r.status == Status::Void, log: r.log });
        Ok(())
    }

    /// Rollup: a market order of one seat, signed by its play key or its wallet. It brings its own beat, so nobody trades at a
    /// price they already know to be old. A refused order leaves everything as it was, its beat too. If that beat decides the round,
    /// the round ends there and the order is not carried out: no `Ordered`. Remaining accounts as in `tick`.
    pub fn order<'info>(ctx: Context<'info, PlaceOrder<'info>>, seat: u8, market: u8, short: bool, qty: u64, leverage: u8, reduce_only: bool) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        let r = &mut ctx.accounts.round;
        require!(r.status == Status::Live && now >= r.starts_at && now < r.ends_at, RoundError::NotLive);
        let info = r.to_account_info();
        let mut data = info.try_borrow_mut_data()?;
        let seats = &mut data[Round::SEATS_AT..];
        {
            let s = seat_at(r, seats, seat)?;
            let signer = ctx.accounts.signer.key();
            require!(s[..32] == *signer.as_ref() || s[32..64] == *signer.as_ref(), RoundError::NotYourSeat);
        }
        // The rollup's clock never runs backwards; if it did, the log would.
        require!(now >= r.last_at, RoundError::NotLive);
        let marks = read_marks(ctx.remaining_accounts, now)?;
        beat(r, seats, now, &marks);
        emit_cpi!(Beat { round: info.key(), n: r.beats, at: now, marks: marks.map(|m| m.unwrap_or(0)) });
        if decided(r, seats) {
            settle(r, seats)?;
            emit_cpi!(Ended { round: info.key(), at: r.ended_at, void: false, log: r.log });
            return Ok(());
        }
        let side = if short { Side::Short } else { Side::Long };
        let o = Order { market: market as usize, side, qty, leverage, reduce_only };
        let fills = table::order(r, seats, seat, &o, &marks)?;
        emit_cpi!(Ordered { round: info.key(), beat: r.beats, seat, market, short, qty, leverage, reduce_only, price: fills[0].map_or(0, |f| f.price) });
        Ok(())
    }

    /// Rollup, anybody, after the end: stop the clock and write the result back to Solana.
    pub fn release_round(ctx: Context<ReleaseRound>) -> Result<()> {
        let r = &ctx.accounts.round;
        require!(matches!(r.status, Status::Ended | Status::Void), RoundError::NotOver);
        let (clock, vault) = (&ctx.accounts.clock, &ctx.accounts.vault);
        // Empty when nobody started it or it has run out.
        if !clock.data_is_empty() {
            let round = r.to_account_info();
            let magic = ctx.accounts.magic_program.to_account_info();
            let seeds: &[&[u8]] = &[ROUND_SEED, r.host.as_ref(), &r.id.to_le_bytes(), &[r.bump]];
            hydra::cancel(&round, clock, &round, vault, &magic, &[seeds])?;
        }
        MagicIntentBundleBuilder::new(
            ctx.accounts.payer.to_account_info(),
            ctx.accounts.magic_context.to_account_info(),
            ctx.accounts.magic_program.to_account_info(),
        )
        .commit_and_undelegate(&[ctx.accounts.round.to_account_info()])
        .build_and_invoke()?;
        Ok(())
    }

    /// Solana, long after the end, when the rollup hasn't given the round back. First with `back` false, signed by whoever paid for the
    /// delegation: the delegation program asks the rollup and waits an hour, in which a rollup that is alive writes the result
    /// back. Then with `back` true, by anybody: the account comes back empty, and its rent goes to the host. Remaining accounts: those of
    /// the delegation program's RequestUndelegation or UndelegateWithRollbackAfterTimeout, which checks them.
    pub fn rescue_round<'info>(ctx: Context<'info, RescueRound<'info>>, id: u64, back: bool) -> Result<()> {
        let pda = ctx.accounts.pda.to_account_info();
        let ends_at = Round::try_deserialize(&mut &pda.try_borrow_data()?[..])?.ends_at;
        require!(Clock::get()?.unix_timestamp >= ends_at.saturating_add(RESCUE_SECONDS), RoundError::NotOver);
        let metas = |a: &AccountInfo| AccountMeta { pubkey: *a.key, is_signer: a.is_signer || a.key == pda.key, is_writable: a.is_writable };
        let ix = Instruction {
            program_id: DELEGATION_PROGRAM_ID,
            accounts: ctx.remaining_accounts.iter().map(metas).collect(),
            data: (if back { DLP_ROLLBACK } else { DLP_REQUEST }).to_le_bytes().to_vec(),
        };
        invoke_signed(&ix, ctx.remaining_accounts, &[&[ROUND_SEED, ctx.accounts.host.key.as_ref(), &id.to_le_bytes(), &[ctx.bumps.pda]]])?;
        if back {
            require_keys_eq!(*pda.owner, ID, RoundError::NotOver);
            let rent = pda.lamports();
            pda.sub_lamports(rent)?;
            ctx.accounts.host.add_lamports(rent)?;
        }
        Ok(())
    }

    /// Solana, host: take the rent back, of a round that never began at once, of a played one a day after its end.
    pub fn close_round(ctx: Context<CloseRound>) -> Result<()> {
        let r = &ctx.accounts.round;
        let kept = Clock::get()?.unix_timestamp >= r.ends_at.saturating_add(KEEP_SECONDS);
        require!(matches!(r.status, Status::Open | Status::Void) || (r.status == Status::Ended && kept), RoundError::NotOver);
        Ok(())
    }
}

/// The prices of all markets, None where the feed is silent, stale or not on this chain. An account other than the feed is an
/// error, not a missing price: otherwise whoever sends a tick could blind the round.
fn read_marks(feeds: &[AccountInfo], now: i64) -> Result<Marks<MARKETS>> {
    require!(feeds.len() == MARKETS, RoundError::WrongFeed);
    let mut marks = [None; MARKETS];
    for ((info, (key, _)), mark) in feeds.iter().zip(&FEEDS).zip(&mut marks) {
        require_keys_eq!(*info.key, *key, RoundError::WrongFeed);
        if *info.owner == ORACLE {
            *mark = price_in(&info.try_borrow_data()?, now);
        }
    }
    Ok(marks)
}
pub fn price_in(data: &[u8], now: i64) -> Option<u64> {
    let at = |o: usize| data.get(o..o + 8).map(|b| i64::from_le_bytes(b.try_into().unwrap()));
    let (price, published) = (at(PRICE_AT)?, at(PUBLISHED_AT)?);
    let fresh = now.checked_sub(published)?.checked_abs()? <= MAX_AGE_SECONDS;
    u64::try_from(price).ok().filter(|&p| p > 0 && fresh)
}

pub fn find_clock(round: &Pubkey) -> Pubkey {
    Pubkey::new_from_array(find_ephemeral_crank_pda(&round.to_bytes(), &CLOCK_SEED).0.to_bytes())
}

/// Instructions of the delegation program: RequestUndelegation, UndelegateWithRollbackAfterTimeout.
const DLP_REQUEST: u64 = 26;
const DLP_ROLLBACK: u64 = 27;

/// Hydra's `Create`, written by hand from its documented layout: the SDK doesn't pass on the types of its builder.
fn clock_data(round: &Pubkey, slot: u64, times: u64, tick: &Instruction) -> Vec<u8> {
    let mut d = vec![0u8];
    d.extend(CLOCK_SEED);
    // The round itself may stop it.
    d.extend(round.to_bytes());
    for x in [slot, CLOCK_SLOTS, times, 0] {
        d.extend(x.to_le_bytes());
    }
    d.extend(CLOCK_COMPUTE.to_le_bytes());
    d.push(tick.accounts.len() as u8);
    d.extend((tick.data.len() as u16).to_le_bytes());
    d.extend(tick.program_id.to_bytes());
    for m in &tick.accounts {
        d.push(if m.is_writable { 2 } else { 0 });
        d.extend(m.pubkey.to_bytes());
    }
    d.extend(&tick.data);
    d
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq, InitSpace)]
pub enum Mode {
    OnTime,
    ProfitRace,
    LastManStanding,
}
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, Default, PartialEq, Eq, InitSpace)]
pub enum Status {
    /// Seats are given out, on Solana.
    #[default]
    Open,
    /// On the rollup.
    Live,
    Ended,
    /// Over without a single beat: no result.
    Void,
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub mode: Mode,
    /// ProfitRace: the gain that wins. LastManStanding: the loss that knocks out. OnTime: 0.
    pub line_bps: u16,
    pub max_leverage: u8,
    pub max_seats: u8,
    /// Every seat needs the host's signature too.
    pub invite_only: bool,
    pub starts_at: i64,
    pub ends_at: i64,
    /// The rollup that will calculate the round. Stands from the beginning, because whoever runs it could write what they like.
    pub validator: Pubkey,
}

/// The head of a round. The seats (`table::Seat`) follow it in the same account.
#[account]
#[derive(InitSpace)]
pub struct Round {
    pub version: u8,
    pub bump: u8,
    pub host: Pubkey,
    pub id: u64,
    pub validator: Pubkey,
    pub invite_only: bool,
    pub mode: Mode,
    pub line_bps: u16,
    pub max_leverage: u8,
    pub max_seats: u8,
    pub seats: u8,
    pub status: Status,
    pub starts_at: i64,
    pub ends_at: i64,
    pub ended_at: i64,
    pub last_at: i64,
    /// The last beat with a price for every market, and the longest wait between two of those. The app rates a round only up to 3 s.
    pub full_at: i64,
    pub max_gap: u32,
    pub beats: u32,
    /// The last price seen of each market, 0 before the first.
    pub known: [u64; MARKETS],
    /// The fingerprint of the whole round so far (table::first_log).
    pub log: [u8; 32],
}
impl Round {
    pub const SEATS_AT: usize = 8 + Round::INIT_SPACE;
    pub const fn space(max_seats: u8) -> usize {
        Self::SEATS_AT + max_seats as usize * Seat::LEN
    }
    pub fn plan(&self) -> Plan {
        let Round { mode, line_bps, max_leverage, max_seats, invite_only, starts_at, ends_at, validator, .. } = *self;
        Plan { mode, line_bps, max_leverage, max_seats, invite_only, starts_at, ends_at, validator }
    }
}

#[derive(Accounts)]
#[instruction(id: u64, plan: Plan)]
pub struct OpenRound<'info> {
    #[account(mut)]
    pub host: Signer<'info>,
    #[account(init, payer = host, space = Round::space(plan.max_seats), seeds = [ROUND_SEED, host.key().as_ref(), &id.to_le_bytes()], bump)]
    pub round: Account<'info, Round>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct JoinRound<'info> {
    pub player: Signer<'info>,
    #[account(mut)]
    pub round: Account<'info, Round>,
    /// Needed when the round is by invitation only.
    pub host: Option<Signer<'info>>,
}

#[delegate]
#[derive(Accounts)]
#[instruction(host: Pubkey, id: u64)]
pub struct DelegateRound<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    /// CHECK: the round of (host, id), ours by address and owner; read by hand before the delegation.
    #[account(mut, del, seeds = [ROUND_SEED, host.as_ref(), &id.to_le_bytes()], bump, owner = ID)]
    pub pda: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct StartClock<'info> {
    #[account(mut)]
    pub round: Account<'info, Round>,
    /// CHECK: the scheduler makes it at this address and checks it.
    #[account(mut, address = find_clock(&round.key()) @ RoundError::BadClock)]
    pub clock: UncheckedAccount<'info>,
    /// CHECK: by address.
    #[account(mut, address = EPHEMERAL_VAULT_ID)]
    pub vault: UncheckedAccount<'info>,
    pub magic_program: Program<'info, MagicProgram>,
    /// CHECK: by address.
    #[account(address = HYDRA)]
    pub hydra: UncheckedAccount<'info>,
}

#[event_cpi]
#[derive(Accounts)]
pub struct Tick<'info> {
    #[account(mut)]
    pub round: Account<'info, Round>,
}

#[event_cpi]
#[derive(Accounts)]
pub struct PlaceOrder<'info> {
    pub signer: Signer<'info>,
    #[account(mut)]
    pub round: Account<'info, Round>,
}

#[commit]
#[derive(Accounts)]
pub struct ReleaseRound<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(mut)]
    pub round: Account<'info, Round>,
    /// CHECK: by address. Writable only when there is a clock to stop: the rollup lets nobody write to an account that isn't there.
    #[account(address = find_clock(&round.key()) @ RoundError::BadClock)]
    pub clock: UncheckedAccount<'info>,
    /// CHECK: by address.
    #[account(mut, address = EPHEMERAL_VAULT_ID)]
    pub vault: UncheckedAccount<'info>,
    /// CHECK: by address.
    #[account(address = HYDRA)]
    pub hydra: UncheckedAccount<'info>,
}

#[derive(Accounts)]
#[instruction(id: u64)]
pub struct RescueRound<'info> {
    /// CHECK: gets the rent; the round's address is made from it.
    #[account(mut)]
    pub host: UncheckedAccount<'info>,
    /// CHECK: the round of (host, id) by address, in the hands of the delegation program.
    #[account(mut, seeds = [ROUND_SEED, host.key().as_ref(), &id.to_le_bytes()], bump, owner = DELEGATION_PROGRAM_ID)]
    pub pda: UncheckedAccount<'info>,
    /// CHECK: by address.
    #[account(address = DELEGATION_PROGRAM_ID)]
    pub delegation_program: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct CloseRound<'info> {
    #[account(mut, address = round.host @ RoundError::NotInvited)]
    pub host: Signer<'info>,
    #[account(mut, close = host)]
    pub round: Account<'info, Round>,
}

/// One entry of the log. All of them, in order, lead to the round's fingerprint and result. They go out as inner instructions, not
/// as log lines: a log is cut off at 10,000 bytes, and anybody could fill it in front of somebody else's beat.
#[event]
pub struct Beat {
    pub round: Pubkey,
    pub n: u32,
    pub at: i64,
    /// 0: no price.
    pub marks: [u64; MARKETS],
}
#[event]
pub struct Ordered {
    pub round: Pubkey,
    /// The beat it was carried out at.
    pub beat: u32,
    pub seat: u8,
    pub market: u8,
    pub short: bool,
    pub qty: u64,
    pub leverage: u8,
    pub reduce_only: bool,
    pub price: u64,
}
#[event]
pub struct Ended {
    pub round: Pubkey,
    pub at: i64,
    pub void: bool,
    pub log: [u8; 32],
}

#[error_code]
pub enum RoundError {
    #[msg("These settings don't make a round")]
    BadPlan,
    #[msg("The round has other rules than the ones agreed to")]
    OtherPlan,
    #[msg("The round has already started")]
    Started,
    #[msg("All seats are taken")]
    Full,
    #[msg("This wallet already has a seat")]
    AlreadySeated,
    #[msg("Only the host may do this or let somebody in")]
    NotInvited,
    #[msg("Only the host may start the round early")]
    TooEarly,
    #[msg("A round needs at least two seats")]
    TooFew,
    #[msg("The round isn't running")]
    NotLive,
    #[msg("The round isn't over")]
    NotOver,
    #[msg("There is no such seat")]
    NoSuchSeat,
    #[msg("This key may not trade for this seat")]
    NotYourSeat,
    #[msg("The eight price feeds are needed, in order")]
    WrongFeed,
    #[msg("This is not the round's clock")]
    BadClock,
    #[msg("This seat is out or finished")]
    NotPlaying,
    #[msg("This isn't an order")]
    BadOrder,
    #[msg("No fresh price for this market")]
    NoPrice,
    #[msg("This leverage isn't allowed here")]
    Leverage,
    #[msg("There is no position to reduce")]
    NothingToReduce,
    #[msg("This order is too small")]
    TooSmall,
    #[msg("Not enough free balance")]
    Balance,
    #[msg("This seat has used up its orders")]
    TooManyOrders,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_round_can_be_delegated() {
        // One instruction can create at most 10,240 bytes, and delegating makes a copy of the account.
        assert!(Round::space(MAX_SEATS as u8) <= 10_240, "{}", Round::space(MAX_SEATS as u8));
    }

    #[test]
    fn a_real_feed_is_read() {
        // BTC as it stood on MagicBlock's devnet rollup on 24 December 2026: the price at 73, the time in seconds at 93.
        let hex = "eaa10e24acef0fe800000000000000000000000000000000000000000000000000000000000000000159642ec3906a38d1267d4aafac36a5e2a47e6d38ed7e5b5843dd287e5e21ab657f65350475040000000000000000000008000000e3322d6b00000000e3322d6b0000000000000000000000000000000000000000c9d0535400000000e4c78ea8a2010000000000";
        let d: Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
        assert_eq!(price_in(&d, 1_798_124_259), Some(u64::from_le_bytes(d[73..81].try_into().unwrap())));
        assert_eq!(price_in(&d, 1_798_124_259 + 3), None);
    }

    #[test]
    fn a_price_is_fresh_or_none() {
        let mut d = [0u8; 144];
        let mut put = |price: i64, at: i64, now: i64| {
            d[73..81].copy_from_slice(&price.to_le_bytes());
            d[93..101].copy_from_slice(&at.to_le_bytes());
            price_in(&d, now)
        };
        assert_eq!(put(5, 100, 102), Some(5));
        assert_eq!(put(5, 100, 98), Some(5));
        assert_eq!(put(5, 100, 103), None);
        assert_eq!(put(5, 100, 97), None);
        assert_eq!(put(0, 100, 100), None);
        assert_eq!(put(-5, 100, 100), None);
        assert_eq!(put(5, i64::MIN, i64::MAX), None);
        assert_eq!(price_in(&d[..100], 100), None);
    }
}

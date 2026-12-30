//! V10 histories, what `run`, `save` and `create` make: a directory holding a
//! commit journal and the pages of its checkpoints. V9 bundles, made when asked
//! for by name, are handled by [`crate::bundles`].

use std::fs;
use std::num::{NonZeroU64, NonZeroUsize};
use std::path::{Path, PathBuf};

use causafera_core::EventAddressV1;
use causafera_runtime::{
    AncestryStop, AuditTap, ChildStop, DEFAULT_CHECKPOINT_INTERVAL, Durability, DurableSession,
    EventLookup, QueryBudget, Runtime, RuntimeConfig, UpgradeProof, Witness, upgrade_bundle_to_v10,
};
use clap::{Args, Subcommand, ValueEnum};

use crate::CliError;
use crate::bundles::DurabilityArg;

mod evidence;

#[derive(Clone, Copy, ValueEnum)]
pub enum HistoryFormat {
    V10,
}

/// Which kind of history `run` and `save` make.
#[derive(Clone, Copy, Default, ValueEnum)]
pub enum FormatArg {
    /// The continuation runtime. The default.
    #[default]
    V10,
    /// The legacy runtime and its bundle, for comparison with older runs.
    V9,
}

#[derive(Args)]
pub struct CreateArgs {
    /// The format of the new history; only V10 is offered.
    #[arg(long, value_enum)]
    history_format: HistoryFormat,
    /// A directory that does not exist yet or is empty.
    #[arg(long)]
    path: PathBuf,
    #[arg(long, default_value_t = 0)]
    seed: u64,
    #[arg(long, default_value_t = 100)]
    ticks: u64,
    #[arg(long, default_value_t = DEFAULT_CHECKPOINT_INTERVAL)]
    checkpoint_interval: u64,
    #[arg(long, value_enum, default_value_t = DurabilityArg::Group)]
    durability: DurabilityArg,
}

#[derive(Args)]
pub struct UpgradeArgs {
    /// The V9 bundle directory to go on from.
    #[arg(long)]
    source: PathBuf,
    /// A directory that does not exist yet or is empty.
    #[arg(long)]
    path: PathBuf,
    #[arg(long, default_value_t = DEFAULT_CHECKPOINT_INTERVAL)]
    checkpoint_interval: u64,
}

#[derive(Subcommand)]
pub enum HistoryQuery {
    /// List the events of one committed tick.
    Tick {
        #[arg(long)]
        path: PathBuf,
        #[arg(long)]
        tick: u64,
        #[arg(long, default_value = "20")]
        limit: NonZeroUsize,
        /// Continue after this event of the tick, as `next` of the last page.
        #[arg(long, value_parser = parse_address)]
        after: Option<EventAddressV1>,
    },
    /// Show what one committed tick moved and refused, and the balances.
    Evidence {
        #[arg(long)]
        path: PathBuf,
        #[arg(long)]
        tick: u64,
        /// Claims printed of each kind.
        #[arg(long, default_value = "20")]
        limit: NonZeroUsize,
    },
    /// Show one event with its causes and effects.
    Event {
        #[command(flatten)]
        event: EventArgs,
    },
    /// Show the events that caused one event.
    Parents {
        #[command(flatten)]
        event: EventArgs,
        #[command(flatten)]
        budget: BudgetArgs,
    },
    /// Follow one event's causes back as far as the budget reaches.
    Ancestry {
        #[command(flatten)]
        event: EventArgs,
        #[command(flatten)]
        budget: BudgetArgs,
    },
    /// Search for the events one event caused.
    Children {
        #[command(flatten)]
        event: EventArgs,
        #[command(flatten)]
        budget: BudgetArgs,
    },
}

#[derive(Args)]
pub struct EventArgs {
    #[arg(long)]
    path: PathBuf,
    /// tick.producer.operation.subject.ordinal.substage, as `history tick` prints it.
    #[arg(long, value_parser = parse_address)]
    event: EventAddressV1,
}

#[derive(Args)]
pub struct BudgetArgs {
    /// Ticks whose events may be rebuilt.
    #[arg(long, default_value = "64")]
    max_ticks: NonZeroU64,
    /// Events that may be returned.
    #[arg(long, default_value = "100")]
    limit: NonZeroUsize,
}

impl BudgetArgs {
    fn budget(&self) -> QueryBudget {
        QueryBudget {
            ticks: self.max_ticks,
            results: self.limit,
        }
    }
}

#[derive(Subcommand)]
pub enum ArchiveCommand {
    /// Check the commit chain and every checkpoint page.
    Verify {
        /// Required: no cheaper verification is offered.
        #[arg(long, required = true)]
        full: bool,
        #[arg(long)]
        path: PathBuf,
    },
}

/// A new V10 history at `path`, which must be empty or not exist.
fn start(path: &Path, seed: u64, checkpoint_interval: u64) -> Result<DurableSession, CliError> {
    let occupied = match fs::read_dir(path) {
        Ok(mut entries) => entries.next().is_some(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => {
            return Err(CliError::NotADirectory {
                path: path.display().to_string(),
            });
        }
        Err(error) => return Err(error.into()),
    };
    if occupied {
        return Err(CliError::DirectoryNotEmpty {
            path: path.display().to_string(),
        });
    }
    Ok(DurableSession::create(
        path,
        RuntimeConfig::new(seed),
        checkpoint_interval,
    )?)
}

pub fn create(args: &CreateArgs) -> Result<(), CliError> {
    let HistoryFormat::V10 = args.history_format;
    let mut session = start(&args.path, args.seed, args.checkpoint_interval)?;
    advance(&mut session, args.ticks, args.durability)?;
    println!(
        "history_status=created format=v10 path={} tick={} continuation={} physical={}",
        args.path.display(),
        session.current_time().raw(),
        hex(&session.continuation_root()?),
        hex(&session.physical_roots()?.root),
    );
    Ok(())
}

/// `run`: the world of `seed` advanced `ticks`, kept at `history` if named.
pub fn run(
    seed: u64,
    ticks: u64,
    history: Option<&Path>,
    durability: DurabilityArg,
) -> Result<(), CliError> {
    let (counts, continuation, physical) = if let Some(path) = history {
        let mut session = start(path, seed, DEFAULT_CHECKPOINT_INTERVAL)?;
        advance(&mut session, ticks, durability)?;
        (
            session.observer_scoped_summary()?.summary,
            session.continuation_root()?,
            session.physical_roots()?.root,
        )
    } else {
        let mut runtime = Runtime::new_continuation(RuntimeConfig::new(seed), AuditTap::None)?;
        for _ in 0..ticks {
            runtime.advance_tick()?;
        }
        (
            runtime.observer_scoped_summary()?.summary,
            runtime.continuation_root()?,
            runtime.physical_roots()?.root,
        )
    };
    println!("simulation_status=ok strict_mode=true format=v10");
    println!(
        "ticks={} physical_events={} mana_changes={} resolution_transitions={}",
        counts.time.raw(),
        counts.physical_events,
        counts.mana_cell_changes,
        counts.resolution_transitions,
    );
    println!(
        "mana_total={} mana_maximum={} resolution_relevance={} resolution_level={} continuation={} physical={}",
        counts.mana_total,
        counts.mana_maximum,
        counts.resolution_relevance,
        counts.resolution_level,
        hex(&continuation),
        hex(&physical),
    );
    match history {
        Some(path) => println!("history_status=retained path={}", path.display()),
        None => println!("history_status=temporary"),
    }
    Ok(())
}

/// `save`: a run that is kept. `ticks` may be zero, which saves tick zero.
pub fn save(seed: u64, ticks: u64, path: &Path, durability: DurabilityArg) -> Result<(), CliError> {
    let mut session = start(path, seed, DEFAULT_CHECKPOINT_INTERVAL)?;
    advance(&mut session, ticks, durability)?;
    println!(
        "snapshot_status=ok format=v10 path={} ticks={} continuation={} physical={}",
        path.display(),
        session.current_time().raw(),
        hex(&session.continuation_root()?),
        hex(&session.physical_roots()?.root),
    );
    Ok(())
}

pub fn upgrade(args: &UpgradeArgs) -> Result<(), CliError> {
    let proof = upgrade_bundle_to_v10(&args.source, &args.path, args.checkpoint_interval)?;
    println!(
        "upgrade_status=upgraded format=v10 path={} {}",
        args.path.display(),
        proof_text(&proof),
    );
    Ok(())
}

pub fn upgrade_proof(path: &Path) -> Result<(), CliError> {
    match UpgradeProof::read(path)? {
        Some(proof) => println!("upgraded=true {}", proof_text(&proof)),
        None => println!("upgraded=false"),
    }
    Ok(())
}

fn proof_text(proof: &UpgradeProof) -> String {
    format!(
        "fork_tick={} legacy_references={} source_digest={} first_commit={}",
        proof.fork_tick,
        proof.legacy_references,
        hex(&proof.source_digest),
        hex(&proof.first_commit_root),
    )
}

pub fn open(path: &Path) -> Result<(), CliError> {
    let session = DurableSession::open(path)?;
    let read = session.open_report();
    println!(
        "open_status=ok tick={} checkpoint_tick={} replayed_ticks={} pages_read={} bytes_read={} continuation={} physical={}",
        session.current_time().raw(),
        read.map_or(0, |report| report.checkpoint_tick),
        read.map_or(0, |report| report.replayed_ticks),
        read.map_or(0, |report| report.pages_read),
        read.map_or(0, |report| report.bytes_read),
        hex(&session.continuation_root()?),
        hex(&session.physical_roots()?.root),
    );
    Ok(())
}

pub fn resume(path: &Path, ticks: u64) -> Result<(), CliError> {
    let mut session = DurableSession::open(path)?;
    advance(&mut session, ticks, DurabilityArg::Group)?;
    println!(
        "resume_status=ok format=v10 tick={} continuation={} physical={}",
        session.current_time().raw(),
        hex(&session.continuation_root()?),
        hex(&session.physical_roots()?.root),
    );
    Ok(())
}

/// Runs `ticks` and saves, so that the next open replays nothing.
fn advance(
    session: &mut DurableSession,
    ticks: u64,
    durability: DurabilityArg,
) -> Result<(), CliError> {
    session.set_durability(match durability {
        DurabilityArg::Group => Durability::Group,
        DurabilityArg::EveryTick => Durability::EveryTick,
    })?;
    for _ in 0..ticks {
        session.advance_tick()?;
    }
    session.save()?;
    Ok(())
}

pub fn query(query: &HistoryQuery) -> Result<(), CliError> {
    match query {
        HistoryQuery::Tick {
            path,
            tick,
            limit,
            after,
        } => {
            let session = DurableSession::open(path)?;
            let page = session
                .witness_page(*tick, *after, *limit, &mut || false)?
                .ok_or(CliError::QueryCancelled)?;
            for witness in &page.witnesses {
                println!("{}", summary(witness));
            }
            println!(
                "tick={tick} events={} shown={} next={} commit={}",
                page.total,
                page.witnesses.len(),
                page.next.map_or_else(|| "none".to_owned(), address_text),
                hex(&page.commit_root),
            );
        }
        HistoryQuery::Evidence { path, tick, limit } => {
            let session = DurableSession::open(path)?;
            let answer = session
                .evidence(*tick, &mut || false)?
                .ok_or(CliError::QueryCancelled)?;
            evidence::print(&answer, limit.get());
        }
        HistoryQuery::Event { event } => {
            let session = DurableSession::open(&event.path)?;
            match session.event(event.event, &mut || false)? {
                EventLookup::Found {
                    witness,
                    commit_root,
                } => {
                    println!(
                        "status=found {} commit={}",
                        summary(&witness),
                        hex(&commit_root)
                    );
                    for cause in &witness.causes {
                        println!("cause={}", address_text(*cause));
                    }
                    for effect in &witness.effects {
                        println!(
                            "effect target={:?} before={} after={}",
                            effect.target(),
                            hex(&effect.before().bytes()),
                            hex(&effect.after().bytes()),
                        );
                    }
                }
                EventLookup::Genesis => println!("status=genesis"),
                EventLookup::Legacy { trace, tick } => {
                    println!("status=legacy trace={trace} tick={tick}");
                }
                EventLookup::Absent => println!("status=absent"),
                EventLookup::Cancelled => return Err(CliError::QueryCancelled),
            }
        }
        HistoryQuery::Parents { event, budget } => {
            let session = DurableSession::open(&event.path)?;
            let parents = session
                .parents(event.event, budget.budget(), &mut || false)?
                .ok_or(CliError::QueryCancelled)?;
            println!("child {}", summary(&parents.event));
            for witness in &parents.resolved {
                println!("{}", summary(witness));
            }
            for cause in &parents.genesis {
                println!("genesis_cause={}", address_text(*cause));
            }
            for cause in &parents.legacy {
                println!("legacy_cause={}", address_text(*cause));
            }
            for cause in &parents.unresolved {
                println!("unresolved_cause={}", address_text(*cause));
            }
            println!(
                "causes={} resolved={} genesis={} legacy={} unresolved={}",
                parents.event.causes.len(),
                parents.resolved.len(),
                parents.genesis.len(),
                parents.legacy.len(),
                parents.unresolved.len(),
            );
        }
        HistoryQuery::Ancestry { event, budget } => {
            let session = DurableSession::open(&event.path)?;
            let page = session.ancestry(event.event, budget.budget(), &mut || false)?;
            for witness in &page.events {
                println!("{}", summary(witness));
            }
            for cause in &page.genesis {
                println!("genesis_cause={}", address_text(*cause));
            }
            for cause in &page.legacy {
                println!("legacy_cause={}", address_text(*cause));
            }
            for cause in &page.unreachable {
                println!("unreachable_cause={}", address_text(*cause));
            }
            println!(
                "events={} genesis={} legacy={} unreachable={} complete={}",
                page.events.len(),
                page.genesis.len(),
                page.legacy.len(),
                page.unreachable.len(),
                page.stop == AncestryStop::Complete,
            );
        }
        HistoryQuery::Children { event, budget } => {
            let session = DurableSession::open(&event.path)?;
            let page = session.children(event.event, budget.budget(), &mut || false)?;
            for witness in &page.children {
                println!("{}", summary(witness));
            }
            println!(
                "children={} searched_through={} head={} complete={}",
                page.children.len(),
                page.searched_through,
                page.through,
                page.stop == ChildStop::Complete,
            );
        }
    }
    Ok(())
}

pub fn archive(command: &ArchiveCommand) -> Result<(), CliError> {
    let ArchiveCommand::Verify { full: _, path } = command;
    let session = DurableSession::open(path)?;
    let report = session.scrub(&mut || false)?;
    println!(
        "archive_status={} commits={} checkpoints={} pages={} bytes={}",
        if report.completed {
            "verified"
        } else {
            "partial"
        },
        report.commits,
        report.checkpoints,
        report.pages_verified,
        report.bytes_verified,
    );
    Ok(())
}

fn summary(witness: &Witness) -> String {
    format!(
        "event={} phase={:?} kind={} causes={} effects={}",
        address_text(witness.address),
        witness.phase,
        witness.kind.raw(),
        witness.causes.len(),
        witness.effects.len(),
    )
}

fn address_text(address: EventAddressV1) -> String {
    format!(
        "{}.{}.{}.{}.{}.{}",
        address.completed_tick,
        address.stable_producer_id,
        address.operation_schema_id,
        address.stable_subject_id,
        address.operation_ordinal,
        address.substage,
    )
}

fn parse_address(text: &str) -> Result<EventAddressV1, String> {
    fn parsed(text: &str) -> Option<EventAddressV1> {
        let mut parts = text.split('.');
        let address = EventAddressV1 {
            completed_tick: parts.next()?.parse().ok()?,
            stable_producer_id: parts.next()?.parse().ok()?,
            operation_schema_id: parts.next()?.parse().ok()?,
            stable_subject_id: parts.next()?.parse().ok()?,
            operation_ordinal: parts.next()?.parse().ok()?,
            substage: parts.next()?.parse().ok()?,
        };
        parts.next().is_none().then_some(address)
    }
    parsed(text).ok_or_else(|| {
        "an event address is tick.producer.operation.subject.ordinal.substage".to_owned()
    })
}

fn hex(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

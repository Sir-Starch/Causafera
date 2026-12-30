//! Does opening a saved V10 world cost more when its history is longer? (Plan
//! P11's startup-age gate.)
//!
//! `open_age <empty directory> <opens per age> <age>...`
//!
//! One wet nine-chunk world is run to each age in turn and saved there; a copy
//! of its directory is kept. Then every copy is opened that many times, the
//! ages taken in turn so that drift in the machine falls on all of them. One
//! JSON object for each age.
//!
//! Then each copy answers for the tick 63 past its last checkpoint but one,
//! the farthest from a checkpoint its history offers: the first witness page,
//! which replays, and the pages after it, which the session's cache holds. The
//! longest time between two askings of `cancel` bounds how long a cancellation
//! can wait.

use std::{error::Error, fs, num::NonZeroUsize, path::Path, time::Instant};

use causafera_runtime::{ActiveChunkShape, DurableSession, hydrology_benchmark_config};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The interval `create` uses.
const CHECKPOINT_INTERVAL: u64 = 64;

const PAGE: NonZeroUsize = NonZeroUsize::new(100).unwrap();

fn copy(from: &Path, to: &Path) -> Result<u64> {
    fs::create_dir_all(to)?;
    let mut bytes = 0;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        bytes += if entry.metadata()?.is_dir() {
            copy(&entry.path(), &target)?
        } else {
            fs::copy(entry.path(), &target)?
        };
    }
    Ok(bytes)
}

fn milliseconds(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

/// The query figures of a world of `age` ticks, as JSON members.
fn query(session: &DurableSession, age: u64) -> Result<String> {
    let tick = (age / CHECKPOINT_INTERVAL).max(1) * CHECKPOINT_INTERVAL - 1;
    let mut asked = Instant::now();
    let mut longest = 0.0_f64;
    let mut cancel = || {
        longest = longest.max(milliseconds(asked));
        asked = Instant::now();
        false
    };
    let started = Instant::now();
    let first = session
        .witness_page(tick, None, PAGE, &mut cancel)?
        .ok_or("cancelled")?;
    let first_ms = milliseconds(started);
    let mut next = first.next;
    let mut cached = Vec::new();
    while let Some(after) = next.filter(|_| cached.len() < 100) {
        let started = Instant::now();
        let page = session
            .witness_page(tick, Some(after), PAGE, &mut || false)?
            .ok_or("cancelled")?;
        cached.push(milliseconds(started));
        next = page.next;
    }
    cached.sort_by(f64::total_cmp);
    let p95 = cached
        .get((cached.len() * 95).div_ceil(100).saturating_sub(1))
        .copied()
        .ok_or("the tick has one page")?;
    Ok(format!(
        "\"query_tick\":{tick},\"witnesses\":{},\"first_page_ms\":{first_ms:.0},\
         \"replayed_for_it\":{},\"longest_between_cancel_checks_ms\":{longest:.0},\
         \"cached_pages\":{},\"cached_page_p95_ms\":{p95:.2}",
        first.total,
        first.replayed_ticks,
        cached.len(),
    ))
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [directory, opens, ages @ ..] = args.as_slice() else {
        return Err("usage: open_age <directory> <opens> <age>...".into());
    };
    let directory = Path::new(directory);
    let opens: usize = opens.parse()?;
    let ages = ages
        .iter()
        .map(|age| age.parse::<u64>())
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if opens == 0 || ages.is_empty() || !ages.is_sorted() {
        return Err("opens and ascending ages are needed".into());
    }

    let config = hydrology_benchmark_config(1, ActiveChunkShape::Area, true, true);
    let mut session = DurableSession::create(&directory.join("live"), config, CHECKPOINT_INTERVAL)?;
    let mut reached = 0;
    let mut kept = Vec::new();
    for &age in &ages {
        while reached < age {
            session.advance_tick()?;
            reached += 1;
        }
        session.save()?;
        let at = directory.join(format!("age-{age}"));
        let bytes = copy(&directory.join("live"), &at)?;
        kept.push((age, at, bytes, session.continuation_root()?));
    }
    drop(session);

    let mut queries = Vec::new();
    for (age, at, _, _) in &kept {
        queries.push(query(&DurableSession::open(at)?, *age)?);
    }

    let mut times = vec![Vec::new(); kept.len()];
    let mut reads = vec![(0, 0, 0); kept.len()];
    for _ in 0..opens {
        for (index, (_, at, _, root)) in kept.iter().enumerate() {
            let started = Instant::now();
            let session = DurableSession::open(at)?;
            times[index].push(started.elapsed().as_secs_f64() * 1e3);
            if session.continuation_root()? != *root {
                return Err("the opened world is another state".into());
            }
            let report = session.open_report().ok_or("no open report")?;
            reads[index] = (report.replayed_ticks, report.pages_read, report.bytes_read);
        }
    }
    for ((((age, _, archive, _), times), (replayed, pages, bytes)), query) in
        kept.iter().zip(&mut times).zip(&reads).zip(&queries)
    {
        times.sort_by(f64::total_cmp);
        println!(
            "{{\"age\":{age},\"opens\":{opens},\"median_ms\":{:.1},\"p95_ms\":{:.1},\
             \"replayed_ticks\":{replayed},\"pages_read\":{pages},\"page_bytes_read\":{bytes},\
             \"archive_bytes\":{archive},{query}}}",
            times[times.len() / 2],
            times[(times.len() * 95).div_ceil(100) - 1],
        );
    }
    Ok(())
}

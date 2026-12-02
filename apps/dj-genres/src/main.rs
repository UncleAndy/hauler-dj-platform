//! Reprocess the styles of a collection that is already built (plan «разбор жанров по словарю», stage 6).
//!
//! The tag in the file stays exactly as it is: this only reads it, splits it by the dictionary, writes the
//! list into the track's `.djmeta` and then rebuilds the index from the records. The index is a cache over
//! the records, so a style nobody carries any more disappears from the style table together with its links —
//! the dictionary itself is never written there.
//!
//! Nothing is decoded: a record is a JSON file with a tag string in it, and the whole pass is file work.
//! A record that already carries the list the dictionary gives is not written at all, so a second run does
//! nothing — that is what makes it safe to run on a collection somebody is working on.

use std::collections::BTreeMap;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use dj_library::genres::{self, UNKNOWN_STYLE, is_known};
use dj_library::meta::FileTags;
use dj_library::sidecar;

const USAGE: &str = "\
dj-genres — reprocess the styles of a collection that is already built

Usage:
  dj-genres --roots <folder> [--roots <folder> ...] [--dry-run] [--workers N]
            [--report FILE] [--database library.db]

  --roots     collection roots; default: the root in the layout
  --dry-run   print what would change and write nothing
  --workers   how many records are read at once; default: processors minus two
  --report    write the report to this file as well
  --database  the index file; default: the one the application uses

The audio files are not touched: only the `.djmeta` record beside a track is rewritten, and the index is
rebuilt from the records afterwards. Exit codes: 0 done, 1 failed, 2 wrong usage.
";

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.iter().any(|arg| arg == "--help" || arg == "-h") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let options = match Options::parse(&argv) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("dj-genres: {message}");
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&options) {
        Ok(report) => {
            print!("{report}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("dj-genres: {message}");
            ExitCode::from(1)
        }
    }
}

/// Everything the command line said.
struct Options {
    roots: Vec<PathBuf>,
    dry_run: bool,
    workers: usize,
    report: Option<PathBuf>,
    database: Option<PathBuf>,
}

impl Options {
    fn parse(argv: &[String]) -> Result<Self, String> {
        let mut roots = Vec::new();
        let mut dry_run = false;
        let mut workers = workers_default();
        let mut report = None;
        let mut database = None;
        let mut at = 0;
        while at < argv.len() {
            let flag = argv[at].clone();
            at += 1;
            match flag.as_str() {
                "--roots" | "--root" => {
                    let value = value_at(argv, &mut at, &flag)?;
                    for part in value.split([',', ' ']) {
                        if !part.trim().is_empty() {
                            roots.push(PathBuf::from(part.trim()));
                        }
                    }
                }
                "--dry-run" => dry_run = true,
                "--workers" => {
                    workers = value_at(argv, &mut at, &flag)?
                        .parse::<usize>()
                        .map_err(|_| "--workers needs a number".to_owned())?
                        .max(1);
                }
                "--report" => report = Some(PathBuf::from(value_at(argv, &mut at, &flag)?)),
                "--database" => database = Some(PathBuf::from(value_at(argv, &mut at, &flag)?)),
                other => return Err(format!("unknown argument: {other}")),
            }
        }
        if roots.is_empty() {
            let root = dj_paths::collection_root()
                .ok_or_else(|| "no collection root: pass --roots <folder>".to_owned())?;
            roots.push(root);
        }
        Ok(Self {
            roots,
            dry_run,
            workers,
            report,
            database,
        })
    }
}

/// The value that belongs to a flag, and a step past it.
fn value_at(argv: &[String], at: &mut usize, flag: &str) -> Result<String, String> {
    let value = argv
        .get(*at)
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value"))?;
    *at += 1;
    Ok(value)
}

/// How many records one thread takes at a time: processors minus two, the same rule the rescan uses.
fn workers_default() -> usize {
    std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1)
        .saturating_sub(2)
        .max(1)
}

/// A line that rewrites itself on a terminal and falls back to plain lines in a log.
///
/// A pass over a real collection is minutes of file work with nothing to show: without a moving line there
/// is no telling a working run from a hung one. The text goes to stderr, so the report on stdout stays
/// exactly what it was.
struct Line {
    interactive: bool,
    drawn: bool,
    last: std::time::Instant,
    started: std::time::Instant,
}

impl Line {
    fn new() -> Self {
        Self {
            interactive: std::io::stderr().is_terminal(),
            drawn: false,
            last: std::time::Instant::now(),
            started: std::time::Instant::now(),
        }
    }

    /// Draw, unless the last draw was a moment ago: a line per record would cost more than the record.
    /// `force` is the percent tick — the pass says something at least a hundred times, however fast it is.
    fn draw(&mut self, text: &str, force: bool) {
        // A log is not a terminal: percent ticks would be a hundred lines nobody asked for, so there the
        // throttle is time only and a long run still says something every few seconds.
        let force = force && self.interactive;
        let every = if self.interactive {
            std::time::Duration::from_millis(100)
        } else {
            std::time::Duration::from_secs(5)
        };
        if !force && self.drawn && self.last.elapsed() < every {
            return;
        }
        self.last = std::time::Instant::now();
        self.drawn = true;
        let seconds = self.started.elapsed().as_secs();
        if self.interactive {
            eprint!("\r  {text}, {seconds} s\u{1b}[K");
        } else {
            eprintln!("  {text}, {seconds} s");
        }
        let _ = std::io::stderr().flush();
    }

    /// Close the line so the next output starts on a fresh row.
    fn finish(&mut self) {
        if self.interactive && self.drawn {
            eprintln!();
        }
    }
}

/// What one record turned out to be.
struct Outcome {
    before: Vec<String>,
    after: Vec<String>,
    changed: bool,
    raw: String,
}

/// The whole run's numbers.
#[derive(Default)]
struct Stats {
    records: usize,
    changed: usize,
    unreadable: usize,
    styles_before: BTreeMap<String, usize>,
    styles_after: BTreeMap<String, usize>,
    unknown: BTreeMap<String, usize>,
    /// `before → after`, the same text twice counted once: the report has to say what it would do.
    transitions: BTreeMap<String, usize>,
    /// The raw tags that left a track without a style: either the tag says nothing, or it is a stop word.
    without_style_tags: BTreeMap<String, usize>,
    without_style: usize,
}

fn run(options: &Options) -> Result<String, String> {
    let records = dj_library::index::records_under(&options.roots);
    if records.is_empty() {
        let roots = options
            .roots
            .iter()
            .map(|root| root.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        return Ok(format!("dj-genres: no records under {roots}\n"));
    }
    eprintln!(
        "dj-genres: {} records under {}",
        records.len(),
        options
            .roots
            .iter()
            .map(|root| root.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let stats = Mutex::new(Stats::default());
    let line = Mutex::new(Line::new());
    let cursor = AtomicUsize::new(0);
    let workers = options.workers.min(records.len()).max(1);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = cursor.fetch_add(1, Ordering::Relaxed);
                    let Some(record) = records.get(index) else {
                        break;
                    };
                    let outcome = reprocess(record, options.dry_run);
                    let mut stats = stats.lock().unwrap_or_else(|error| error.into_inner());
                    stats.records += 1;
                    match outcome {
                        Ok(outcome) => {
                            if outcome.changed {
                                stats.changed += 1;
                                let from = if outcome.before.is_empty() {
                                    "(empty)".to_owned()
                                } else {
                                    format!("[{}]", outcome.before.join(", "))
                                };
                                let to = format!("[{}]", outcome.after.join(", "));
                                *stats
                                    .transitions
                                    .entry(format!("{from} → {to}"))
                                    .or_default() += 1;
                            }
                            if outcome.after.iter().any(|name| name == UNKNOWN_STYLE) {
                                stats.without_style += 1;
                                let tag = outcome.raw.trim();
                                let key = if tag.is_empty() {
                                    "(no tag)".to_owned()
                                } else {
                                    tag.to_owned()
                                };
                                *stats.without_style_tags.entry(key).or_default() += 1;
                            }
                            for name in &outcome.before {
                                *stats.styles_before.entry(name.clone()).or_default() += 1;
                            }
                            for name in &outcome.after {
                                *stats.styles_after.entry(name.clone()).or_default() += 1;
                                if !is_known(name) && name != UNKNOWN_STYLE {
                                    *stats.unknown.entry(name.clone()).or_default() += 1;
                                }
                            }
                        }
                        Err(error) => {
                            stats.unreadable += 1;
                            eprintln!("dj-genres: {}: {error}", record.display());
                        }
                    }
                    let step = (records.len() / 100).max(1);
                    let mut line = line.lock().unwrap_or_else(|error| error.into_inner());
                    line.draw(
                        &format!(
                            "{} records of {}, {} changed",
                            stats.records,
                            records.len(),
                            stats.changed
                        ),
                        stats.records.is_multiple_of(step),
                    );
                }
            });
        }
    });
    let stats = stats
        .into_inner()
        .unwrap_or_else(|error| error.into_inner());
    let mut line = line.into_inner().unwrap_or_else(|error| error.into_inner());

    let mut report = String::new();
    report.push_str(&format!(
        "dj-genres: {} records, {} {}, {} already right{}{}\n",
        stats.records,
        stats.changed,
        if options.dry_run {
            "would change"
        } else {
            "changed"
        },
        stats.records - stats.changed - stats.unreadable,
        if options.dry_run {
            " (dry run, nothing written)"
        } else {
            ""
        },
        if stats.unreadable > 0 {
            format!(", {} unreadable", stats.unreadable)
        } else {
            String::new()
        },
    ));
    report.push_str(&format!(
        "  styles: {} before, {} after\n",
        stats.styles_before.len(),
        stats.styles_after.len()
    ));
    report.push_str(&format!(
        "  tracks without a style ({UNKNOWN_STYLE}): {}\n",
        stats.without_style
    ));
    push_top(&mut report, "  top styles", &stats.styles_after, 20);
    push_top(&mut report, "  what changed", &stats.transitions, 12);
    push_top(
        &mut report,
        "  tags that left no style",
        &stats.without_style_tags,
        10,
    );
    push_top(
        &mut report,
        "  names the dictionary does not know",
        &stats.unknown,
        20,
    );

    if options.dry_run {
        report.push_str("  index: not rebuilt (dry run)\n");
    } else {
        let mut index = open_index(options.database.as_deref())?;
        // A rebuild starts from nothing and fills itself from the records under the roots it was given.
        // Name one root of two and the other root's tracks are simply gone from the list — so the count
        // is taken before and after, and a drop is said out loud.
        let had = index
            .count()
            .map_err(|error| format!("the index: {error}"))?;
        let rebuild = index
            .rebuild_from_with(&options.roots, &mut |state| {
                let step = (state.total / 100).max(1);
                line.draw(
                    &format!("index: {} records of {}", state.done, state.total),
                    state.done.is_multiple_of(step),
                );
            })
            .map_err(|error| format!("the index was not rebuilt: {error}"))?;
        line.finish();
        report.push_str(&format!(
            "  index: {} tracks, {} genre links, {} records skipped\n",
            rebuild.tracks, rebuild.genres, rebuild.skipped
        ));
        let now = index
            .count()
            .map_err(|error| format!("the index: {error}"))?;
        if now < had {
            report.push_str(&format!(
                "  warning: the index held {} tracks and now holds {} — does --roots name every root?\n",
                had, now
            ));
        }
    }

    if let Some(path) = &options.report {
        std::fs::write(path, &report).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    Ok(report)
}

/// The index the application reads, or the one this run was pointed at.
fn open_index(database: Option<&Path>) -> Result<dj_library::Index, String> {
    match database {
        Some(path) => {
            dj_library::Index::open(path).map_err(|error| format!("{}: {error}", path.display()))
        }
        None => dj_library::Index::open_default().map_err(|error| format!("the index: {error}")),
    }
}

/// The biggest counts first, with the name sorting the ties so a report is the same on every run.
fn push_top(report: &mut String, title: &str, counts: &BTreeMap<String, usize>, limit: usize) {
    if counts.is_empty() {
        return;
    }
    let mut pairs: Vec<(&String, &usize)> = counts.iter().collect();
    pairs.sort_by(|left, right| right.1.cmp(left.1).then(left.0.cmp(right.0)));
    let listed = pairs
        .iter()
        .take(limit)
        .map(|(name, count)| format!("{name} {count}"))
        .collect::<Vec<_>>()
        .join(", ");
    report.push_str(&format!("{title}: {listed}\n"));
}

/// Read one record, split its tag again, and write the record back when the list changed.
fn reprocess(record: &Path, dry_run: bool) -> Result<Outcome, String> {
    let mut meta = sidecar::read(record).map_err(|error| error.to_string())?;
    let existing = meta.tags.clone();
    let track = track_of(record);
    // The record is the source of truth, but only the raw tag can be split again: a list of styles cannot
    // be turned back into the tag it came from. A record written before the field existed falls back on the
    // file itself, and only then on the list it carries.
    let raw = existing
        .as_ref()
        .and_then(|tags| tags.genre_raw.clone())
        .or_else(|| {
            track
                .as_deref()
                .and_then(|path| dj_library::tags::read(path).ok())
                .map(|tags| tags.genre)
        })
        .or_else(|| existing.as_ref().map(|tags| tags.genres.join(", ")))
        .unwrap_or_default();
    let after: Vec<String> = genres::split(&raw)
        .into_iter()
        .map(|genre| genre.name)
        .collect();
    let before = existing
        .as_ref()
        .map(|tags| tags.genres.clone())
        .unwrap_or_default();
    let changed = before != after;
    if changed && !dry_run {
        meta.tags = Some(FileTags {
            artist: existing
                .as_ref()
                .map(|tags| tags.artist.clone())
                .unwrap_or_default(),
            album: existing
                .as_ref()
                .map(|tags| tags.album.clone())
                .unwrap_or_default(),
            title: existing
                .as_ref()
                .map(|tags| tags.title.clone())
                .unwrap_or_default(),
            genres: after.clone(),
            genre_raw: FileTags::genre_raw_from(&raw),
        });
        meta.bump(now_ms());
        sidecar::write(record, &meta).map_err(|error| error.to_string())?;
    }
    Ok(Outcome {
        before,
        after,
        changed,
        raw,
    })
}

/// The audio file a record belongs to: `<folder>/.djmeta/<name>.json` → `<folder>/<name>`.
fn track_of(record: &Path) -> Option<PathBuf> {
    let folder = record.parent()?.parent()?;
    let name = record.file_name()?.to_str()?.strip_suffix(".json")?;
    Some(folder.join(name))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}

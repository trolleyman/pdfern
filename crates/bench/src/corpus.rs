//! `corpus`: robustness and correctness over a directory of PDFs.

use crate::engine::Engine;
use crate::image::{Grey, Image};
use crate::run::{self, Class, Outcome};
use crate::{Result, parse};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const PAGES: usize = 3;
const WORST: usize = 40;
const LISTED: usize = 40;

// Hayro and poppler agree when they differ by at most this much...
const AGREE: f64 = 2.0;
// ...and by at most this share of what is on the page, which matters for nearly empty pages.
const AGREE_SHARE: f64 = 0.5;
/// Differences below this are noise.
const NOISE: f64 = 0.1;

/// Page 1 next to the references. All differences are mean absolute grey differences, 0 to 255.
/// `None` where an image is missing or the sizes differ.
struct Comparison {
    ours: Option<(usize, usize)>,
    hayro: Option<(usize, usize)>,
    poppler: Option<(usize, usize)>,
    same_size_hayro: Option<bool>,
    same_size_poppler: Option<bool>,
    diff_hayro: Option<f64>,
    diff_poppler: Option<f64>,
    diff_references: Option<f64>,
    ink_ours: Option<f64>,
    /// The smaller ink of the two references.
    ink_references: Option<f64>,
}

impl Comparison {
    fn new(ours: Option<&Image>, hayro: Option<&Image>, poppler: Option<&Image>) -> Comparison {
        let size = |image: Option<&Image>| image.map(|i| (i.width, i.height));
        let same = |a: Option<&Image>, b: Option<&Image>| Some(a?.same_size(b?));
        let [grey_ours, grey_hayro, grey_poppler] =
            [ours, hayro, poppler].map(|image| image.map(Grey::new));
        let diff = |same: Option<bool>, a: &Option<Grey>, b: &Option<Grey>| {
            if same? { Some(a.as_ref()?.difference(b.as_ref()?)) } else { None }
        };
        let (same_size_hayro, same_size_poppler) = (same(ours, hayro), same(ours, poppler));
        let ink = |grey: &Option<Grey>| grey.as_ref().map(Grey::ink);
        Comparison {
            ours: size(ours),
            hayro: size(hayro),
            poppler: size(poppler),
            same_size_hayro,
            same_size_poppler,
            diff_hayro: diff(same_size_hayro, &grey_ours, &grey_hayro),
            diff_poppler: diff(same_size_poppler, &grey_ours, &grey_poppler),
            diff_references: diff(same(hayro, poppler), &grey_hayro, &grey_poppler),
            ink_ours: ink(&grey_ours),
            ink_references: ink(&grey_hayro).zip(ink(&grey_poppler)).map(|(a, b)| a.min(b)),
        }
    }

    fn references_agree(&self) -> bool {
        self.diff_references.zip(self.ink_references).is_some_and(|(diff, ink)| {
            diff <= AGREE && (diff <= NOISE || diff <= AGREE_SHARE * ink)
        })
    }

    /// The distance to the nearer reference.
    fn score(&self) -> Option<f64> {
        Some(self.diff_hayro?.min(self.diff_poppler?))
    }

    /// The references agree and we are further from both than they are from each other.
    fn is_outlier(&self) -> bool {
        self.references_agree()
            && self.score() > Some(NOISE)
            && self.score() > self.diff_references
    }

    /// The references agree on the size of the page and we differ from both.
    fn wrong_size(&self) -> bool {
        self.diff_references.is_some()
            && self.same_size_hayro == Some(false)
            && self.same_size_poppler == Some(false)
    }

    fn is_blank(&self) -> bool {
        self.references_agree()
            && self.ink_ours.is_some_and(|ink| ink < 0.001)
            && self.ink_references.is_some_and(|ink| ink > NOISE)
    }
}

struct Report {
    name: String,
    outcome: Outcome,
    hayro_error: Option<String>,
    poppler_error: Option<String>,
    comparison: Comparison,
}

impl Report {
    /// A file that neither reference can render either is not our bug, unless we misbehave on it.
    fn class(&self) -> &'static str {
        if self.outcome.class == Class::Error && self.references_failed() {
            "error (references too)"
        } else {
            self.outcome.class.name()
        }
    }

    fn references_failed(&self) -> bool {
        self.comparison.hayro.is_none() && self.comparison.poppler.is_none()
    }
}

pub fn run(dir: &str, options: &[&str]) -> Result<()> {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    // Each job can use 2GB.
    let mut jobs = (cores / 2).clamp(1, 12);
    let mut json = None;
    let mut engine = Engine::Ours;
    for option in options.chunks(2) {
        match option {
            ["--jobs", n] => jobs = parse::<usize>(n, "job count")?.max(1),
            ["--json", path] => json = Some(*path),
            ["--engine", name] => engine = Engine::parse(name)?,
            _ => return Err(format!("bad option: {}", option.join(" "))),
        }
    }
    let root = std::fs::canonicalize(dir).map_err(|e| format!("{dir}: {e}"))?;
    let mut files = vec![];
    find_pdfs(&root, &mut files)?;
    files.sort();
    if files.is_empty() {
        return Err(format!("no PDFs under {dir}"));
    }

    let next = AtomicUsize::new(0);
    let reports = Mutex::new(vec![]);
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..jobs)
            .map(|_| {
                scope.spawn(|| -> Result<()> {
                    while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let report = check(engine, &root, file)?;
                        let mut reports = reports.lock().unwrap();
                        reports.push(report);
                        if reports.len() % 100 == 0 {
                            eprintln!("{}/{}", reports.len(), files.len());
                        }
                    }
                    Ok(())
                })
            })
            .collect();
        workers.into_iter().try_for_each(|worker| worker.join().unwrap())
    })?;
    let mut reports = reports.into_inner().unwrap();
    reports.sort_by(|a, b| a.name.cmp(&b.name));

    print_summary(&reports);
    if let Some(path) = json {
        std::fs::write(path, to_json(&reports)).map_err(|e| format!("{path}: {e}"))?;
    }
    Ok(())
}

fn find_pdfs(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    let fail = |e: std::io::Error| format!("{}: {e}", dir.display());
    for entry in std::fs::read_dir(dir).map_err(fail)? {
        let entry = entry.map_err(fail)?;
        // Symbolic links are neither a directory nor a file here, so they are skipped.
        let kind = entry.file_type().map_err(fail)?;
        let path = entry.path();
        if kind.is_dir() {
            find_pdfs(&path, files)?;
        } else if kind.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
            files.push(path);
        }
    }
    Ok(())
}

fn check(engine: Engine, root: &Path, file: &Path) -> Result<Report> {
    let outcome = run::render(engine, file, 0, PAGES, 1.0)?;
    let hayro = run::render(Engine::Hayro, file, 0, 1, 1.0)?;
    let poppler = run::poppler(file, 0, 1.0);
    let comparison =
        Comparison::new(outcome.image.as_ref(), hayro.image.as_ref(), poppler.as_ref().ok());
    Ok(Report {
        name: file.strip_prefix(root).unwrap_or(file).display().to_string(),
        // Drop the pixels: thousands of pages would not fit in memory.
        outcome: Outcome { image: None, ..outcome },
        hayro_error: hayro
            .image
            .is_none()
            .then(|| format!("{}: {}", hayro.class.name(), hayro.message)),
        poppler_error: poppler.err(),
        comparison,
    })
}

fn print_summary(reports: &[Report]) {
    let mut classes: BTreeMap<&str, Vec<&Report>> = BTreeMap::new();
    for report in reports {
        classes.entry(report.class()).or_default().push(report);
    }
    println!("{} files", reports.len());
    for (class, members) in &classes {
        let hopeless = members.iter().filter(|r| r.references_failed()).count();
        println!("{:>6}  {class}  ({hopeless} that no reference renders)", members.len());
    }
    for (class, members) in &classes {
        if *class == "ok" {
            continue;
        }
        println!("\n{class}:");
        for report in members.iter().take(LISTED) {
            println!("  {}: {}", report.name, report.outcome.message);
        }
        print_rest(members.len(), LISTED);
    }

    let count = |test: fn(&Comparison) -> bool| reports.iter().filter(|r| test(&r.comparison)).count();
    println!("\npage 1 against the references:");
    println!("{:>6}  compared with both", count(|c| c.score().is_some() && c.diff_references.is_some()));
    println!("{:>6}  where hayro and poppler agree", count(Comparison::references_agree));
    println!("{:>6}  of those where we are the outlier", count(Comparison::is_outlier));
    println!("{:>6}  of those where we differ by more than {AGREE}", {
        count(|c| c.is_outlier() && c.score() > Some(AGREE))
    });

    list(reports, "wrong page size", Comparison::wrong_size, |c| {
        let size = |size: Option<(usize, usize)>| size.map_or("-".into(), |(w, h)| format!("{w}x{h}"));
        format!("ours {} hayro {} poppler {}", size(c.ours), size(c.hayro), size(c.poppler))
    });
    list(reports, "blank page where the references have content", Comparison::is_blank, |c| {
        format!("reference ink {:.2}", c.ink_references.unwrap_or(0.0))
    });

    let mut worst: Vec<&Report> = reports.iter().filter(|r| r.comparison.is_outlier()).collect();
    worst.sort_by(|a, b| b.comparison.score().partial_cmp(&a.comparison.score()).unwrap());
    println!("\n{WORST} worst mismatches where the references agree:");
    println!("  {:>7} {:>7} {:>7}  file", "hayro", "poppler", "refs");
    for report in worst.iter().take(WORST) {
        let c = &report.comparison;
        let [a, b, refs] = [c.diff_hayro, c.diff_poppler, c.diff_references].map(|d| d.unwrap_or(0.0));
        println!("  {a:>7.2} {b:>7.2} {refs:>7.2}  {}", report.name);
    }

    let mut slowest: Vec<(f64, &str)> = reports
        .iter()
        .filter_map(|r| Some((r.outcome.page_ms.iter().copied().max_by(f64::total_cmp)?, &*r.name)))
        .collect();
    slowest.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("\nslowest pages, ms (other jobs were running):");
    for (ms, name) in slowest.iter().take(10) {
        println!("  {ms:>8.1}  {name}");
    }

    let warnings = count_warnings(reports);
    println!("\nwarnings (files, times, text):");
    for (text, files, times) in warnings.iter().take(LISTED * 2) {
        println!("  {files:>5} {times:>6}  {text}");
    }
    print_rest(warnings.len(), LISTED * 2);
}

fn list(
    reports: &[Report],
    title: &str,
    test: fn(&Comparison) -> bool,
    describe: impl Fn(&Comparison) -> String,
) {
    let found: Vec<&Report> = reports.iter().filter(|r| test(&r.comparison)).collect();
    println!("\n{title}: {}", found.len());
    for report in found.iter().take(LISTED) {
        println!("  {}: {}", report.name, describe(&report.comparison));
    }
    print_rest(found.len(), LISTED);
}

fn print_rest(total: usize, shown: usize) {
    if total > shown {
        println!("  ... and {} more", total - shown);
    }
}

/// Text, number of files and number of occurrences, most files first.
fn count_warnings(reports: &[Report]) -> Vec<(&str, usize, usize)> {
    let mut counts: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for report in reports {
        let mut warnings: Vec<&str> = report.outcome.warnings.iter().map(String::as_str).collect();
        for warning in &warnings {
            counts.entry(warning).or_default().1 += 1;
        }
        warnings.sort_unstable();
        warnings.dedup();
        for warning in warnings {
            counts.entry(warning).or_default().0 += 1;
        }
    }
    let mut counts: Vec<_> = counts.into_iter().map(|(text, (files, times))| (text, files, times)).collect();
    counts.sort_by_key(|&(_, files, times)| std::cmp::Reverse((files, times)));
    counts
}

fn to_json(reports: &[Report]) -> String {
    let text = |value: Option<&str>| value.map_or("null".into(), json_string);
    let number = |value: Option<f64>| value.map_or("null".into(), |v| format!("{v:.4}"));
    let flag = |value: Option<bool>| value.map_or("null".into(), |v| v.to_string());
    let size = |size: Option<(usize, usize)>| size.map_or("null".into(), |(w, h)| format!("[{w},{h}]"));
    let mut out = String::from("{\"files\":[");
    for (i, report) in reports.iter().enumerate() {
        let (outcome, c) = (&report.outcome, &report.comparison);
        let fields = [
            ("file", json_string(&report.name)),
            ("class", json_string(report.class())),
            ("message", json_string(&outcome.message)),
            ("page_count", outcome.page_count.map_or("null".into(), |n| n.to_string())),
            ("open_ms", number(outcome.open_ms)),
            ("page_ms", join(outcome.page_ms.iter().map(|ms| format!("{ms:.3}")))),
            ("warnings", join(outcome.warnings.iter().map(|w| json_string(w)))),
            ("hayro_error", text(report.hayro_error.as_deref())),
            ("poppler_error", text(report.poppler_error.as_deref())),
            ("size", size(c.ours)),
            ("size_hayro", size(c.hayro)),
            ("size_poppler", size(c.poppler)),
            ("same_size_hayro", flag(c.same_size_hayro)),
            ("same_size_poppler", flag(c.same_size_poppler)),
            ("diff_hayro", number(c.diff_hayro)),
            ("diff_poppler", number(c.diff_poppler)),
            ("diff_references", number(c.diff_references)),
            ("ink", number(c.ink_ours)),
            ("ink_references", number(c.ink_references)),
            ("references_agree", c.references_agree().to_string()),
            ("outlier", c.is_outlier().to_string()),
        ];
        let fields: Vec<String> = fields.iter().map(|(key, value)| format!("\"{key}\":{value}")).collect();
        let _ = write!(out, "{}\n{{{}}}", if i > 0 { "," } else { "" }, fields.join(","));
    }
    out.push_str("\n],\"warnings\":[");
    let warnings = count_warnings(reports).into_iter().map(|(warning, files, times)| {
        format!("\n{{\"text\":{},\"files\":{files},\"times\":{times}}}", json_string(warning))
    });
    out.push_str(&warnings.collect::<Vec<_>>().join(","));
    out.push_str("\n]}\n");
    out
}

fn join(items: impl Iterator<Item = String>) -> String {
    format!("[{}]", items.collect::<Vec<_>>().join(","))
}

fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

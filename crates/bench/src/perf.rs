//! `perf`: timings and peak memory, one process per engine.

use crate::Result;
use crate::engine::Engine;
use crate::run::{self, Class};

const MAX_PAGES: usize = 200;

pub fn run(file: &str, scale: f32) -> Result<()> {
    let path = std::fs::canonicalize(file).map_err(|e| format!("{file}: {e}"))?;
    println!("{file} at scale {scale}, up to {MAX_PAGES} pages, times in ms");
    println!(
        "{:<8}{:>8}{:>9}{:>10}{:>10}{:>10}{:>10}{:>10}{:>11}",
        "engine", "pages", "sampled", "open", "first", "median", "p95", "max", "peak RSS"
    );
    let mut failed = false;
    for engine in [Engine::Ours, Engine::Hayro] {
        let outcome = run::perf(engine, &path, scale, MAX_PAGES)?;
        let mut times = outcome.page_ms.clone();
        times.sort_by(f64::total_cmp);
        let time = |ms: Option<f64>| ms.map_or("-".into(), |ms| format!("{ms:.2}"));
        println!(
            "{:<8}{:>8}{:>9}{:>10}{:>10}{:>10}{:>10}{:>10}{:>11}",
            engine.name(),
            outcome.page_count.map_or("-".into(), |n| n.to_string()),
            times.len(),
            time(outcome.open_ms),
            time(outcome.page_ms.first().copied()),
            time(percentile(&times, 50)),
            time(percentile(&times, 95)),
            time(times.last().copied()),
            outcome.rss_kb.map_or("-".into(), |kb| format!("{:.1} MB", kb as f64 / 1024.0)),
        );
        if outcome.class != Class::Ok {
            println!("  {}: {}", outcome.class.name(), outcome.message);
            failed |= engine == Engine::Ours;
        }
    }
    if failed { Err("our renderer did not finish cleanly".into()) } else { Ok(()) }
}

/// Nearest-rank percentile of sorted values.
fn percentile(sorted: &[f64], percent: usize) -> Option<f64> {
    let rank = (sorted.len() * percent).div_ceil(100);
    sorted.get(rank.saturating_sub(1)).copied()
}

#[cfg(test)]
mod tests {
    use super::percentile;

    #[test]
    fn percentiles_use_the_nearest_rank() {
        let values: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(percentile(&values, 50), Some(50.0));
        assert_eq!(percentile(&values, 95), Some(95.0));
        assert_eq!(percentile(&[7.0], 95), Some(7.0));
        assert_eq!(percentile(&[], 50), None);
    }
}

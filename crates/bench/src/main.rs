//! Test and benchmark harness for pdfrond-pdf. See `USAGE`.

mod corpus;
mod engine;
mod generate;
mod image;
mod perf;
mod png;
mod run;

use std::process::ExitCode;

const USAGE: &str = "\
usage: pdfrond-bench <command>

  gen <pages> <out.pdf>
      Write a synthetic text and vector PDF with varied page sizes.
  perf <file.pdf> [scale]
      Time ours and hayro over up to 200 evenly spaced pages, each in its own process.
  corpus <dir> [--jobs N] [--json out.json] [--engine ours|hayro]
      Render the first 3 pages of every PDF under <dir> with 20s and 2GB limits, and compare
      page 1 with hayro and poppler. `--engine hayro` puts hayro in our place, which checks the
      harness itself.
  png <file.pdf> <page> <scale> <out.png>
      Render one page (1 is the first) side by side: ours | hayro | poppler.
";

pub type Result<T> = std::result::Result<T, String>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["gen", pages, out] => parse(pages, "page count").and_then(|n| generate::run(n, out)),
        ["perf", file] => perf::run(file, 1.0),
        ["perf", file, scale] => parse_scale(scale).and_then(|s| perf::run(file, s)),
        ["corpus", dir, options @ ..] => corpus::run(dir, options),
        ["png", file, page, scale, out] => parse(page, "page")
            .and_then(|page| parse_scale(scale).and_then(|scale| png::run(file, page, scale, out))),
        // Internal: what the child processes run.
        [engine::RENDER, rest @ ..] => engine::render_child(rest),
        [engine::PERF, rest @ ..] => engine::perf_child(rest),
        _ => {
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn parse<T: std::str::FromStr>(text: &str, what: &str) -> Result<T> {
    text.parse().map_err(|_| format!("bad {what}: {text}"))
}

fn parse_scale(text: &str) -> Result<f32> {
    let scale: f32 = parse(text, "scale")?;
    if scale.is_finite() && scale > 0.0 { Ok(scale) } else { Err(format!("bad scale: {text}")) }
}

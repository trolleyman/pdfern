//! Running renderers in child processes with time and memory limits.

use crate::Result;
use crate::engine::{Engine, PERF, RENDER};
use crate::image::Image;
use std::fs::File;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub const TIMEOUT: Duration = Duration::from_secs(20);
const MEMORY_LIMIT: u64 = 2 << 30;
const PERF_TIMEOUT: Duration = Duration::from_secs(1800);

/// A private directory that is removed when dropped.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Result<TempDir> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("pdfrond-bench-{}-{id}", std::process::id()));
        std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(TempDir(dir))
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Class {
    Ok,
    /// The library returned an error.
    Error,
    Panic,
    Timeout,
    Oom,
    /// Killed by a signal, which includes stack overflow.
    Crash,
}

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Class::Ok => "ok",
            Class::Error => "error",
            Class::Panic => "panic",
            Class::Timeout => "timeout",
            Class::Oom => "oom",
            Class::Crash => "crash",
        }
    }
}

/// What a child reported before it finished or died.
pub struct Outcome {
    pub class: Class,
    /// Why, when `class` is not `Ok`.
    pub message: String,
    pub open_ms: Option<f64>,
    pub page_count: Option<usize>,
    pub page_ms: Vec<f64>,
    pub warnings: Vec<String>,
    pub rss_kb: Option<u64>,
    /// The saved page, if there was one.
    pub image: Option<Image>,
}

/// Render up to `limit` pages from `first` (an index) under the time and memory limits.
pub fn render(engine: Engine, file: &Path, first: usize, limit: usize, scale: f32) -> Result<Outcome> {
    let dir = TempDir::new()?;
    let out = dir.path("page.ppm");
    let mut command = limited(&std::env::current_exe().map_err(|e| e.to_string())?);
    command.args([RENDER, engine.name()]).arg(file);
    command.args([first.to_string(), limit.to_string(), scale.to_string()]).arg(&out);
    let mut outcome = finish(spawn(command, &dir, TIMEOUT)?);
    outcome.image = Image::read_ppm(&out);
    Ok(outcome)
}

pub fn perf(engine: Engine, file: &Path, scale: f32, max_pages: usize) -> Result<Outcome> {
    let dir = TempDir::new()?;
    let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    command.args([PERF, engine.name()]).arg(file);
    command.args([scale.to_string(), max_pages.to_string()]);
    Ok(finish(spawn(command, &dir, PERF_TIMEOUT)?))
}

/// Render one page (an index) with poppler. `Err` says why there is no image.
pub fn poppler(file: &Path, page: usize, scale: f32) -> Result<Image> {
    let dir = TempDir::new()?;
    let page = (page + 1).to_string();
    let mut command = limited(Path::new("pdftoppm"));
    // pdftoppm uses the media box unless told otherwise.
    command.args(["-cropbox", "-singlefile", "-f", &page, "-l", &page, "-r"]);
    command.arg((72.0 * scale).to_string()).arg(file).arg(dir.path("page"));
    let done = spawn(command, &dir, TIMEOUT)?;
    if done.status.is_none() {
        return Err("timeout".into());
    }
    Image::read_ppm(&dir.path("page.ppm"))
        .ok_or_else(|| done.stderr.lines().next().unwrap_or("no output").to_string())
}

fn limited(program: &Path) -> Command {
    let mut command = Command::new("prlimit");
    command.arg(format!("--as={MEMORY_LIMIT}"));
    // The CPU limit stops children that outlive a killed parent.
    command.args(["--core=0", "--cpu=60", "--fsize=2147483648", "--"]).arg(program);
    command
}

struct Finished {
    /// `None` after a timeout.
    status: Option<ExitStatus>,
    stdout: String,
    stderr: String,
}

fn spawn(mut command: Command, dir: &TempDir, timeout: Duration) -> Result<Finished> {
    // Output goes to files so that a chatty child can not block on a full pipe.
    let (stdout, stderr) = (dir.path("stdout"), dir.path("stderr"));
    let create = |path: &Path| File::create(path).map_err(|e| format!("{}: {e}", path.display()));
    command.stdin(Stdio::null()).stdout(create(&stdout)?).stderr(create(&stderr)?);
    let mut child = command.spawn().map_err(|e| format!("{:?}: {e}", command.get_program()))?;
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break Some(status);
        }
        if start.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(3));
    };
    let read = |path: &Path| {
        String::from_utf8_lossy(&std::fs::read(path).unwrap_or_default()).into_owned()
    };
    Ok(Finished { status, stdout: read(&stdout), stderr: read(&stderr) })
}

/// Turn a finished `RENDER` or `PERF` child into an outcome.
fn finish(done: Finished) -> Outcome {
    let mut outcome = Outcome {
        class: Class::Ok,
        message: String::new(),
        open_ms: None,
        page_count: None,
        page_ms: vec![],
        warnings: vec![],
        rss_kb: None,
        image: None,
    };
    let mut errors = vec![];
    let mut complete = false;
    for line in done.stdout.lines() {
        let (record, rest) = line.split_once(' ').unwrap_or((line, ""));
        match record {
            "@open" => outcome.open_ms = rest.parse().ok(),
            "@pages" => outcome.page_count = rest.parse().ok(),
            "@page" => {
                outcome.page_ms.extend(rest.split(' ').nth(1).and_then(|ms| ms.parse::<f64>().ok()));
            }
            "@warn" => outcome.warnings.push(rest.to_string()),
            "@error" => errors.push(rest.to_string()),
            "@rss" => outcome.rss_kb = rest.parse().ok(),
            "@done" => complete = true,
            _ => {}
        }
    }
    let last_stderr = || done.stderr.lines().last().unwrap_or_default().to_string();
    (outcome.class, outcome.message) = match done.status {
        None => (Class::Timeout, format!("after {} pages", outcome.page_ms.len())),
        Some(_) if done.stderr.contains("memory allocation of") => {
            let line = done.stderr.lines().find(|line| line.contains("memory allocation of"));
            (Class::Oom, line.unwrap_or_default().to_string())
        }
        Some(status) if status.code() == Some(101) => (Class::Panic, panic_message(&done.stderr)),
        Some(status) if status.signal().is_some() => {
            let what = if done.stderr.contains("overflowed its stack") { "stack overflow, " } else { "" };
            (Class::Crash, format!("{what}{status}"))
        }
        Some(status) if !status.success() => (Class::Error, last_stderr()),
        Some(_) if !complete => (Class::Crash, "exited early".into()),
        Some(_) => match errors.into_iter().next() {
            Some(error) => (Class::Error, error),
            None => (Class::Ok, String::new()),
        },
    };
    outcome
}

/// "src/file.rs:1:2: message" from the default panic hook's output.
fn panic_message(stderr: &str) -> String {
    let mut lines = stderr.lines().skip_while(|line| !line.contains("panicked at "));
    let place = lines.next().and_then(|line| line.split("panicked at ").nth(1)).unwrap_or("?");
    format!("{place} {}", lines.next().unwrap_or_default()).chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(script: &str) -> Outcome {
        let mut command = limited(Path::new("sh"));
        command.args(["-c", script]);
        finish(spawn(command, &TempDir::new().unwrap(), Duration::from_millis(300)).unwrap())
    }

    #[test]
    fn children_are_classified_by_how_they_end() {
        let ok = outcome("echo '@pages 2'; echo noise; echo '@page 0 1.5 10 20'; echo '@done'");
        assert_eq!((ok.class, ok.page_count, ok.page_ms), (Class::Ok, Some(2), vec![1.5]));
        let error = outcome("echo '@error bad xref'; echo '@done'");
        assert_eq!((error.class, &*error.message), (Class::Error, "bad xref"));
        // The texts are what the Rust runtime prints.
        let panic = outcome("printf \"\\nthread 'main' (7) panicked at a.rs:1:2:\\nboom\\n\" >&2; exit 101");
        assert_eq!((panic.class, &*panic.message), (Class::Panic, "a.rs:1:2: boom"));
        let oom = outcome("echo 'memory allocation of 9 bytes failed' >&2; kill -ABRT $$");
        assert_eq!(oom.class, Class::Oom);
        let stack = outcome("echo \"thread 'main' has overflowed its stack\" >&2; kill -ABRT $$");
        assert_eq!(stack.class, Class::Crash);
        assert!(stack.message.starts_with("stack overflow"));
        assert_eq!(outcome("exit 0").class, Class::Crash);
        assert_eq!(outcome("exec sleep 5").class, Class::Timeout);
    }
}

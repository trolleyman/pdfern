//! Copies of documents with changes that are not saved, for when the app crashes or the computer loses power.
//!
//! Each running app has a folder of its own and holds a lock in it. A folder whose lock is free is from one that ended without
//! removing its copies. Saving a document, or giving up its changes, removes its copy.
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Result, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The folder of this app, and its lock, which goes away with it, however it ends.
struct Session {
    folder: PathBuf,
    _lock: File,
}

static SESSION: OnceLock<Option<Session>> = OnceLock::new();
/// What was found at the start, for the first window to ask about.
static FOUND: Mutex<Vec<Left>> = Mutex::new(vec![]);

/// Where a document is from.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct About {
    pub name: String,
    pub path: Option<PathBuf>,
    /// The size and time of the file when it was last read or written.
    pub stamp: Option<(u64, SystemTime)>,
}

/// A copy that another run of the app left behind.
#[derive(Clone, Debug)]
pub struct Left {
    pub about: About,
    pub copy: PathBuf,
    pub when: SystemTime,
}

/// The copy of one window.
#[derive(Clone)]
pub struct Slot {
    id: u64,
    /// Counts how often the copy was given up, so that one that is still being written does not come back.
    turn: Arc<Mutex<u64>>,
}

impl About {
    fn text(&self) -> String {
        let line = |s: &str| s.replace(['\n', '\r'], " ");
        let mut text = format!("name={}\n", line(&self.name));
        // A path with a line break in it is not worth the trouble. It is asked for again then.
        if let Some(path) = self.path.as_ref().and_then(|p| p.to_str()).filter(|p| !p.contains(['\n', '\r'])) {
            text += &format!("path={path}\n");
        }
        if let Some((size, time)) = self.stamp {
            let time = time.duration_since(UNIX_EPOCH).unwrap_or_default();
            text += &format!("stamp={size} {} {}\n", time.as_secs(), time.subsec_nanos());
        }
        text
    }

    fn read(text: &str) -> About {
        let get = |key: &str| text.lines().find_map(|l| l.strip_prefix(key));
        let stamp = |s: &str| {
            let mut parts = s.split(' ');
            let size = parts.next()?.parse().ok()?;
            let time = Duration::new(parts.next()?.parse().ok()?, parts.next()?.parse().ok().filter(|n| *n < 1_000_000_000)?);
            Some((size, UNIX_EPOCH.checked_add(time)?))
        };
        About { name: get("name=").unwrap_or("Document.pdf").into(), path: get("path=").map(PathBuf::from), stamp: get("stamp=").and_then(stamp) }
    }
}

/// Only for this user, as documents can be private.
fn create_folder(path: &Path) -> Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

fn write(path: &Path, data: &[u8]) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(data)?;
    // Without this, losing power can leave an empty file.
    file.sync_all()
}

impl Session {
    fn new(base: &Path) -> Result<Session> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let folder = base.join(format!("{now}-{}", std::process::id()));
        create_folder(&folder)?;
        let lock = File::create(folder.join("lock"))?;
        lock.lock()?;
        Ok(Session { folder, _lock: lock })
    }
}

/// Copies in folders that no running app holds. Empty ones are removed.
fn find(base: &Path) -> Vec<Left> {
    let mut all = vec![];
    for folder in std::fs::read_dir(base).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        let age = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        let Ok(lock) = File::open(folder.join("lock")) else {
            // Another one may just be starting.
            if age(&folder).is_some_and(|a| a > Duration::from_secs(60)) {
                let _ = std::fs::remove_dir_all(&folder);
            }
            continue;
        };
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => continue,
            // Rather ask about one that still runs than say nothing.
            Err(TryLockError::Error(_)) => {}
        }
        let before = all.len();
        for copy in std::fs::read_dir(&folder).into_iter().flatten().flatten().map(|e| e.path()) {
            if copy.extension().is_some_and(|e| e == "pdf")
                && let Ok(about) = std::fs::read_to_string(copy.with_extension("about"))
                && let Ok(when) = std::fs::metadata(&copy).and_then(|m| m.modified())
            {
                all.push(Left { about: About::read(&about), copy, when });
            }
        }
        if all.len() == before {
            let _ = std::fs::remove_dir_all(&folder);
        }
    }
    all.sort_by_key(|l| std::cmp::Reverse(l.when));
    all
}

/// Looks for what was left behind, and makes the folder of this run.
pub fn start() {
    let Some(base) = crate::settings::folder().map(|f| f.join("recovery")) else { return };
    if let Ok(mut found) = FOUND.lock() {
        *found = find(&base);
    }
    let _ = SESSION.set(Session::new(&base).map_err(|e| log::warn!("no copies of unsaved changes: {e}")).ok());
}

/// What to ask about. Only the first caller gets it.
pub fn take_found() -> Vec<Left> {
    FOUND.lock().map(|mut f| std::mem::take(&mut *f)).unwrap_or_default()
}

impl Left {
    pub fn remove(&self) {
        let _ = std::fs::remove_file(self.copy.with_extension("about"));
        let _ = std::fs::remove_file(&self.copy);
        // The folder goes with its last copy.
        if let Some(folder) = self.copy.parent()
            && !std::fs::read_dir(folder).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|e| e == "pdf"))
        {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

impl Default for Slot {
    fn default() -> Self {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        Slot { id: COUNT.fetch_add(1, Ordering::Relaxed), turn: Default::default() }
    }
}

impl Slot {
    /// To pass to `keep`, so that it does nothing if the copy was given up in between.
    pub fn turn(&self) -> u64 {
        self.turn.lock().map_or(0, |t| *t)
    }

    /// Writes the copy. It takes the place of the last one in one step.
    pub fn keep(&self, turn: u64, about: &About, data: &[u8]) -> Result<()> {
        let Some(Some(session)) = SESSION.get() else { return Ok(()) };
        self.keep_in(&session.folder, turn, about, data)
    }

    fn keep_in(&self, folder: &Path, turn: u64, about: &About, data: &[u8]) -> Result<()> {
        let path = |end: &str| folder.join(format!("{}.{end}", self.id));
        write(&path("new"), data)?;
        write(&path("new-about"), about.text().as_bytes())?;
        let now = self.turn.lock().map_err(|_| std::io::ErrorKind::Other)?;
        if *now == turn {
            std::fs::rename(path("new-about"), path("about"))?;
            return std::fs::rename(path("new"), path("pdf"));
        }
        std::fs::remove_file(path("new-about"))?;
        std::fs::remove_file(path("new"))
    }

    /// The changes were saved, or given up.
    pub fn forget(&self) {
        let Some(Some(session)) = SESSION.get() else { return };
        self.forget_in(&session.folder);
    }

    fn forget_in(&self, folder: &Path) {
        if let Ok(mut turn) = self.turn.lock() {
            *turn += 1;
            for end in ["pdf", "about"] {
                let _ = std::fs::remove_file(folder.join(format!("{}.{end}", self.id)));
            }
        }
    }
}

/// How long ago something was, in words.
pub fn ago(when: SystemTime) -> String {
    let minutes = when.elapsed().unwrap_or_default().as_secs() / 60;
    let some = |n: u64, what: &str| format!("{n} {what}{} ago", if n == 1 { "" } else { "s" });
    match minutes {
        0 => "just now".into(),
        1..60 => some(minutes, "minute"),
        60..1440 => some(minutes / 60, "hour"),
        _ => some(minutes / 1440, "day"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn about() -> About {
        let stamp = Some((12, UNIX_EPOCH + Duration::new(1_700_000_000, 5)));
        About { name: "Ferns = good.pdf".into(), path: Some("/tmp/Ferns = good.pdf".into()), stamp }
    }

    #[test]
    fn remembers_where_a_document_is_from() {
        assert_eq!(About::read(&about().text()), about());
        let plain = About { name: "New\ndocument".into(), ..Default::default() };
        assert_eq!(About::read(&plain.text()), About { name: "New document".into(), ..Default::default() });
        assert_eq!(About::read("nonsense\nstamp=1 2").stamp, None);
    }

    #[test]
    fn finds_only_what_a_crash_left() {
        let base = tempfile::tempdir().unwrap();
        let session = Session::new(base.path()).unwrap();
        let (kept, saved) = (Slot::default(), Slot::default());
        kept.keep_in(&session.folder, kept.turn(), &about(), b"old").unwrap();
        kept.keep_in(&session.folder, kept.turn(), &about(), b"new").unwrap();
        saved.keep_in(&session.folder, saved.turn(), &about(), b"x").unwrap();
        saved.forget_in(&session.folder);
        // It is still running.
        assert!(find(base.path()).is_empty() && session.folder.exists());
        drop(session);
        let left = find(base.path());
        assert_eq!((left.len(), &left[0].about), (1, &about()));
        assert_eq!(std::fs::read(&left[0].copy).unwrap(), b"new");
        left[0].remove();
        assert!(find(base.path()).is_empty() && std::fs::read_dir(base.path()).unwrap().next().is_none());
    }

    #[test]
    fn a_copy_that_was_given_up_does_not_come_back() {
        let base = tempfile::tempdir().unwrap();
        let session = Session::new(base.path()).unwrap();
        let slot = Slot::default();
        // Saved while the copy was being made.
        let turn = slot.turn();
        slot.forget_in(&session.folder);
        slot.keep_in(&session.folder, turn, &about(), b"late").unwrap();
        drop(session);
        assert!(find(base.path()).is_empty() && std::fs::read_dir(base.path()).unwrap().next().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn nobody_else_can_read_copies() {
        use std::os::unix::fs::PermissionsExt;
        let base = tempfile::tempdir().unwrap();
        let session = Session::new(&base.path().join("recovery")).unwrap();
        let slot = Slot::default();
        slot.keep_in(&session.folder, slot.turn(), &about(), b"x").unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o077;
        assert_eq!((mode(&session.folder), mode(&session.folder.join(format!("{}.pdf", slot.id)))), (0, 0));
    }
}

//! Opening a file when PDFrond already runs: the program that the system starts for it passes it on, and ends. macOS does this itself.
//! They talk over a port that only this computer can reach. A file that only this user can read has its number, and a secret, so that
//! no other program or user can send something.
#[cfg(not(target_os = "macos"))]
use crate::settings;
use std::hash::{BuildHasher, RandomState};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(2);
/// Nothing that is sent is longer than this.
const MOST: u64 = 1 << 16;
const DONE: &str = "done";

/// What another start of the program asks for: a file, or only a window.
pub type Asked = Option<PathBuf>;

fn secret() -> String {
    // Each of these starts from random numbers of the system.
    (0..4).map(|i| format!("{:016x}", RandomState::new().hash_one(i))).collect()
}

fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text.as_bytes())
}

/// Passes this on to the one that runs. `None` if there is none, or it does not answer.
fn pass_on(place: &Path, asked: &Asked) -> Option<()> {
    let text = std::fs::read_to_string(place).ok()?;
    let (port, secret) = text.trim().split_once(' ')?;
    let mut stream = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port.parse().ok()?).into(), PATIENCE).ok()?;
    stream.set_read_timeout(Some(PATIENCE)).ok()?;
    // Paths can have line breaks, but no zeros. One that is not Unicode is opened by this program itself.
    let path = match asked {
        Some(path) => std::path::absolute(path).ok()?.to_str()?.to_string(),
        None => String::new(),
    };
    #[cfg(windows)]
    // SAFETY: it takes a number. It lets the one that runs come to the front, which only the program that was started may do.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(windows::Win32::UI::WindowsAndMessaging::ASFW_ANY);
    }
    stream.write_all(format!("{secret}\0{path}\0").as_bytes()).ok()?;
    let mut answer = String::new();
    BufReader::new(stream.take(MOST)).read_line(&mut answer).ok()?;
    (answer.trim() == DONE).then_some(())
}

fn receive(mut stream: TcpStream, secret: &str) -> Option<Asked> {
    stream.set_read_timeout(Some(PATIENCE)).ok()?;
    let mut reader = BufReader::new(stream.try_clone().ok()?.take(MOST));
    let mut part = || {
        let mut text = vec![];
        reader.read_until(0, &mut text).ok()?;
        (text.pop() == Some(0)).then(|| String::from_utf8(text).ok()).flatten()
    };
    if part()? != secret {
        return None;
    }
    let path = part()?;
    stream.write_all(format!("{DONE}\n").as_bytes()).ok()?;
    Some((!path.is_empty()).then(|| path.into()))
}

fn listen(place: &Path, send: impl Fn(Asked) + Send + 'static) -> std::io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let secret = secret();
    if let Some(folder) = place.parent() {
        std::fs::create_dir_all(folder)?;
    }
    write_private(place, &format!("{} {secret}", listener.local_addr()?.port()))?;
    std::thread::Builder::new().name("single".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            if let Some(asked) = receive(stream, &secret) {
                send(asked);
            }
        }
    })?;
    Ok(())
}

/// Whether one that runs took this over. If not, this one listens from now on.
#[cfg(not(target_os = "macos"))]
pub fn hand_over(asked: &Asked, send: impl Fn(Asked) + Send + 'static) -> bool {
    let Some(place) = settings::folder().map(|f| f.join("running")) else { return false };
    if pass_on(&place, asked).is_some() {
        return true;
    }
    if let Err(e) = listen(&place, send) {
        log::warn!("files will open in new windows: {e}");
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{listen, pass_on, write_private};
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn files_go_to_the_one_that_runs() {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path().join("data/running");
        let asked = Some(folder.path().join("My paper \u{e9}.pdf"));
        assert!(pass_on(&place, &asked).is_none(), "none runs");
        let (send, receive) = mpsc::channel();
        listen(&place, move |a| send.send(a).unwrap()).unwrap();
        assert!(pass_on(&place, &asked).is_some() && pass_on(&place, &None).is_some());
        let next = || receive.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((next(), next()), (asked.clone(), None::<PathBuf>));
        // Someone who can not read the file gets no answer.
        let port = std::fs::read_to_string(&place).unwrap().split_once(' ').unwrap().0.to_string();
        write_private(&place, &format!("{port} guess")).unwrap();
        assert!(pass_on(&place, &asked).is_none() && receive.try_recv().is_err());
        // One that has ended does not answer either.
        write_private(&place, "1 old").unwrap();
        assert!(pass_on(&place, &asked).is_none());
    }
}

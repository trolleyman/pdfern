//! Signing with a certificate in one step. Does nothing without the `openssl` command, which makes the certificate.
#![cfg(feature = "sign")]
use pdfrond::certificate::{Identity, Verdict};
use pdfrond::{Document, NewSignature};
use std::process::Command;

#[test]
fn signs_and_checks() {
    let folder = std::env::temp_dir().join(format!("pdfrond-one-step-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let run = |command: &str| Command::new("openssl").args(command.split(' ')).current_dir(&folder).output().is_ok_and(|o| o.status.success());
    if !run("req -x509 -newkey rsa:2048 -nodes -keyout key -out cert -days 30 -subj /CN=Ada") {
        return;
    }
    assert!(run("pkcs12 -export -inkey key -in cert -out id.p12 -passout pass:secret"));
    let identity = Identity::open(&std::fs::read(folder.join("id.p12")).unwrap(), "secret").unwrap();
    let lines = ["Signed by Ada".to_string()];
    let new = NewSignature { page: 0, rect: [20.0, 20.0, 180.0, 60.0], name: "Ada", lines: &lines, mark: None, time: "D:20261230120000Z" };
    let signed = Document::open(Document::blank(200.0, 200.0).unwrap().sign(&new, &identity).unwrap()).unwrap();
    let found = signed.signatures();
    let checked = signed.check_signature(&found[0]).unwrap();
    assert_eq!((found.len(), checked.name.as_str(), checked.verdict), (1, "Ada", Verdict::Intact));
    std::fs::remove_dir_all(folder).unwrap();
}

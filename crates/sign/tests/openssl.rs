//! Compares with OpenSSL, whose certificates are made anew each time. Does nothing without the `openssl` command.
use pdfern_sign::{Error, Identity, check};
use std::path::Path;
use std::process::Command;

fn openssl(folder: &Path, arguments: &str) -> bool {
    Command::new("openssl").args(arguments.split(' ')).current_dir(folder).output().is_ok_and(|o| o.status.success())
}

#[test]
fn signatures_agree_with_openssl() {
    let folder = std::env::temp_dir().join(format!("pdfern-sign-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    if !openssl(&folder, "version") {
        return;
    }
    let read = |name: &str| std::fs::read(folder.join(name)).unwrap();
    std::fs::write(folder.join("data"), "Hello, world").unwrap();
    let keys = ["rsa:2048", "ec -pkeyopt ec_paramgen_curve:P-256", "ec -pkeyopt ec_paramgen_curve:P-384"];
    for (i, (key, legacy)) in keys.iter().flat_map(|k| [(k, ""), (k, " -legacy")]).enumerate() {
        assert!(openssl(&folder, &format!("req -x509 -newkey {key} -nodes -keyout key -out cert -days 30 -subj /CN=Ada\\,L/O=Test")));
        assert!(openssl(&folder, &format!("pkcs12 -export{legacy} -inkey key -in cert -out id.p12 -passout pass:secret")));
        assert_eq!(Identity::open(&read("id.p12"), "wrong").err(), Some(Error::Password), "{key}{legacy}");
        let identity = Identity::open(&read("id.p12"), "secret").unwrap();
        assert_eq!(identity.name, "Ada,L");

        let signature = identity.sign(&[b"Hello, ", b"world"]).unwrap();
        let checked = check(&signature, &[b"Hello, world"]).unwrap();
        assert_eq!((checked.name.as_str(), checked.self_signed, checked.intact), ("Ada,L", true, Some(true)), "{i}");
        assert_eq!(check(&signature, &[b"Hello, World"]).unwrap().intact, Some(false));
        std::fs::write(folder.join("signature"), &signature).unwrap();
        let verify = "cms -verify -inform DER -in signature -content data -binary -CAfile cert -purpose any -out out";
        assert!(openssl(&folder, verify), "{key}{legacy}");

        // And the other way around, also with other digests.
        for digest in ["sha256", "sha512"] {
            assert!(openssl(&folder, &format!("cms -sign -binary -md {digest} -in data -signer cert -inkey key -outform DER -out theirs")));
            assert_eq!(check(&read("theirs"), &[b"Hello, world"]).unwrap().intact, Some(true), "{key} {digest}");
        }
    }
    let _ = std::fs::remove_dir_all(folder);
}

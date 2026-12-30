//! Compares with OpenSSL, whose certificates are made anew each time. Does nothing without the `openssl` command,
//! or if it is LibreSSL as macOS has it, which lacks some of this.
use pdfrond_sign::{Error, Identity, Verdict, check};
use std::path::Path;
use std::process::Command;

fn openssl(folder: &Path, arguments: &str) -> bool {
    Command::new("openssl").args(arguments.split(' ')).current_dir(folder).output().is_ok_and(|o| o.status.success())
}

#[test]
fn signatures_agree_with_openssl() {
    let folder = std::env::temp_dir().join(format!("pdfrond-sign-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let version = Command::new("openssl").arg("version").output();
    if !version.is_ok_and(|v| v.stdout.starts_with(b"OpenSSL")) {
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
        assert_eq!((checked.name.as_str(), checked.self_signed, checked.verdict), ("Ada,L", true, Verdict::Intact), "{i}");
        assert_eq!(check(&signature, &[b"Hello, World"]).unwrap().verdict, Verdict::Changed);
        std::fs::write(folder.join("signature"), &signature).unwrap();
        let verify = "cms -verify -inform DER -in signature -content data -binary -CAfile cert -purpose any -out out";
        assert!(openssl(&folder, verify), "{key}{legacy}");

        // And the other way around, also with other digests.
        for digest in ["sha256", "sha512"] {
            assert!(openssl(&folder, &format!("cms -sign -binary -md {digest} -in data -signer cert -inkey key -outform DER -out theirs")));
            assert_eq!(check(&read("theirs"), &[b"Hello, world"]).unwrap().verdict, Verdict::Intact, "{key} {digest}");
        }
    }

    // A signer named by the key, among other certificates, and signatures with random parts of any length.
    let run = |command: &str| assert!(openssl(&folder, command), "{command}");
    run("req -x509 -newkey rsa:2048 -nodes -keyout rootkey -out root -days 30 -subj /CN=Root");
    run("req -newkey rsa:2048 -nodes -keyout key -out request -subj /CN=Bea");
    std::fs::write(folder.join("extensions"), "subjectKeyIdentifier=hash").unwrap();
    run("x509 -req -in request -CA root -CAkey rootkey -set_serial 5 -days 30 -extfile extensions -out cert");
    let sign = "cms -sign -binary -in data -signer cert -inkey key -certfile root -outform DER -out theirs";
    for more in ["-keyid", "-keyopt rsa_padding_mode:pss -keyopt rsa_pss_saltlen:0", "-keyopt rsa_padding_mode:pss -keyopt rsa_pss_saltlen:20"] {
        run(&format!("{sign} {more}"));
        let checked = check(&read("theirs"), &[b"Hello, world"]).unwrap();
        assert_eq!((checked.name.as_str(), checked.issuer.as_str(), checked.verdict), ("Bea", "Root", Verdict::Intact), "{more}");
    }

    // Another certificate with the same key, issuer and number does not take the place of the real one.
    run("pkcs12 -export -inkey key -in cert -certfile root -out id.p12 -passout pass:secret");
    let identity = Identity::open(&read("id.p12"), "secret").unwrap();
    let signature = identity.sign(&[b"Hello, world"]).unwrap();
    run("req -new -key key -out request -subj /CN=Eve");
    run("x509 -req -in request -CA root -CAkey rootkey -set_serial 5 -days 30 -extfile extensions -out eve");
    run("x509 -in eve -outform DER -out eve.der");
    run("x509 -in cert -outform DER -out cert.der");
    let (real, fake) = (read("cert.der"), read("eve.der"));
    assert_eq!(real.len(), fake.len(), "so that all lengths stay right");
    let at = signature.windows(real.len()).position(|w| w == real).unwrap();
    let mut swapped = signature.clone();
    swapped[at..at + fake.len()].copy_from_slice(&fake);
    assert_eq!(check(&signature, &[b"Hello, world"]).unwrap().verdict, Verdict::Intact);
    assert_ne!(check(&swapped, &[b"Hello, world"]).unwrap().verdict, Verdict::Intact);

    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn envelopes_of_openssl_open() {
    let folder = std::env::temp_dir().join(format!("pdfrond-envelope-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    if !Command::new("openssl").arg("version").output().is_ok_and(|v| v.stdout.starts_with(b"OpenSSL")) {
        return;
    }
    let run = |command: &str| assert!(openssl(&folder, command), "{command}");
    let read = |name: &str| std::fs::read(folder.join(name)).unwrap();
    let data = b"Twenty bytes and four.....";
    std::fs::write(folder.join("data"), data).unwrap();
    for name in ["ada", "bea", "eve"] {
        run(&format!("req -x509 -newkey rsa:2048 -nodes -keyout {name}.key -out {name}.pem -days 30 -subj /CN={name}"));
        run(&format!("pkcs12 -export -inkey {name}.key -in {name}.pem -out {name}.p12 -passout pass:"));
    }
    let [ada, bea, eve] = ["ada", "bea", "eve"].map(|n| Identity::open(&read(&format!("{n}.p12")), "").unwrap());
    let ciphers = ["-aes128", "-aes-192-cbc", "-aes256", "-des3", "-rc2-128 -provider legacy -provider default", "-rc2-40 -provider legacy -provider default"];
    for cipher in ciphers {
        run(&format!("cms -encrypt -binary {cipher} -in data -outform DER -out locked ada.pem bea.pem"));
        for identity in [&ada, &bea] {
            assert_eq!(identity.open_envelope(&read("locked")).unwrap().as_deref(), Some(&data[..]), "{cipher}");
        }
        assert_eq!(eve.open_envelope(&read("locked")).unwrap(), None);
    }
    for more in ["-keyid", "-keyopt rsa_padding_mode:oaep", "-keyopt rsa_padding_mode:oaep -keyopt rsa_oaep_md:sha256"] {
        run(&format!("cms -encrypt -binary -aes256 -in data -outform DER -out locked -recip ada.pem {more}"));
        assert_eq!(ada.open_envelope(&read("locked")).unwrap().as_deref(), Some(&data[..]), "{more}");
        assert_eq!(eve.open_envelope(&read("locked")).unwrap(), None);
    }
    assert!(ada.open_envelope(b"nothing").is_err());
    std::fs::remove_dir_all(folder).unwrap();
}

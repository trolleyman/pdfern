# pdfrond-sign

Certificate signatures for [PDFrond](../../README.md), as the feature `sign` of [`pdfrond`](../pdfrond): creates and checks CMS signatures, with RSA, P-256 and P-384 keys from
`.p12` and `.pfx` files.

```rust
use pdfrond_sign::{Identity, check};

let identity = Identity::open(&std::fs::read("me.p12")?, "password")?;
let signature = identity.sign(&[b"data"])?;
let checked = check(&signature, &[b"data"]).unwrap();
println!("{}: {:?}", checked.name, checked.verdict);
```

Certificates are not checked against trusted authorities, and time stamps are not supported.

The tests compare with `openssl` and Poppler's `pdfsig`.

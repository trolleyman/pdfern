//! Puts the icon and the version into the program on Windows.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/windows");
        println!("cargo:rerun-if-changed=assets/app/pdfrond.ico");
        let part = |name: &str| std::env::var(format!("CARGO_PKG_VERSION_{name}")).unwrap();
        let version = format!("{}.{}.{}", part("MAJOR"), part("MINOR"), part("PATCH"));
        let macros = [format!("VERSION_NUMBERS={},0", version.replace('.', ",")), format!("VERSION_TEXT=\"{version}\"")];
        embed_resource::compile("assets/windows/pdfrond.rc", embed_resource::ParamsMacros(macros)).manifest_required().unwrap();
    }
}

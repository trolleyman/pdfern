//! Choosing, saving and printing files, which work differently on the desktop and the web.
use gpui::{App, SharedString, Task};
use std::path::PathBuf;

/// A file the user chose. There is no path on the web.
pub struct Chosen {
    pub name: String,
    pub path: Option<PathBuf>,
    pub data: Vec<u8>,
}

#[cfg(not(target_family = "wasm"))]
mod desktop {
    use super::*;
    use std::path::Path;

    pub fn read(path: &Path) -> Result<Chosen, SharedString> {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match std::fs::read(path) {
            Ok(data) => Ok(Chosen { name, path: Some(path.into()), data }),
            Err(e) => Err(format!("Could not read {name}: {e}").into()),
        }
    }

    pub fn choose(cx: &App) -> Task<Result<Option<Chosen>, SharedString>> {
        let options = gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Open".into()) };
        let paths = cx.prompt_for_paths(options);
        cx.background_executor().spawn(async move {
            match paths.await {
                Ok(Ok(Some(paths))) => paths.first().map(|p| read(p)).transpose(),
                Ok(Err(e)) => Err(format!("Could not show the file chooser: {e}").into()),
                _ => Ok(None),
            }
        })
    }

    /// Shows the print dialog of the system for a PDF.
    #[cfg(target_os = "linux")]
    pub fn print(name: String, data: Vec<u8>, cx: &App) -> Task<Result<(), SharedString>> {
        use ashpd::desktop::print::{PrintOptions, PrintProxy};
        use std::io::{Seek, Write};
        cx.background_executor().spawn(async move {
            let mut file = tempfile::tempfile().map_err(|e| format!("Could not print: {e}"))?;
            file.write_all(&data).and_then(|_| file.rewind()).map_err(|e| format!("Could not print: {e}"))?;
            let shown = async {
                let proxy = PrintProxy::new().await?;
                proxy.print(None, &name, &file, PrintOptions::default()).await?.response()
            };
            match shown.await {
                Ok(()) | Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => Ok(()),
                Err(ashpd::Error::Response(_)) => Err("Printing did not work".into()),
                Err(e) => Err(format!("Could not show the print dialog: {e}").into()),
            }
        })
    }

    #[cfg(not(target_os = "linux"))]
    pub fn print(_: String, _: Vec<u8>, _: &App) -> Task<Result<(), SharedString>> {
        Task::ready(Err("Printing does not work on this system yet".into()))
    }
}
#[cfg(not(target_family = "wasm"))]
pub use desktop::*;

#[cfg(target_family = "wasm")]
mod web {
    use super::*;
    use wasm_bindgen::prelude::*;
    use wasm_bindgen_futures::JsFuture;

    #[wasm_bindgen(inline_js = r#"
        export function choose_file(accept) {
            return new Promise((resolve) => {
                const input = document.createElement("input");
                input.type = "file";
                input.accept = accept;
                input.style.display = "none";
                document.body.append(input);
                const done = async () => {
                    const file = input.files[0];
                    input.remove();
                    resolve(file ? [file.name, new Uint8Array(await file.arrayBuffer())] : null);
                };
                input.addEventListener("change", done);
                input.addEventListener("cancel", done);
                input.click();
            });
        }
        export function print_pdf(data) {
            const url = URL.createObjectURL(new Blob([data], { type: "application/pdf" }));
            const frame = document.createElement("iframe");
            frame.id = "print";
            frame.style.cssText = "position:fixed;right:0;bottom:0;width:0;height:0;border:0";
            document.getElementById("print")?.remove();
            frame.onload = () => {
                frame.contentWindow.focus();
                frame.contentWindow.print();
            };
            frame.src = url;
            document.body.append(frame);
        }
        export function on_file_drop(callback) {
            addEventListener("drop", async (event) => {
                const file = event.dataTransfer?.files[0];
                if (!file) return;
                event.preventDefault();
                callback(file.name, new Uint8Array(await file.arrayBuffer()));
            }, true);
        }
    "#)]
    extern "C" {
        fn choose_file(accept: &str) -> js_sys::Promise;
        fn print_pdf(data: &[u8]);
        fn on_file_drop(callback: &Closure<dyn FnMut(String, Vec<u8>)>);
    }

    pub fn choose(cx: &App) -> Task<Result<Option<Chosen>, SharedString>> {
        let promise = choose_file("application/pdf,.pdf");
        cx.foreground_executor().spawn(async move {
            let Ok(value) = JsFuture::from(promise).await else { return Err("Could not read the file".into()) };
            if value.is_null() {
                return Ok(None);
            }
            let pair: js_sys::Array = value.unchecked_into();
            let data = js_sys::Uint8Array::new(&pair.get(1)).to_vec();
            Ok(Some(Chosen { name: pair.get(0).as_string().unwrap_or_default(), path: None, data }))
        })
    }

    pub fn print(_: String, data: Vec<u8>, _: &App) -> Task<Result<(), SharedString>> {
        print_pdf(&data);
        Task::ready(Ok(()))
    }

    /// Calls `f` for every file dropped on the page.
    pub fn on_drop(f: impl FnMut(String, Vec<u8>) + 'static) {
        let closure = Closure::new(f);
        on_file_drop(&closure);
        closure.forget();
    }
}
#[cfg(target_family = "wasm")]
pub use web::*;

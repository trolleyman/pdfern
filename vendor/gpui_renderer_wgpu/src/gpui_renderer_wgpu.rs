mod cosmic_text_system;
mod wgpu_atlas;
mod wgpu_context;
mod wgpu_renderer;

pub use cosmic_text_system::*;
pub use wgpu;
pub use wgpu_atlas::*;
pub use wgpu_context::*;
#[cfg(all(
    not(target_family = "wasm"),
    any(test, feature = "bench-support", feature = "test-support")
))]
pub use wgpu_renderer::WgpuHeadlessRenderer;
pub use wgpu_renderer::{GpuContext, WgpuRenderer, WgpuSurfaceConfig};

/// PDFern: tells the app that a picture was left out of a frame, so that it can draw another one later.
pub mod missing {
    use std::sync::Mutex;
    use std::task::{Poll, Waker};

    /// How many pictures in a row were left out.
    #[cfg(not(target_family = "wasm"))]
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn none() {
        COUNT.store(0, std::sync::atomic::Ordering::Relaxed);
    }

    /// Whether so many were left out that waiting will not help. Then counts from the start again.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn lasts() -> bool {
        let lasts = COUNT.load(std::sync::atomic::Ordering::Relaxed) >= 8;
        if lasts {
            none();
        }
        lasts
    }

    static STATE: Mutex<(bool, Option<Waker>)> = Mutex::new((false, None));

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn report() {
        COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut state = STATE.lock().unwrap();
        state.0 = true;
        if let Some(waker) = state.1.take() {
            waker.wake();
        }
    }

    /// Waits until a picture is left out. For one waiting task.
    pub async fn picture() {
        std::future::poll_fn(|cx| {
            let mut state = STATE.lock().unwrap();
            if std::mem::take(&mut state.0) {
                return Poll::Ready(());
            }
            state.1 = Some(cx.waker().clone());
            Poll::Pending
        })
        .await
    }
}

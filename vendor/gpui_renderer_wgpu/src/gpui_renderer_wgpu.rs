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

/// PDFrond: tells the app that a picture was left out of a frame, so that it can draw another one later.
pub mod missing {
    use std::sync::Mutex;
    use std::task::{Poll, Waker};

    /// Whether a picture was left out of the frame being drawn, and how many frames in a row lacked some.
    #[cfg(not(target_family = "wasm"))]
    static FRAMES: Mutex<(bool, u32)> = Mutex::new((false, 0));

    /// To be called for each frame. Whether so many lacked pictures that waiting will not help.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn lasts() -> bool {
        let mut frames = FRAMES.lock().unwrap();
        frames.1 = if std::mem::take(&mut frames.0) { frames.1 + 1 } else { 0 };
        let lasts = frames.1 >= 3;
        if lasts {
            frames.1 = 0;
        }
        lasts
    }

    static TOTAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    /// How many pictures were left out so far.
    pub fn total() -> u64 {
        TOTAL.load(std::sync::atomic::Ordering::Relaxed)
    }

    static STATE: Mutex<(bool, Option<Waker>)> = Mutex::new((false, None));

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn report() {
        FRAMES.lock().unwrap().0 = true;
        TOTAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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

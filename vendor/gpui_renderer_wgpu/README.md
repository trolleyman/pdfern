# gpui_renderer_wgpu 0.3.0, with a fix

A copy of the published crate (Apache-2.0, https://github.com/zed-industries/gpui) without its benchmarks, used instead of it through
`[patch.crates-io]`.

When a texture can not be created, for example because other programs use all the memory of the graphics card, the original presents
a frame whose drawing was refused. That frame is transparent, so the window vanishes. Here:

- a picture whose texture can not be created is left out of the frame (`push_texture` in `src/wgpu_atlas.rs`);
- a frame with an error is not presented, and the last good one stays (`draw` in `src/wgpu_renderer.rs`).

The changes are marked with "PDFrond:". Remove this folder once GPUI has a fix of its own.

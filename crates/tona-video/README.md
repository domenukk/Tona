# `tona-video`

GPU compute shader renderer and `.mp4` / `.y4m` / `.gif` / `.png` exporter for audio-reactive visuals driven by [`tonband`](https://github.com/domenukk/vibevy/blob/main/crates/tonband/README.md) and [`tonalang`](https://github.com/domenukk/vibevy/blob/main/crates/tonalang/README.md).

## When to Use It

Add `tona-video` when you want to render lock-step audio-reactive 2D pixel and 3D signed-distance-field (SDF) compute shaders on Vulkan or WebGPU from Rust—either programmatically or via [`tona-render --video`](https://github.com/domenukk/vibevy/blob/main/docs/tona_render.md).

## Installation

```bash
cargo add tona-video
```

## Key Modules & Public Types

- **`pipeline`**: 4-stage `wgsl-tmpl` compute shader graph executed through `gpu-compute` (`BackendKind::Vulkan`, `BackendKind::Wgpu`, `TargetDialect`), consuming `VisualFrameUniforms` and per-stem envelope/spectrum buffers produced by `tonband::modules::VideoOutNode`.
- **`presets`**: 18 built-in 2D/3D scene presets (`0..=17`, from spectrum/LUFS studio analyzers and Lissajous traces to raymarched fractals, Chladni plates, and black-hole lensing) plus preset `18` (`CustomShader`) for user-authored Tona shaders (`examples/visuals/`).
- **`export`**: Frame readback and container encoders for muxed `.mp4`, raw `YUV420p` `.y4m`, animated `.gif`, and numbered `.png` sequences.
- **`shader_embedded`**: Pre-validated embedded WGSL template modules compiled by `build.rs`.

## Testing

```bash
cargo test -p tona-video -j 4 -- --test-threads=2
```

See [`examples/visuals/README.md`](https://github.com/domenukk/vibevy/blob/main/examples/visuals/README.md) for 22 runnable shader showcases.

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](./LICENSE-MIT), [LICENSE-APACHE](./LICENSE-APACHE)).

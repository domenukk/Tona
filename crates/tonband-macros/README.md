# `tonband-macros`

Procedural macros for defining real-time DSP modules and typed parameter enums in [`tonband`](https://github.com/domenukk/vibevy/blob/main/crates/tonband/README.md).

## When to Use It

Both `#[audio_node]` and `#[derive(ParamEnum)]` are re-exported directly from `tonband` and `tonband::prelude::*`. Depend on `tonband-macros` directly only if you want explicit macro crate imports.

## Installation

```bash
cargo add tonband
```

## Public Macros

- **`#[audio_node]`**: Attribute macro on a node struct generating `tonband::graph::GraphNode` metadata, typed input/output port tables (`#[inputs(...)]`, `#[outputs(...)]`), automatic `<Node>State` and `NodeState` generation from `#[parameter(...)]` fields (without requiring `serde`, `typetag`, `spin`, or `extern crate alloc` in downstream `Cargo.toml`s), and `#[node(name = "...", doc = "...")]` documentation registration. Place `#[audio_node]` above `#[derive(...)]` so derived traits see any implicit parameter fields synthesized from `#[inputs(...)]`.
- **`#[derive(ParamEnum)]`**: Derive macro for discrete unit-variant parameter enums, generating deterministic index/variant conversions, display labels, and `#tag` alias matching (`from_tag`, `canonical_tag`, `from_param`).

## Example

```rust
use tonband::prelude::*;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ParamEnum)]
pub enum ClipCurve {
    #[default]
    Soft,
    Hard,
}

#[audio_node]
#[derive(Debug, Default)]
#[node(name = "SoftClipper", doc = "docs/modules/soft_clipper.md")]
#[inputs(input(Audio, required, doc = "Audio input"))]
#[outputs(output(Audio, required, doc = "Clipped audio output"))]
pub struct SoftClipperNode {
    #[parameter(label = "Drive", min = 1.0, max = 8.0, default = 2.0)]
    pub drive: f32,
    #[parameter(label = "Curve", enum_type = ClipCurve, default = 0.0)]
    pub curve: f32,
}

impl SoftClipperNode {
    pub fn process(
        &mut self,
        inputs: SoftClipperNodeInputs<'_>,
        outputs: &mut SoftClipperNodeOutputsWriter<'_>,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        let mut out = pool.get_audio_buffer(frames, ctx.channels);
        if let Some(in_buf) = inputs.input {
            let curve = self.curve_enum();
            for (dst, &src) in out.as_raw_mut().iter_mut().zip(in_buf.as_raw().iter()) {
                let driven = src * self.drive;
                *dst = match curve {
                    ClipCurve::Soft => driven / (1.0 + driven.abs()),
                    ClipCurve::Hard => driven.clamp(-1.0, 1.0),
                };
            }
        } else {
            out.as_raw_mut().fill(0.0);
        }
        outputs.set_output(out, pool);
    }
}

let node = SoftClipperNode::default();
assert_eq!(node.definition().name, "SoftClipper");
assert_eq!(ClipCurve::COUNT, 2);
```

## Testing

```bash
cargo test -p tonband-macros -j 4 -- --test-threads=2
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](./LICENSE-MIT), [LICENSE-APACHE](./LICENSE-APACHE)).

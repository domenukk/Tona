# `vut-derive`

Procedural derive macro crate for the [`vut`](https://github.com/domenukk/vibevy/blob/main/crates/vut/README.md) Bevy ECS UI widget toolkit.

## When to Use It

Re-exported automatically as `vut::VutWidget`; add `vut-derive` directly only if a proc-macro wrapper or crate configuration references the derive macro crate explicitly.

## Installation

```bash
cargo add vut vut-derive
```

## Public Macro & Field Attributes

- **`#[derive(VutWidget)]`**: Generates `new(...)` constructors (for required positional fields) and fluent builder setters for named-field widget structs.
- **`#[vut(...)]` field attributes**:
  - `default` — initializes the field with `Default::default()` and emits a fluent setter.
  - `bind` — wires the field to a reactive `vut::Signal<T>` entity or `SignalId<T>` handle.
  - `persist` — attaches a persistent UI state key (`vut::persistence::StateKey`).
  - `on_mount` / `on_unmount` — registers widget lifecycle callbacks.
  - `children` / `slot` — generates type-transitioning child-tuple and named-slot builder methods.
  - `emit` / `lens` — generates declarative message-emission and resource-lens setters.
- **`HasModifier`**: Implemented automatically when the struct declares a `modifier: vut::style::Modifier` field.

## Example

```rust
use vut::VutWidget;

#[derive(VutWidget)]
pub struct GainControl {
    label: String,
    #[vut(default)]
    value: i32,
    #[vut(persist)]
    storage_key: Option<String>,
    modifier: vut::style::Modifier,
}

let control = GainControl::new("Gain")
    .value(6)
    .storage_key("mixer.gain");
```

## Testing

```bash
cargo test -p vut-derive -j 4 -- --test-threads=2
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](./LICENSE-MIT), [LICENSE-APACHE](./LICENSE-APACHE)).

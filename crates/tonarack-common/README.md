# `tonarack-common`

Shared Bevy ECS state types and entity-command extension traits used by [`tonarack`](https://github.com/domenukk/vibevy/blob/main/crates/tonarack/README.md) and [`tonarack-vut`](https://github.com/domenukk/vibevy/blob/main/crates/tonarack-vut/README.md).

## When to Use It

Add `tonarack-common` when building Bevy UI plugins or extension crates that interoperate with TonaRack's application lifecycle state or need despawn-safe deferred entity mutations.

## Installation

```bash
cargo add tonarack-common
```

## Key Public Types & Traits

- **`EntityCommandsExt`**: Extension trait on `bevy::ecs::system::EntityCommands`:
  - `queue_handled(f)` — queues a deferred `EntityWorldMut` closure with standard despawn diagnostics.
  - `queue_silenced(f)` — queues a deferred `EntityWorldMut` closure that safely no-ops if the target entity was despawned earlier in the frame.
- **`GameState`**: Bevy `States` enum (`Menu` default and active editor states) shared across TonaRack UI plugins.

```rust
use bevy::prelude::*;
use tonarack_common::EntityCommandsExt;

fn tag_if_alive(mut commands: Commands, entity: Entity) {
    commands.entity(entity).queue_silenced(|mut em| {
        em.insert(Name::new("Updated"));
    });
}
```

## Testing

```bash
cargo test -p tonarack-common -j 4 -- --test-threads=2
cargo test --doc -p tonarack-common -j 4 -- --test-threads=2
```

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](./LICENSE-MIT), [LICENSE-APACHE](./LICENSE-APACHE)).

# Core Module

The **Core Module** is the heart of Tona, defining the fundamental architecture that bridges the Bevy ECS world with the high-performance audio DSP graph.

## Architecture Overview

Tona uses a **split-architecture**:

1.  **Main Thread (Bevy ECS)**: Handles UI, state management, and user interaction.
2.  **Audio Thread**: A real-time, allocation-free DSP thread that processes the audio graph.

The `Core` module provides the glue between these two worlds.

## Key Components

### `AudioModule`

The marker component that identifies an entity as a node in the audio graph.

- **Name**: A human-readable identifier.
- **Entity**: The Bevy entity ID maps directly to the `NodeId` in the DSP graph.

### Ports & Wiring

Nodes connect via **Ports**.

- **`InputPort`**: Receives data.
- **`OutputPort`**: Sends data.
- **Wire**: A component representing a connection between two ports. The `wiring` system automatically synchronizes these ECS components with the DSP graph topology.

### `TonaRackModule` Trait

Every module (e.g., `GainModule`, `PolySynthModule`) implements this trait to define:

- **UI**: How the module looks (spawning widgets).
- **DSP**: How to spawn the underlying `GraphNode`.
- **State**: The default state component (e.g., `GainState`).

## Data Flow

1.  **User Interaction**: User tweaks a knob in the UI.
2.  **State Update**: The Bevy system updates the module's State component (e.g., `GainState.gain`).
3.  **Sync System**: A specific system (e.g., `sync_gain_state`) detects the change and sends a `GraphMessage` to the audio thread via a lock-free queue.
4.  **DSP Processing**: The `GraphNode` on the audio thread receives the message and updates its internal parameters for the next audio block.

## Inputs

- None

## Outputs

- None

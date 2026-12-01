# CLAP Host Module

The **CLAP Host Module** integrates the [CLAP (Clever Audio Plugin)](https://cleveraudio.org/) standard into Tona, allowing you to load and use third-party synthesizers and effects.

## Usage Guide

### Loading a Plugin

1.  Spawn a **CLAP Host** node in the graph.
2.  Click the **"Load Plugin"** button in the node's UI.
3.  Select a `.clap` (or platform-specific binary like `.dylib`/`.dll`) file from the file picker.
4.  The plugin will load, and its status will update to show the plugin name.

### Parameter Control

Once loaded, the module automatically scans the plugin's parameters and generates a dynamic UI:

- **Sliders**: Adjust parameter values.
- **Automation**: Parameter changes are sent to the audio thread and applied with sample accuracy (dependent on plugin support).

## Technical Implementation

### Hosting Architecture

- **Host Info**: Tona identifies itself as "Tona" to plugins.
- **Threading Model**:
  - **Main Thread**: Handles plugin instantiation, UI generation, and state persistence.
  - **Audio Thread**: Runs the `ClapProcessor`. Audio blocks are adapted to the plugin's expected buffer format.
  - **Events**: MIDI events are converted to CLAP event headers.

### Limitations (Current MVP)

- **GUI**: Custom plugin GUIs (floating windows) are currently **disabled** due to windowing complexity. You must use the generated generic sliders.
- **Safety**: To ensure safety during rapid prototyping, loaded plugin bundles are currently **leaked** (kept alive forever) to prevent potential crashes on unload.
- **Stereo Only**: The host currently sets up a fixed stereo input/output configuration.

## Inputs

- **`midi`**: MIDI events input.

## Outputs

- None

## Parameters

Parameters are dynamically generated based on the loaded plugin.

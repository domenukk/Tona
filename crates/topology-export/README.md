# topology-export

Serializes audio engine graph topologies to JSON for external tooling, debugging, and visualization. Converts the internal `SerializedGraph` representation into a portable format.

## Features

- Exports node definitions, connections, and port metadata to JSON
- Standalone operation — depends only on [`tonband`](../tonband/README.md) (no Bevy)
- Used for DAW session interchange and debug inspection

## Usage

Run the binary to print a sample `SerializedGraph` topology (`SamplerNode -> FilterSelectionNode -> MixerNode -> LimiterNode`) as formatted JSON to stdout:

```bash
cargo run -p topology-export
```

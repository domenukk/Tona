---
name: tools
description: Concise tool catalog for Tona Studio Co-Producer
types:
  - ToolCategory = enum(Workspace, Inspect, Theory, Patch, LiveFx, Verify)

params:
  - category = ToolCategory
---

> {% match category %}
> {% case Workspace %}

- `list_workspace_files()`: List workspace `.tona` paths, line counts, and active `rev`.
- `read_workspace_file(path, start_line, end_line)`: Read numbered lines and AST summary (tracks, `#section`, `song { }`, `mix { }`, `live { }`).
- `get_arrangement_and_mix_summary()`: Inspect tracks, `.device(...)` chains, sections, `song { }`, `mix { }`, and diagnostics.
- `query_module_registry(category, query)`: Query module constructors, `.device(...)` methods, parameters, defaults, and units.
- `propose_workspace_edit(path, base_rev, start_line, end_line, replacement, explanation)`: Format, compile, and dry-run render (`peak_dbfs`, `lufs`, `event_count`) to stage a verified edit.

> {% case Inspect %}

- `search_dsp_modules(query)`: Search DSP modules by keyword (`synth`, `filter`, `reverb`, `drum`, `all`).
- `inspect_studio_graph(code)`: Parse Tona source and return nodes, parameters, connections, and diagnostics.

> {% case Theory %}

- `get_scale_notes(root, scale, octave)`: Return scale and bass notes for `root`, `scale`, `octave`.

> {% case Patch %}

- `surgical_edit_param(code, target_node, param_name, new_value, unit)`: Update numeric parameter value in place.
- `surgical_edit_track(relative_path, track_source, start_byte, end_byte, replacement_text)`: Replace byte span in track file.

> {% case LiveFx %}

- `render_ab_audition_diff(before_source, after_source, start_beat)`: Render 2-bar A/B audition diff.

> {% case Verify %}

- `lint_mix_topology(code)`: Lint routing and mix processing budget (`W008`–`W015`: unkeyed sidechain, serial limiters, stacked `2.5–3.3khz` notches, over-wide bus, double mastering).
- `compile_tonalang(code)`: Compile Tona source and return syntax/routing diagnostics.
- `submit_composition(summary, thought, explanation, code)`: Verify zero compile errors and record composition.

> {% /match %}

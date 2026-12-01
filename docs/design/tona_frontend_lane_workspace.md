# Studio = Tona Frontend: Lane Files, Rust-Owned Logic, Dynamic Modules, Multi-User

Status: target design for `TODO.md` milestone `M13`. Extends
[`multi_file_modular_tonalang_workspace.md`](./multi_file_modular_tonalang_workspace.md),
[`core_sync_persistence.md`](./core_sync_persistence.md) and
[`realtime_collaboration_presence_comments_and_agent.md`](./realtime_collaboration_presence_comments_and_agent.md).
Normative syntax lives in [`crates/tonalang/SPEC.md`](../../crates/tonalang/SPEC.md).

## 1. Principle

The studio UI is a view and an editor for a Tona workspace. Nothing else.

- The workspace (a set of `.tona` files) is the only saved project state.
- Every UI gesture is a typed intent. Rust lowers it to the smallest canonical text edit,
  checks it (`compile` has 0 errors, `tona_fmt(x) == x`), applies it, and returns the new
  workspace revision plus derived view slices.
- Every text edit (typed by hand, by an AI agent, or by a remote peer) is recompiled in Rust
  and produces the same view slices. The UI redraws from slices; it never derives model data.
- Dart holds no business logic: no source parsing, no `RegExp`, no clip/device/param
  derivation, no file lists, no fallback track names, no hardcoded module or parameter lists.

## 2. Workspace layout: one lane = one file

```
main.tona              settings, `use` lines, buses/returns, master, global markers + loop
tracks/<track>.tona    one timeline lane: instrument + device chain, mix row, section parts,
                     song rows and lanes for this track only
```

`tracks/bass.tona`:

```tona
bass = Saw(cutoff: 320.hz, decay: 220.ms)
    .lpf(1.2.khz, res: 0.4)
    .tape(0.25)

mix {
    bass  -4.db  pan: -0.1
}

#intro {
    bass [C2 _ C2 _  Eb2 _ G2 _]
}

#drop {
    bass [C2 C2 Eb2 C2  F2 F2 G2 Bb1]
    bass.cutoff 300.hz -> 1.8.khz over 4.bars
}

song {
    bass  5  #drop  from: 2.beats
    bass.cutoff  5: 320.hz  9: 1.8.khz
}
```

`main.tona`:

```tona
bpm: 128
root: C3
scale: #minor

use "tracks/kick.tona"
use "tracks/bass.tona"

space = Bus().reverb(room: 0.9)

#intro 4.bars { }
#drop 4.bars { }

song {
    #intro
    #drop x2
    marker 5 "Drop"
    loop 5..9
}
```

Rules (SPEC §13, §17 updated by `M13.1`):

1. Section lengths are declared once (normally in `main.tona`); lane files add parts with
   length-less headers (`#drop { ... }`). Conflicting lengths are an error (exists:
   `DuplicateSectionLength`).
2. `song { }` and `mix { }` may appear in every file. The compiler merges them. A song
   track row or lane in file F may only target tracks declared in F (new diagnostic
   `SongRowOutsideOwningFile`); section rows, markers and `loop` are only allowed in
   `main.tona` (`SongStructureOutsideMain`). A mix row may only appear once per channel
   across the workspace (`DuplicateMixRow`).
3. Ownership map: every track, device, section part, song row, lane point and mix row has
   exactly one owning `(file, byte span)`. The lens exposes it, so every intent knows which
   file to edit and every UI element knows which file/line it maps to.
4. Single-file projects stay valid. The first lane-level gesture on a single-file project
   (or the explicit "Split into lane files" action) runs the lossless Rust migration
   `explode_into_lane_files(main_source) -> Workspace` once, as one undo step. Joining back is
   `join_lane_files(workspace) -> String`. Both are round-trip tested
   (render(join(explode(s))) == render(s)).

## 3. Gesture -> file edit table (all in Rust)

| Gesture                                              | Edit                                                                                                                                                                       |
| ---------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Add lane (track)                                     | create `tracks/<name>.tona` with `<name> = <Constructor>()` from the module registry, insert `use "tracks/<name>.tona"` in `main.tona` (sorted with the other `use` lines) |
| Rename lane                                          | rename binding + every reference across all files, rename file, update `use` line                                                                                          |
| Delete lane                                          | remove file and `use` line, remove references (sends, duck targets, shader reads)                                                                                          |
| Reorder lanes                                        | reorder `use` lines (lane order = `use` order)                                                                                                                             |
| Insert/remove/reorder/bypass device                  | edit the device chain in the lane file                                                                                                                                     |
| Turn knob / pick enum / toggle                       | set, insert or remove that named argument in the owning call (§5)                                                                                                          |
| Move/trim/split/duplicate/delete/fade/gain/mute clip | edit that track's song rows in its lane file (SPEC §19 table)                                                                                                              |
| Draw automation                                      | edit that lane's points in the owning lane file                                                                                                                            |
| Fader/pan/send/mute                                  | edit the lane file's `mix` row                                                                                                                                             |
| Section add/rename/resize, marker, loop, tempo       | edit `main.tona`                                                                                                                                                           |
| Edit text in any tab                                 | replace that file's text; Rust recompiles the whole workspace                                                                                                              |

Every response carries `workspace_rev`, the changed files (full text, small) and changed
view slices. Dart replaces its file mirror wholesale; tabs are exactly the Rust file list.

## 4. Text -> UI

Any file change (local typing, AI patch, remote peer, `jj` checkout) goes through
`compile_full_workspace` and produces: lanes (from `use` order), devices per lane with
parameter values and spans, clips per lane (from song rows + section parts), lanes,
mix rows, sections, markers, diagnostics with `(file, line, col)`. If the workspace has
errors, the last good slices stay on screen and the last good graph keeps playing
(SPEC §20.1); diagnostics are shown in the offending file tab.

## 5. Dynamic modules (no hardcoded module or parameter lists)

- The module catalog is generated from `tonband`'s `ModuleRegistry` / `NodeDefinition`
  at runtime: constructor name, aliases, category, ports, and every parameter with
  `name`, `aliases`, `kind` (`Number{min,max,default,unit,scale}`, `Enum{tags}`,
  `Bool`, `Path{kind}`), positional order and docs.
- Device cards render every parameter kind generically: knob (number), tag pills (enum),
  toggle (bool), picker (path). No `take(6)` cap; cards page or scroll.
- `SetDeviceParam { track, device_slot, param: ParamName, value }` addresses parameters by
  registry name. Rust sets the argument if present, inserts `name: value.unit` (canonical
  unit/format) if absent, and removes it on `ResetDeviceParam` when equal to the default.
- The Tona layer forwards unknown-but-registered parameters straight to the module
  (`is_valid_module_parameter`) instead of keeping its own lists. Family alias tables
  (e.g. stem `"drums" => ["kick", "snare", ...]`) are deleted; ownership comes from files.
- Live drags call `set_node_parameter(track.device, param, value)` on the realtime engine
  (no text edit); release commits one `SetDeviceParam`.

## 6. Multi-user and multi-machine

- The collab session holds the whole workspace (`BTreeMap<path, source>` + `workspace_rev`).
  Every op carries `relative_path`, `base_rev` and a UTF-8 span; OT rebases per file.
  Intents are lowered on the server (authoritative `SessionActor`), so two peers editing
  different lane files never conflict, and edits in one file rebase only against that file.
- `jj` commits snapshot the whole tree (all files). Diffs and restore work per file.
- Offline: the outbox stores ops with `relative_path`; reconnect rebases per file (MC.8).
- Presence frames (ephemeral, 30 Hz, never persisted) carry `file`, `cursor`, `selection`,
  and a typed focus: `Lane(track)`, `Device(track, slot)`, `Param(track, slot, name)`,
  `Clip(track, start)`, `Section(tag)`, `PatternStep(track, section, step)`.
- Highlighting, driven only by presence + recent remote ops (fade after 3 s):
  - code editor: peer-coloured cursor/selection and recently edited line ranges in the
    matching file tab; tab badge with peer avatars for files others are in;
  - timeline: peer-coloured outline on the lane header and on the focused clip;
  - device rack: peer-coloured outline on the device card and ghost arc on the knob;
  - pattern editors: peer cell highlight.
    Mapping from focus to UI element and to `(file, span)` comes from the Rust ownership map.
- Soft locks: an optional per-lane `@owner` lock (M8.5 roles) rejects remote ops on that
  lane file with `Reject{PermissionDenied}`; the UI shows a lock badge on the lane.

## 7. Tests that prove it (M13.7)

- Rust: add lane -> file + `use` line; move clip on lane -> only that lane file's song row
  changes; knob on a parameter absent from the source inserts it, reset removes it; enum
  and bool params; explode/join round trip renders identically; two clients editing
  different lane files converge; presence focus round trips.
- Flutter (mounted app, real FFI): add lane creates tab `tracks/<name>.tona` and a lane;
  dragging a clip changes the text in that tab; typing a new song row in the tab moves the
  clip on the timeline; remote peer focus highlights lane, clip, device card and code line.

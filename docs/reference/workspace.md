# Multi-file workspaces

Moved from `crates/tonalang/SPEC.md` §17.1. The language reference keeps only the summary; this page holds the full rules.

## One lane = one `tracks/<track>.tona` file

A lane file:

- declares `<track> = Constructor(...).device(...)` and any lane-local helper values or routing (`kick.duck(bass, ...)`),
- holds the lane's mixer strip row inside `mix { <track> ... }`,
- holds the lane's patterns and parameter ramps inside length-less `#section { <track> [...] }` blocks (section lengths are declared once in `main.tona`, e.g. `#intro 4bars { }`; a second explicit length for the same `#section` in another file emits `DuplicateSectionLength`, even if both lengths match), and
- holds the lane's arrangement clip rows, rest rows and `<track>.*` automation lanes inside `song { ... }`.

## Merging and ownership diagnostics (`workspace::composition`, `workspace::ownership`)

The workspace compiler merges `#section`, `mix { }` and `song { }` blocks across `main.tona` and every `use`d lane file, so a multi-file workspace renders the same audio as the joined single file.

| Code                       | Reported when                                                                                       |
| -------------------------- | --------------------------------------------------------------------------------------------------- |
| `SongRowOutsideOwningFile` | A `song` track row, rest row or parameter lane in one file targets a track declared in another file |
| `SongStructureOutsideMain` | A `song` section row, `marker`, `loop` row or `bpm` / `meter` lane appears outside `main.tona`        |
| `DuplicateMixRow`          | More than one `mix { }` row across the workspace targets the same channel                           |
| `DuplicateSectionLength`   | More than one file in the workspace declares an explicit length on the same `#section`              |

## Split and join (`workspace::lanes`)

Single-file projects stay valid. `explode_into_lane_files(main_source)` splits a single `main.tona` into `main.tona` plus `tracks/<track>.tona` lane files, and `join_lane_files(workspace)` joins them back into one canonical `main.tona` that renders the same audio.

# How the studio edits `.tona` files

Moved from `crates/tonalang/SPEC.md` §19. The language reference keeps only the rule; this page holds the details.

## Edits are always valid

The Flutter UI never builds, concatenates or regex-replaces `.tona` source text. Every gesture sends a typed `StudioIntent` to the Rust core. Before an edit is written to the workspace or the op-log, the core checks:

1. `tonalang::compile(&new_source)` reports no `SEVERITY_ERROR` diagnostics.
2. `tona_fmt(&new_source) == new_source` (the formatter leaves it unchanged).

If either check fails, the edit is rejected and rolled back, so a gesture can never break the file.

## Identity

Tracks by name; devices by `track.device[#n]`; parameters by path; sections by tag; section rows by position; clips by `(track, start)` (unique, since clips on a track never overlap); lane points by `(lane, position)`; markers by position. Every intent carries the base revision; edits against a changed span are rejected.

## Ownership map (`OwnershipMap` / `OwnedElement`)

Every workspace element — `Track { track }`, `Device { track, slot }`, `Section { section }`, `SectionPart { track, section }`, `SongRow { track, start }`, `LanePoint { target, pos }`, `MixRow { channel }`, `Marker { pos }` and `Loop` — has one owning `(path, start_byte, end_byte, line, col)` resolved by `TonaWorkspace::ownership_map()` / `build_ownership_map`. Lane gestures edit the owning `tracks/<track>.tona` file; section headers, markers, the loop region and global tempo edits change `main.tona`; adding, renaming, deleting or reordering a lane updates `tracks/<track>.tona` and the `use "tracks/<track>.tona"` lines in `main.tona`.

## Gesture to edit

| Gesture                                      | Edit                                                                                                                           |
| -------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------ |
| First timeline edit in a file without `song` | Insert `song { #intro  #verse ... }` listing the sections in order, then apply the edit                                        |
| Move a section on the ruler                  | Set or change that row's position                                                                                              |
| Move a clip                                  | Change the track row's position; add a track row if the clip came from a section row                                           |
| Resize a clip                                | End: set `dur:` (removed when equal to the content length). Start: change position and `from:` together                        |
| Split a clip at bar 33                       | One row becomes two: `bass 25 #drop dur: 8bars` and `bass 33 #drop from: 8bars`                                                |
| Duplicate / paste                            | Insert one track row at the target position                                                                                    |
| Delete a clip                                | Remove the track row, or write a rest row `bass 41 _` if the clip came from a section row                                      |
| Fade / gain / mute / rename / colour         | Set or remove `fade_in:` `fade_out:` `gain:` `mute` `name:` `color:` on that row                                               |
| Add a marker / set the loop brace            | `marker 33 "Vocals in"` / `loop 49..57` (replaces the existing loop row)                                                       |
| Draw automation / tempo change               | Add, move or remove `position: value` points in that lane (`bpm  65: 132 #step`)                                               |
| Turn a knob                                  | Change the argument in the device call; insert it if absent; remove it on reset                                                |
| Insert / remove / reorder / bypass a device  | Insert, delete or move one `.device(...)` line; add or remove `bypass: true`                                                   |
| Fader, pan, send; mute or colour (single or batch) | Change that column in the track's `mix` row (or each selected track's `mix` row for batch mute/colour); add the row if missing (`solo` stays live session state) |
| Add a track                                  | Insert `name = Constructor()` in the track group (and a `mix` row when a value is set)                                         |
| Rename / delete (single or batch) / reorder a track | Rename the binding and every reference / remove the declaration(s), patterns, rows, lanes, references and emptied folder `Bus(...)` / move the `mix` row |
| Group / add to / remove from / ungroup tracks | Write or update `bus = Bus(a, b, ...)` (co-locating `mix` rows) / remove one child / dissolve the `Bus(...)` keeping children  |
| Unmute all tracks                            | Remove `mute` across every muted `mix` row in one atomic edit (`clear all solos` clears live session solo state)               |
| Toggle a step / draw notes                   | Replace the step tokens inside that pattern's brackets (using `_` for rests)                                                   |
| Add / rename / resize a section              | Insert `#name 8bars { }` / rename the tag and its uses / change the length                                                     |
| Create a section variation                   | Insert `#name_b 8bars < #name { }` after `#name` (and schedule `#name_b` after `#name` in `song` when present)                 |
| Record a performance                         | SPEC §16.3                                                                                                                     |

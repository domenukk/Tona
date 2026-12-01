//! Showcase scene for VUT's optional `CommonMark` / GFM & `md-tmpl` renderer
//! (`13_markdown_and_md_tmpl.png`, `--mode markdown`).

use bevy::prelude::*;
#[cfg(feature = "md-tmpl")]
use serde::Serialize;
use vut::{AppBar, GlassSurface, ThemedStyle, VutEnvironment, Widget};

#[cfg(feature = "markdown")]
const DOCS_MARKDOWN: &str = r"# VUT Markdown & Codex Engine

Token-styled CommonMark + GFM rendered directly on `bevy_ui` with **bold**, *italic*, `inline_code`, and interactive [Documentation](https://github.com/domenukk/vibevy) actions.

> [!TIP]
> Opt-in via `features = [&quot;markdown&quot;]` or `features = [&quot;md-tmpl&quot;]` — games that skip Markdown pay **0 bytes** of binary size.

- [x] Headings (`H1`-`H6`), GitHub alerts & blockquotes
- [x] GFM pipe tables, task checklists & copyable code blocks
- [x] Full `AccessKit` heading, list, table & button semantics

| Feature Flag | Crate | `#![no_std]` |
| :--- | :--- | ---: |
| `markdown` | `vut-core` + `pulldown-cmark` | IR only |
| `md-tmpl` | `vut-core` + `md-tmpl-core` | Full |

```rust
let view = MarkdownView::from_md_tmpl_typed(src, &params)?;
```
";

#[cfg(feature = "md-tmpl")]
const MISSION_BRIEF_TMPL: &str = r"---
name: mission_brief
description: Typed mission briefing with prompt-injection-safe string sanitization
types:
  - Priority = enum(Routine, High, Critical)

params:
  - sector = str
  - priority = Priority
  - objectives = list(title = str, done = bool)
---

## Sector: {{ sector }}

Priority: **{{ kind(priority) }}**

> {% for obj in objectives %}

> {% if obj.done %}

- [x] {{ obj.title }}

> {% else %}

- [ ] {{ obj.title }}

> {% /if %}

> {% /for %}
";

#[cfg(feature = "md-tmpl")]
#[derive(Serialize)]
struct ObjectiveItem<'a> {
    title: &'a str,
    done: bool,
}

#[cfg(feature = "md-tmpl")]
#[derive(Serialize)]
struct MissionParams<'a> {
    sector: &'a str,
    priority: &'a str,
    objectives: Vec<ObjectiveItem<'a>>,
}

/// Spawns a 2-column showcase of `CommonMark`/GFM rendering and live `md-tmpl` schema + rendering.
pub fn spawn_markdown_and_md_tmpl_scene(commands: &mut Commands, camera: Entity) {
    let env = VutEnvironment::default();

    let root = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(16.0)),
                row_gap: Val::Px(12.0),
                ..default()
            },
            UiTargetCamera(camera),
        ))
        .id();

    commands.entity(root).with_children(|col| {
        AppBar::new("Markdown & md-tmpl Renderer")
            .subtitle(
                "Optional CommonMark/GFM (pulldown-cmark) + #![no_std] typed md-tmpl templates",
            )
            .frosted(true)
            .spawn(col, &env);

        col.spawn(Node {
            flex_direction: FlexDirection::Row,
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            column_gap: Val::Px(14.0),
            align_items: AlignItems::FlexStart,
            ..default()
        })
        .with_children(|grid| {
            // Left column: Full CommonMark + GFM Markdown document
            grid.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    flex_basis: Val::Px(0.0),
                    padding: UiRect::all(Val::Px(16.0)),
                    row_gap: Val::Px(10.0),
                    ..default()
                },
                ThemedStyle::glass(2),
                GlassSurface::frosted(2),
            ))
            .with_children(|left| {
                #[cfg(feature = "markdown")]
                {
                    let clean_md = DOCS_MARKDOWN.replace("&quot;", "\"");
                    vut::MarkdownView::new(clean_md)
                        .label("VUT Markdown Feature Showcase")
                        .spawn(left, &env);
                }
                #[cfg(not(feature = "markdown"))]
                {
                    left.spawn(Text::new("Enable --features markdown,md-tmpl"));
                }
            });

            // Right column: Top = Unbound .tmpl.md schema preview, Bottom = Live typed render
            grid.spawn(Node {
                flex_direction: FlexDirection::Column,
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                row_gap: Val::Px(12.0),
                ..default()
            })
            .with_children(|right| {
                #[cfg(feature = "md-tmpl")]
                {
                    right
                        .spawn((
                            Node {
                                flex_direction: FlexDirection::Column,
                                width: Val::Percent(100.0),
                                padding: UiRect::all(Val::Px(14.0)),
                                row_gap: Val::Px(8.0),
                                ..default()
                            },
                            ThemedStyle::glass(2),
                            GlassSurface::frosted(2),
                        ))
                        .with_children(|top| {
                            match vut::MarkdownView::from_md_tmpl_preview(MISSION_BRIEF_TMPL) {
                                Ok(preview) => {
                                    preview.compact(true).spawn(top, &env);
                                }
                                Err(err) => {
                                    eprintln!("md-tmpl preview error: {err}");
                                    top.spawn(Text::new(format!("Preview error: {err}")));
                                }
                            }
                        });

                    right
                        .spawn((
                            Node {
                                flex_direction: FlexDirection::Column,
                                width: Val::Percent(100.0),
                                padding: UiRect::all(Val::Px(14.0)),
                                row_gap: Val::Px(8.0),
                                ..default()
                            },
                            ThemedStyle::glass(2),
                            GlassSurface::frosted(2),
                        ))
                        .with_children(|bot| {
                            let params = MissionParams {
                                sector: "Harbor Relay 04",
                                priority: "Critical",
                                objectives: vec![
                                    ObjectiveItem {
                                        title: "Calibrate Dual-Kawase backdrop blur",
                                        done: true,
                                    },
                                    ObjectiveItem {
                                        title: "Verify AccessKit heading & table roles",
                                        done: true,
                                    },
                                    ObjectiveItem {
                                        title: "Deploy beacon optics to coastal sector",
                                        done: false,
                                    },
                                ],
                            };
                            match vut::MarkdownView::from_md_tmpl_typed(MISSION_BRIEF_TMPL, &params)
                            {
                                Ok(rendered) => {
                                    rendered.compact(true).spawn(bot, &env);
                                }
                                Err(err) => {
                                    eprintln!("md-tmpl render error: {err}");
                                    bot.spawn(Text::new(format!("Render error: {err}")));
                                }
                            }
                        });
                }
                #[cfg(not(feature = "md-tmpl"))]
                {
                    right.spawn(Text::new("Enable --features md-tmpl"));
                }
            });
        });
    });
}

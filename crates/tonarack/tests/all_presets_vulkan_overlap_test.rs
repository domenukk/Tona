//! Live Vulkan 43-preset visual, centering, knob-diversity, framing, and zero-overlap gate.
//!
//! Runs in its own process because `winit` allows a single `EventLoop` per process.
//! When `TONARACK_PRESET_GALLERY_DIR` is set, saves a PNG screenshot of every single preset!
#![cfg(not(target_os = "macos"))]

use std::{collections::BTreeSet, path::PathBuf};

use bevy::{
    ecs::system::SystemParam,
    prelude::*,
    render::view::screenshot::{Screenshot, ScreenshotCaptured},
    window::{PresentMode, WindowMode, WindowResolution},
};
use tonarack::{
    core::module::ModuleTypeComponent,
    ui::{
        library::{LoadPresetEvent, Preset},
        widgets::{
            expansion::ParameterItem,
            knob::{Knob, KnobLabelText, KnobValueText},
            node::{NodeContent, NodeViewport},
        },
    },
};

const WINDOW_W: u32 = 1600;
const WINDOW_H: u32 = 900;
const CARD_OVERLAP_TOLERANCE_PX: f32 = 2.5;
const KNOB_CENTER_TOLERANCE_PX: f32 = 2.0;
const PRESET_SETTLE_FRAMES: u32 = 22;

#[derive(Resource, Default)]
struct AllPresetsSweep {
    idx: usize,
    frame_in_preset: u32,
    awaiting_capture: bool,
    checked_count: usize,
    max_knob_val_dx: f32,
    max_knob_val_dy: f32,
    max_knob_lbl_dx: f32,
    eurorack_knob_counts: BTreeSet<usize>,
    min_zoom_seen: f32,
    failures: Vec<String>,
}

fn preset_gallery_dir() -> Option<PathBuf> {
    std::env::var_os("TONARACK_PRESET_GALLERY_DIR").map(PathBuf::from)
}

fn slugify_preset_name(preset: Preset) -> String {
    let raw = format!("{preset:?}");
    let mut out = String::with_capacity(raw.len() + 4);
    for (i, ch) in raw.chars().enumerate() {
        if ch.is_ascii_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(ch.to_ascii_lowercase());
    }
    out
}

#[test]
fn test_all_presets_live_vulkan_zero_card_overlaps() {
    if std::env::var_os("DISPLAY").is_none() {
        println!("Skipping 43-preset Vulkan gallery & overlap audit because DISPLAY is unset");
        return;
    }
    if let Some(dir) = preset_gallery_dir() {
        std::fs::create_dir_all(&dir).expect("create preset gallery dir");
    }
    // SAFETY: Set prior to Bevy App creation on this test process.
    unsafe {
        std::env::set_var("WINIT_UNIX_BACKEND", "x11");
        std::env::set_var("WINIT_X11_ANY_THREAD", "1");
        std::env::remove_var("TONARACK_HEADLESS");
        std::env::remove_var("TONARACK_RECORD_AUDIO_PATH");
        std::env::set_var("TONARACK_INITIAL_PRESET", "Empty");
        std::env::set_var("TONARACK_NO_CPAL", "1");
    }

    let mut app = App::new();
    let mut registry = tonarack::core::module::ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    for module in registry.modules.values() {
        module.register_metadata();
        module.plugin(&mut app);
    }
    app.insert_resource(registry);
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Tona 43-Preset Visual & Centering Audit".into(),
                    resolution: WindowResolution::new(WINDOW_W, WINDOW_H)
                        .with_scale_factor_override(1.0),
                    present_mode: PresentMode::AutoNoVsync,
                    mode: WindowMode::Windowed,
                    ..default()
                }),
                ..default()
            })
            .set(ImagePlugin::default_nearest())
            .set(bevy::winit::WinitPlugin {
                run_on_any_thread: true,
            }),
    );
    app.add_plugins(tonarack::GamePlugin);
    app.add_plugins(tonarack::audio::backend::CpalBackendPlugin);
    app.insert_resource(AllPresetsSweep {
        min_zoom_seen: 10.0,
        ..default()
    });
    app.add_systems(Update, drive_all_presets_overlap_sweep);
    app.add_observer(on_preset_screenshot_captured);
    app.run();
}

#[derive(SystemParam)]
struct PresetAuditQueries<'w, 's> {
    ui_scale: Option<Res<'w, UiScale>>,
    children: Query<'w, 's, &'static Children>,
    viewports: Query<
        'w,
        's,
        (
            Entity,
            &'static ModuleTypeComponent,
            &'static bevy::ui::UiGlobalTransform,
            &'static ComputedNode,
        ),
        With<NodeViewport>,
    >,
    contents: Query<
        'w,
        's,
        (&'static bevy::ui::UiGlobalTransform, &'static ComputedNode),
        With<NodeContent>,
    >,
    param_items: Query<'w, 's, (&'static Node, &'static ComputedNode), With<ParameterItem>>,
    knobs: Query<'w, 's, (&'static bevy::ui::UiGlobalTransform, &'static ComputedNode), With<Knob>>,
    val_texts: Query<
        'w,
        's,
        (
            &'static KnobValueText,
            &'static bevy::ui::UiGlobalTransform,
            &'static ComputedNode,
        ),
    >,
    lbl_texts: Query<
        'w,
        's,
        (&'static bevy::ui::UiGlobalTransform, &'static ComputedNode),
        With<KnobLabelText>,
    >,
}

fn collect_subtree(start: Entity, children_q: &Query<&Children>, out: &mut Vec<Entity>) {
    out.clear();
    let mut stack = vec![start];
    while let Some(cur) = stack.pop() {
        out.push(cur);
        if let Ok(ch) = children_q.get(cur) {
            stack.extend(ch.iter());
        }
    }
}

fn find_first_in_query<'w, 's, D, F>(
    entities: &[Entity],
    query: &'w Query<'w, 's, D, F>,
    component_name: &str,
) -> Option<bevy::ecs::query::ROQueryItem<'w, 's, D>>
where
    D: bevy::ecs::query::QueryData,
    F: bevy::ecs::query::QueryFilter,
{
    for &ent in entities {
        match query.get(ent) {
            Ok(item) => return Some(item),
            Err(err) => trace!("Descendant {ent:?} is not {component_name}: {err}"),
        }
    }
    None
}

fn audit_current_preset(preset: Preset, sweep: &mut AllPresetsSweep, q: &PresetAuditQueries) {
    let zoom = q.ui_scale.as_ref().map_or(1.0, |s| s.0);
    sweep.min_zoom_seen = sweep.min_zoom_seen.min(zoom);

    let rects: Vec<(Entity, &str, Vec2, Vec2)> = q
        .viewports
        .iter()
        .map(|(ent, mt, ugt, cn)| (ent, mt.0.as_str(), ugt.translation, cn.size()))
        .filter(|(_, _, _, sz)| sz.x > 4.0 && sz.y > 4.0)
        .collect();
    if rects.is_empty() {
        sweep.failures.push(format!(
            "EMPTY [{preset:?}]: zero rendered NodeViewport cards!"
        ));
        return;
    }

    // 1. Card-vs-card AABB non-overlap check
    for i in 0..rects.len() {
        for j in (i + 1)..rects.len() {
            let (_, na, ca, sa) = rects[i];
            let (_, nb, cb, sb) = rects[j];
            let ox = f32::midpoint(sa.x, sb.x) - (ca.x - cb.x).abs();
            let oy = f32::midpoint(sa.y, sb.y) - (ca.y - cb.y).abs();
            if ox > CARD_OVERLAP_TOLERANCE_PX && oy > CARD_OVERLAP_TOLERANCE_PX {
                let msg = format!(
                    "OVERLAP [{preset:?}]: {na} ({sa:.0?}) <-> {nb} ({sb:.0?}) = ({ox:.1}x{oy:.1}px)"
                );
                println!("{msg}");
                sweep.failures.push(msg);
            }
        }
    }

    // 2. Knob value-in-dial centering + label centering + module knob-count diversity
    let mut desc = Vec::new();
    let mut item_desc = Vec::new();
    for &(vp_ent, mod_name, vp_center, _) in &rects {
        collect_subtree(vp_ent, &q.children, &mut desc);
        let mut visible_knob_count = 0usize;
        for &e in &desc {
            let Ok((item_node, item_cn)) = q.param_items.get(e) else {
                continue;
            };
            if item_node.display == Display::None || item_cn.size().x <= 2.0 {
                continue;
            }
            collect_subtree(e, &q.children, &mut item_desc);
            let dial = find_first_in_query(&item_desc, &q.knobs, "Knob");
            let lbl = find_first_in_query(&item_desc, &q.lbl_texts, "KnobLabelText");
            if let Some((dial_ugt, dial_cn)) = dial
                && dial_cn.size().x > 4.0
            {
                visible_knob_count += 1;
                if let Some((_, val_ugt, val_cn)) =
                    find_first_in_query(&item_desc, &q.val_texts, "KnobValueText")
                    && val_cn.size().x > 1.0
                {
                    let dx = (val_ugt.translation.x - dial_ugt.translation.x).abs();
                    let dy = (val_ugt.translation.y - dial_ugt.translation.y).abs();
                    sweep.max_knob_val_dx = sweep.max_knob_val_dx.max(dx);
                    sweep.max_knob_val_dy = sweep.max_knob_val_dy.max(dy);
                    if dx > KNOB_CENTER_TOLERANCE_PX || dy > KNOB_CENTER_TOLERANCE_PX + 1.0 {
                        sweep.failures.push(format!(
                            "UNCENTERED_VALUE [{preset:?}/{mod_name}]: val={:.1?} dial={:.1?} (dx={dx:.2}, dy={dy:.2})",
                            val_ugt.translation, dial_ugt.translation
                        ));
                    }
                }
                if let Some((lbl_ugt, lbl_cn)) = lbl
                    && lbl_cn.size().x > 1.0
                {
                    let dx = (lbl_ugt.translation.x - dial_ugt.translation.x).abs();
                    sweep.max_knob_lbl_dx = sweep.max_knob_lbl_dx.max(dx);
                    if dx > KNOB_CENTER_TOLERANCE_PX {
                        sweep.failures.push(format!(
                            "UNCENTERED_LABEL [{preset:?}/{mod_name}]: lbl={:.1?} dial={:.1?} (dx={dx:.2})",
                            lbl_ugt.translation, dial_ugt.translation
                        ));
                    }
                }
            }
        }
        if preset == Preset::EurorackVibes {
            sweep.eurorack_knob_counts.insert(visible_knob_count);
            if matches!(
                mod_name,
                "Envelope" | "Wavetable" | "Poly Synth" | "Output" | "Limiter" | "LFO"
            ) && let Some((cont_ugt, _)) = find_first_in_query(&desc, &q.contents, "NodeContent")
            {
                let card_dx = (cont_ugt.translation.x - vp_center.x).abs();
                if card_dx > 18.0 * zoom {
                    sweep.failures.push(format!(
                        "OFFCENTER_CARD_CONTENT [{preset:?}/{mod_name}]: content_x={:.1} card_x={:.1} (dx={card_dx:.1})",
                        cont_ugt.translation.x, vp_center.x
                    ));
                }
            }
        }
    }
}

fn on_preset_screenshot_captured(
    trigger: On<ScreenshotCaptured>,
    mut sweep: ResMut<AllPresetsSweep>,
) {
    if !sweep.awaiting_capture {
        return;
    }
    if let Some(dir) = preset_gallery_dir()
        && sweep.idx < Preset::ALL_PRESETS.len()
    {
        let preset = Preset::ALL_PRESETS[sweep.idx];
        let img = trigger
            .event()
            .image
            .clone()
            .try_into_dynamic()
            .expect("convert preset screenshot");
        let filename = format!(
            "preset_{:02}_{}.png",
            sweep.checked_count,
            slugify_preset_name(preset)
        );
        img.save(dir.join(filename)).expect("save preset PNG");
    }
    sweep.awaiting_capture = false;
    sweep.idx += 1;
    sweep.frame_in_preset = 0;
}

fn drive_all_presets_overlap_sweep(
    mut commands: Commands,
    mut sweep: ResMut<AllPresetsSweep>,
    mut loader: MessageWriter<LoadPresetEvent>,
    audit_q: PresetAuditQueries,
    mut exit: MessageWriter<AppExit>,
) {
    if sweep.awaiting_capture {
        return;
    }
    while sweep.idx < Preset::ALL_PRESETS.len() && Preset::ALL_PRESETS[sweep.idx] == Preset::Empty {
        sweep.idx += 1;
    }
    if sweep.idx >= Preset::ALL_PRESETS.len() {
        println!(
            "ALL_PRESETS_AUDIT checked={} overlaps_or_errors={} max_val_dx={:.3}px max_val_dy={:.3}px max_lbl_dx={:.3}px min_zoom={:.3} eurorack_knob_counts={:?}",
            sweep.checked_count,
            sweep.failures.len(),
            sweep.max_knob_val_dx,
            sweep.max_knob_val_dy,
            sweep.max_knob_lbl_dx,
            sweep.min_zoom_seen,
            sweep.eurorack_knob_counts,
        );
        assert!(
            sweep.eurorack_knob_counts.len() >= 4,
            "Expected diverse collapsed knob counts (0, 2, 3, 4) across modules, got {:?}",
            sweep.eurorack_knob_counts
        );
        assert!(
            sweep.failures.is_empty(),
            "Found {} preset visual/centering/overlap failures across {} presets:\n{}",
            sweep.failures.len(),
            sweep.checked_count,
            sweep.failures.join("\n")
        );
        exit.write(AppExit::Success);
        return;
    }
    let preset = Preset::ALL_PRESETS[sweep.idx];
    if sweep.frame_in_preset == 0 {
        loader.write(LoadPresetEvent(preset));
    }
    sweep.frame_in_preset += 1;
    if sweep.frame_in_preset >= PRESET_SETTLE_FRAMES {
        sweep.checked_count += 1;
        audit_current_preset(preset, &mut sweep, &audit_q);
        if preset_gallery_dir().is_some() {
            commands.spawn(Screenshot::primary_window());
            sweep.awaiting_capture = true;
        } else {
            sweep.idx += 1;
            sweep.frame_in_preset = 0;
        }
    }
}

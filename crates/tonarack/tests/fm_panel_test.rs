//! Verification tests for the redesigned, tabbed, preset-driven `TonaRack` FM Synth panel.

use audio_engine::modules::fm::{FM_FACTORY_PRESETS, FmPresetCategory};
use bevy::prelude::*;
use tonarack::{
    audio::graph::NodeId,
    core::{events::AppEvent, module::TonaRackModule},
    modules::fm::FmSynthModule,
    ui::widgets::{
        fm_panel::{
            FmAlgoButton, FmAlgoCaptionText, FmCategoryChip, FmOpRoleBadgeText, FmPanelPlugin,
            FmPanelState, FmPanelTab, FmPresetActionButton, FmPresetListContainer,
            FmPresetRowButton, FmPresetTitleText, FmTabButton, FmTabContent,
        },
        knob::Knob,
    },
};
use vut::Interaction;

fn build_test_app() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_message::<AppEvent>();
    app.add_plugins(FmPanelPlugin);

    let root = app
        .world_mut()
        .spawn((
            NodeId::default(),
            Node::default(),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .id();
    {
        let mut commands = app.world_mut().commands();
        FmSynthModule.build_ui(&mut commands, root);
    }
    app.update();
    (app, root)
}

#[test]
fn fm_panel_defaults_to_clean_single_operator_tab_and_collapsed_preset_list() {
    let (mut app, _root) = build_test_app();

    let mut visible_tabs = Vec::new();
    for (body, node) in app
        .world_mut()
        .query::<(&FmTabContent, &Node)>()
        .iter(app.world())
    {
        if node.display == Display::Flex {
            visible_tabs.push(body.tab);
        }
    }
    assert_eq!(visible_tabs, vec![FmPanelTab::Op1]);

    let list_node = app
        .world_mut()
        .query_filtered::<&Node, With<FmPresetListContainer>>()
        .single(app.world())
        .expect("preset list container exists");
    assert_eq!(list_node.display, Display::None);

    let row_count = app
        .world_mut()
        .query::<&FmPresetRowButton>()
        .iter(app.world())
        .count();
    assert_eq!(row_count, FM_FACTORY_PRESETS.len());
}

#[test]
fn fm_panel_category_filter_and_preset_load_sync_knobs_and_emit_events() {
    let (mut app, _root) = build_test_app();

    // Click the `Pad` category chip
    let pad_chip = app
        .world_mut()
        .query::<(Entity, &FmCategoryChip)>()
        .iter(app.world())
        .find(|(_, c)| c.category == Some(FmPresetCategory::Pad))
        .map(|(e, _)| e)
        .expect("Pad category chip exists");
    *app.world_mut().get_mut::<Interaction>(pad_chip).unwrap() = Interaction::Pressed;
    app.update();

    let state = app
        .world_mut()
        .query::<&FmPanelState>()
        .single(app.world())
        .expect("FmPanelState exists");
    assert_eq!(state.active_category, Some(FmPresetCategory::Pad));
    assert!(state.preset_list_open);

    let visible_pad_rows: Vec<usize> = app
        .world_mut()
        .query::<(&FmPresetRowButton, &Node)>()
        .iter(app.world())
        .filter(|(_, n)| n.display == Display::Flex)
        .map(|(r, _)| r.preset_idx)
        .collect();
    assert_ne!(visible_pad_rows, [] as [usize; 0]);
    for idx in &visible_pad_rows {
        assert_eq!(FM_FACTORY_PRESETS[*idx].category, FmPresetCategory::Pad);
    }

    // Click `Next` to load the first Pad preset
    let next_btn = app
        .world_mut()
        .query::<(Entity, &FmPresetActionButton)>()
        .iter(app.world())
        .find(|(_, a)| **a == FmPresetActionButton::Next)
        .map(|(e, _)| e)
        .expect("Next preset button exists");
    *app.world_mut().get_mut::<Interaction>(next_btn).unwrap() = Interaction::Pressed;
    app.update();

    let expected_preset = &FM_FACTORY_PRESETS[visible_pad_rows[0]];
    let title = app
        .world_mut()
        .query_filtered::<&Text, With<FmPresetTitleText>>()
        .single(app.world())
        .expect("title exists");
    assert!(
        title.0.contains(expected_preset.name),
        "expected preset title '{}' in '{}'",
        expected_preset.name,
        title.0
    );

    let fm_depth_knob = app
        .world_mut()
        .query::<&Knob>()
        .iter(app.world())
        .find(|k| k.param_name == "fm_depth")
        .expect("fm_depth knob exists");
    assert!(
        (fm_depth_knob.value - expected_preset.fm_depth).abs() < 1e-4,
        "fm_depth knob updated to preset value"
    );
}

#[test]
fn fm_panel_algo_and_tab_switching_update_badges_and_visibility() {
    let (mut app, _root) = build_test_app();

    // Select algorithm 4 (index 3: Dual Pair -> carriers 1 and 3)
    let algo_btn = app
        .world_mut()
        .query::<(Entity, &FmAlgoButton)>()
        .iter(app.world())
        .find(|(_, b)| b.algo_idx == 3)
        .map(|(e, _)| e)
        .expect("algo 4 button exists");
    *app.world_mut().get_mut::<Interaction>(algo_btn).unwrap() = Interaction::Pressed;
    app.update();

    let caption = app
        .world_mut()
        .query_filtered::<&Text, With<FmAlgoCaptionText>>()
        .single(app.world())
        .expect("algo caption exists");
    assert!(caption.0.contains("Dual Pair"), "got: {}", caption.0);

    let mut roles = [String::new(), String::new(), String::new(), String::new()];
    for (badge, text) in app
        .world_mut()
        .query::<(&FmOpRoleBadgeText, &Text)>()
        .iter(app.world())
    {
        roles[badge.op_index] = text.0.clone();
    }
    assert_eq!(roles, ["C", "M", "C", "M"]);

    // Switch to Mod tab
    let mod_tab_btn = app
        .world_mut()
        .query::<(Entity, &FmTabButton)>()
        .iter(app.world())
        .find(|(_, b)| b.tab == FmPanelTab::Mod)
        .map(|(e, _)| e)
        .expect("Mod tab button exists");
    *app.world_mut().get_mut::<Interaction>(mod_tab_btn).unwrap() = Interaction::Pressed;
    app.update();

    let visible_tabs: Vec<FmPanelTab> = app
        .world_mut()
        .query::<(&FmTabContent, &Node)>()
        .iter(app.world())
        .filter(|(_, n)| n.display == Display::Flex)
        .map(|(b, _)| b.tab)
        .collect();
    assert_eq!(visible_tabs, vec![FmPanelTab::Mod]);
}

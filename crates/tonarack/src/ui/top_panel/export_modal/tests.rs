use audio_engine::io::{BitDepth, DitherType};

use super::*;

#[test]
fn export_settings_state_builds_matching_options_filename_and_range() {
    let mut state = ExportSettingsState::new(Some("Bass Face / Mix"), 44_100.0);
    assert_eq!(state.sample_rate, ExportModalSampleRate::Hz44100);

    state.apply_option(ExportModalOption::Format(ExportModalFormat::Flac));
    state.apply_option(ExportModalOption::BitDepth(ExportModalBitDepth::Pcm24));
    state.apply_option(ExportModalOption::Duration(ExportModalDuration::Secs60));
    state.apply_option(ExportModalOption::Tail(ExportModalTail::Secs2));

    let (filename, options, range) = state.build_export_plan();
    assert_eq!(filename, "Bass_Face_Mix.flac");
    assert_eq!(options.format, ExportFormat::Flac);
    assert_eq!(options.bit_depth, BitDepth::Pcm24);
    assert_eq!(options.sample_rate, Some(44_100));
    assert!((options.tail_length_seconds - 2.0).abs() < f64::EPSILON);
    assert_eq!(range, 0.0..60.0);

    state.apply_option(ExportModalOption::Target(ExportModalTarget::Stems));
    let (stems_name, _, _) = state.build_export_plan();
    #[cfg(target_arch = "wasm32")]
    assert_eq!(stems_name, "Bass_Face_Mix_stems.zip");
    #[cfg(not(target_arch = "wasm32"))]
    assert_eq!(stems_name, "Bass_Face_Mix_stems/");

    state.apply_option(ExportModalOption::Format(ExportModalFormat::Wav));
    state.apply_option(ExportModalOption::BitDepth(ExportModalBitDepth::Float32));
    let (_, f32_opts, _) = state.build_export_plan();
    assert_eq!(f32_opts.dither_type, DitherType::None);

    state.apply_option(ExportModalOption::Format(ExportModalFormat::Flac));
    assert_eq!(
        state.bit_depth,
        ExportModalBitDepth::Pcm24,
        "Switching to FLAC must coerce unsupported Float32 bit depth to Pcm24"
    );
}

#[test]
fn spawn_export_settings_modal_deduplicates_selects_options_and_closes_on_escape() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Font>()
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(ActivePatchTitle("Neon Arp".to_string()))
        .add_message::<ExportEvent>()
        .add_message::<ExportStemsEvent>()
        .add_systems(Update, handle_export_modal_interactions);

    let overlay_cam = app.world_mut().spawn(crate::ui::editor::OverlayCamera).id();
    let assets = app.world().resource::<AssetServer>().clone();
    {
        let mut cmds = app.world_mut().commands();
        spawn_export_settings_modal(&mut cmds, &assets, overlay_cam);
        spawn_export_settings_modal(&mut cmds, &assets, overlay_cam);
    }
    app.update();

    assert_eq!(
        app.world_mut()
            .query_filtered::<Entity, With<ExportSettingsModal>>()
            .iter(app.world())
            .count(),
        1,
        "Duplicate ExportSettingsModal instances must not spawn"
    );

    let flac_btn = app
        .world_mut()
        .query::<(Entity, &ExportModalOptionButton)>()
        .iter(app.world())
        .find(|(_, opt)| opt.0 == ExportModalOption::Format(ExportModalFormat::Flac))
        .map(|(e, _)| e)
        .expect("FLAC option button must exist");
    *app.world_mut()
        .get_mut::<Interaction>(flac_btn)
        .expect("Interaction") = Interaction::Pressed;
    app.update();

    let preview_txt = app
        .world_mut()
        .query_filtered::<&Text, With<ExportModalFilenamePreview>>()
        .single(app.world())
        .expect("Filename preview must exist");
    assert_eq!(preview_txt.0, "Neon_Arp.flac");

    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Escape);
    app.update();

    assert_eq!(
        app.world_mut()
            .query_filtered::<Entity, With<ExportSettingsModal>>()
            .iter(app.world())
            .count(),
        0,
        "Pressing Escape must close ExportSettingsModal"
    );
}

#[test]
fn export_modal_width_clamps_for_portrait_and_hides_bit_depth_for_ogg() {
    assert!((export_modal_width_for_viewport(390.0) - 366.0).abs() < 1e-4);
    assert!((export_modal_width_for_viewport(240.0) - 260.0).abs() < 1e-4);
    assert!((export_modal_width_for_viewport(1440.0) - 500.0).abs() < 1e-4);

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Font>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_message::<ExportEvent>()
        .add_message::<ExportStemsEvent>()
        .add_systems(Update, handle_export_modal_interactions);
    app.world_mut().spawn((
        Window {
            resolution: (390u32, 844u32).into(),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));

    let overlay_cam = app.world_mut().spawn(crate::ui::editor::OverlayCamera).id();
    let assets = app.world().resource::<AssetServer>().clone();
    {
        let mut cmds = app.world_mut().commands();
        spawn_export_settings_modal(&mut cmds, &assets, overlay_cam);
    }
    app.update();

    let win_node = app
        .world_mut()
        .query_filtered::<&Node, With<ExportSettingsModalWindow>>()
        .single(app.world())
        .expect("ExportSettingsModalWindow");
    assert_eq!(win_node.width, Val::Px(366.0));

    let flac_btn = app
        .world_mut()
        .query::<(Entity, &ExportModalOptionButton)>()
        .iter(app.world())
        .find(|(_, opt)| opt.0 == ExportModalOption::Format(ExportModalFormat::Flac))
        .map(|(e, _)| e)
        .expect("FLAC button");
    *app.world_mut()
        .get_mut::<Interaction>(flac_btn)
        .expect("Interaction") = Interaction::Pressed;
    app.update();

    let f32_disp = app
        .world_mut()
        .query::<(&ExportModalOptionButton, &Node)>()
        .iter(app.world())
        .find(|(opt, _)| opt.0 == ExportModalOption::BitDepth(ExportModalBitDepth::Float32))
        .map(|(_, n)| n.display)
        .expect("Float32 chip");
    assert_eq!(f32_disp, Display::None, "FLAC must hide 32-bit Float chip");

    *app.world_mut()
        .get_mut::<Interaction>(flac_btn)
        .expect("Interaction") = Interaction::None;
    let ogg_btn = app
        .world_mut()
        .query::<(Entity, &ExportModalOptionButton)>()
        .iter(app.world())
        .find(|(_, opt)| opt.0 == ExportModalOption::Format(ExportModalFormat::Ogg))
        .map(|(e, _)| e)
        .expect("OGG button");
    *app.world_mut()
        .get_mut::<Interaction>(ogg_btn)
        .expect("Interaction") = Interaction::Pressed;
    app.update();

    let bd_row_disp = app
        .world_mut()
        .query_filtered::<&Node, With<ExportModalBitDepthRow>>()
        .single(app.world())
        .expect("Bit depth row")
        .display;
    assert_eq!(bd_row_disp, Display::None, "OGG must hide Bit Depth row");
}

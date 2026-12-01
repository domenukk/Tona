use bevy::prelude::*;
use vut::{
    AnimationProperty, Column, ContextMenu, DropdownSelect, Encoder, Fader, HasModifier, Label,
    MachinedButton, Navigator, Panel, PhantomSpacer, RadioGroup, RichFrag, RichText, Row, Spacer,
    TextInput, Tooltip, UiButton, Widget, WidgetNavigatorExt, WidgetScreenExt,
    builder::Card,
    pct, px,
    theme::ThemeExt,
    vut,
    widgets::{
        badge::Badge,
        breadcrumb::Breadcrumb,
        chip::Chip,
        command_palette::CommandPaletteWidget,
        custom_themes::CustomThemesWidget,
        divider::Divider,
        grid::Grid,
        image_widget::ImageWidget,
        progress::ProgressBar,
        stack::Stack,
        tabs::Tabs,
        tag_search_system::TagSearchSystemWidget,
        toggle_switch::ToggleSwitch,
        tooltip_host::{TooltipHost, TooltipPosition},
        virtual_list::VirtualList,
        xy_pad::XyPad,
        zoomable_view::ZoomableView,
    },
};
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
use vut_audio::widgets::video_player::VideoPlayer;
use vut_audio::{
    AdvancedMeter, ArrangementTimeline, AutomationCurve, CCLane, ChannelStrip, GrooveBox,
    PianoRoll, SessionLauncher, TransportBar,
    widgets::{
        arcade_record_button::ArcadeRecordButton,
        correlation_meter::CorrelationMeter,
        custom_envelope::CustomEnvelope,
        export_dialog::ExportDialogWidget,
        expression_map_editor::ExpressionMapEditor,
        file_browser::FileBrowser,
        follow_actions::FollowActionsWidget,
        granular_waveform::GranularWaveform,
        microtonal_scale::MicrotonalScale,
        mixer_panel::MixerPanel,
        modular_grid::ModularGrid,
        pitch_editor::PitchEditor,
        plugin_manager::{PluginInfo, PluginManagerWidget, ScanStatus},
        score_editor::ScoreEditor,
        send_routing_ui::SendRoutingUi,
        spectrum_analyzer::SpectrumAnalyzer,
        spectrum_split::SpectrumSplit,
        stem_export::StemExportWidget,
        track_grouping::TrackGrouping,
    },
};

use super::PlaygroundSignals;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlaygroundPatchRoute {
    BankRoot,
    VoiceMatrix,
}

pub fn build_controls_tab(sigs: &PlaygroundSignals) -> impl Widget {
    let cutoff_encoder = TooltipHost::new(
        Encoder::new("Cutoff").min(0.0).max(1.0).bind(sigs.cutoff),
        "Adjusts the filter cutoff frequency",
    )
    .position(TooltipPosition::Bottom);

    let resonance_encoder = TooltipHost::new(
        Encoder::new("Resonance").min(0.0).max(1.0).bind(sigs.res),
        "Controls filter resonance / Q factor",
    )
    .position(TooltipPosition::Bottom);

    let badged_button = Badge::new(MachinedButton::new("MIDI"), "4");
    let portal_tooltip_btn = Tooltip::new(MachinedButton::new("Hover Tip"), "Portal tooltip");
    let dropdown = DropdownSelect::new(
        MachinedButton::new("Oversample"),
        (Label::new("1x"), Label::new("2x"), Label::new("4x")),
    );
    let context_menu = ContextMenu::new(
        MachinedButton::new("Right-Click Menu"),
        (Label::new("Reset"), Label::new("Copy Value")),
    );
    let analog_chip = Chip::new("Analog").selected(true);
    let poly_chip = Chip::new("Polyphonic").dismissible(true);
    let vlist = VirtualList::new(20, |idx, item_parent, item_env| {
        Label::new(format!("Preset #{idx:02} — Analog Lead")).spawn(item_parent, item_env)
    })
    .item_size(240.0, 22.0);
    let stack_nav = Navigator::new(PlaygroundPatchRoute::BankRoot, |route, ctx| {
        let nav = ctx.navigator();
        match *route {
            PlaygroundPatchRoute::BankRoot => vut! {
                Column { gap_rem: 0.35 } [
                    Label("Nav Root: Patch Bank A"),
                    UiButton::soft("Voice Matrix").on_nav_push(nav, PlaygroundPatchRoute::VoiceMatrix)
                ]
            }
            .into_screen(),
            PlaygroundPatchRoute::VoiceMatrix => vut! {
                Column { gap_rem: 0.35 } [
                    Label("Nav Detail: Voice Matrix"),
                    UiButton::outline("Back").on_nav_pop(nav)
                ]
            }
            .into_screen(),
        }
    });

    let vlist_box = Panel::new()
        .children((vlist,))
        .width(px(260.0))
        .height(px(130.0))
        .relative()
        .overflow_clip();

    let row_top = Box::new(vut! {
        Row { pad: 8.0, width: pct(100.0) } [
            cutoff_encoder,
            resonance_encoder,
            Fader("Volume") { min: 0.0, max: 127.0, bind: sigs.vol },
            XyPad(),
            ArcadeRecordButton()
        ]
    });
    let row_switches = Box::new(vut! {
        Row { pad: 8.0, width: pct(100.0) } [
            RadioGroup("Oscillator", &["Saw", "Square", "Sine"]) { bind: sigs.osc },
            MachinedButton("Hard Sync") { start_on: false, bind: sigs.sync },
            ToggleSwitch("Limiter"),
            badged_button,
            portal_tooltip_btn,
            dropdown,
            context_menu
        ]
    });
    let row_status = Box::new(vut! {
        Row { pad: 8.0, width: pct(100.0) } [
            If (sigs.sync) [
                Label("SYNC ENABLED")
            ],
            IfElse (sigs.sync) [
                Label("SYNC: ACTIVE"),
                Label("SYNC: STANDBY")
            ],
            Spacer(),
            PhantomSpacer(AnimationProperty::Width, 16.0, 0.25, true),
            analog_chip,
            poly_chip,
            ProgressBar(0.72),
            ImageWidget(Handle::<Image>::default()) { width: px(28.0), height: px(28.0) }
        ]
    });
    let row_panels = Box::new(vut! {
        Row { pad: 8.0, width: pct(100.0) } [
            Panel { pad: 8.0, width: px(320.0), height: px(130.0) } [
                RichText {
                    rich: vec![
                        RichFrag::new("VUT ").bold(true),
                        RichFrag::new("Signal-Driven ").color(Color::srgb(0.2, 0.85, 1.0)),
                        RichFrag::new("UI Toolkit").italic(true),
                    ]
                },
                TextInput { placeholder: "Filter controls..." }
            ],
            Panel { pad: 6.0, width: px(210.0), height: px(130.0) } [
                ZoomableView [
                    Stack { width: px(190.0), height: px(110.0) } [
                        Label("Stack Page 0: Oscillators"),
                        Label("Stack Page 1: Envelopes")
                    ]
                ]
            ],
            Panel { pad: 6.0, width: px(200.0), height: px(130.0) } [
                stack_nav
            ],
            vlist_box
        ]
    });

    vut! {
        Column { bg_surface_dim, pad: 10.0, width: pct(100.0) } [
            Breadcrumb(&["Workspace", "VUT Playground", "Controls & Core"]),
            Divider(),
            row_top,
            row_switches,
            row_status,
            row_panels
        ]
    }
}

pub fn build_sequencers_tab(sigs: &PlaygroundSignals) -> impl Widget {
    let transport = TransportBar::new()
        .play_bind(sigs.play)
        .stop_bind(sigs.stop);
    let seq_tabs = Tabs::new(&["Arrangement", "Session", "Piano Roll", "Scoring"])
        .bind(sigs.seq_tab)
        .children((
            Panel::new()
                .width(pct(100.0))
                .height(px(400.0))
                .children((ArrangementTimeline::new(),)),
            Panel::new()
                .width(pct(100.0))
                .height(px(400.0))
                .children((SessionLauncher::new(),)),
            Panel::new()
                .width(pct(100.0))
                .height(px(400.0))
                .children((PianoRoll::new(),)),
            Panel::new()
                .width(pct(100.0))
                .height(px(400.0))
                .children((ScoreEditor::new(),)),
        ));

    vut! {
        Column { bg_surface_dim, pad: 10.0, width: pct(100.0) } [
            transport,
            Panel { width: pct(100.0), height: px(450.0), pad: 4.0 } [
                seq_tabs
            ],
            Panel { width: pct(100.0), height: px(260.0), pad: 6.0 } [
                GrooveBox(2, 8)
            ]
        ]
    }
}

pub fn build_modulation_tab() -> impl Widget {
    vut! {
        Column { bg_surface_dim, pad: 10.0, width: pct(100.0) } [
            Grid { columns: 2, gap: 10.0, width: pct(100.0) } [
                Panel { height: px(220.0), pad: 4.0 } [
                    CCLane(1)
                ],
                Panel { height: px(220.0), pad: 4.0 } [
                    AutomationCurve()
                ],
                Panel { height: px(220.0), pad: 4.0 } [
                    CustomEnvelope()
                ],
                Panel { height: px(220.0), pad: 4.0 } [
                    PitchEditor()
                ],
                Panel { height: px(240.0), pad: 4.0 } [
                    ExpressionMapEditor()
                ],
                Panel { height: px(240.0), pad: 4.0 } [
                    MicrotonalScale(None)
                ]
            ]
        ]
    }
}

pub fn build_mixing_tab(sigs: &PlaygroundSignals) -> impl Widget {
    let mixer = MixerPanel::new()
        .strips(vec![ChannelStrip::new("Kick"), ChannelStrip::new("Bass")])
        .master_strip(ChannelStrip::new("Master"));
    let send_routing = SendRoutingUi::new(2).binds(vec![sigs.send_a, sigs.send_b]);
    let meter = AdvancedMeter::new().bind(sigs.meter);
    let corr = CorrelationMeter::new().bind(sigs.corr);
    let spec = SpectrumAnalyzer::new().bind(sigs.spectrum);

    vut! {
        Column { bg_surface_dim, pad: 10.0, width: pct(100.0) } [
            Row { pad: 8.0, width: pct(100.0), height: px(470.0) } [
                ChannelStrip("Synth Lead"),
                Panel { width: px(420.0), height: px(460.0) } [
                    mixer
                ],
                Column { width: px(200.0), height: px(460.0), pad: 6.0 } [
                    send_routing,
                    TrackGrouping("Drums Bus"),
                    Panel { width: pct(100.0), height: px(120.0) } [
                        corr
                    ]
                ],
                Panel { width: px(56.0), height: px(320.0) } [
                    meter
                ]
            ],
            Row { pad: 8.0, width: pct(100.0), height: px(290.0) } [
                Panel { width: px(300.0), height: px(270.0) } [
                    spec
                ],
                Panel { width: px(300.0), height: px(270.0) } [
                    SpectrumSplit()
                ],
                Panel { width: px(330.0), height: px(270.0) } [
                    GranularWaveform()
                ]
            ]
        ]
    }
}

pub fn build_inspector_browsers_tab() -> impl Widget {
    let plugins = vec![
        PluginInfo {
            name: "ZDF Ladder Filter".to_string(),
            category: "Filter".to_string(),
            path: "builtin://zdf_ladder".to_string(),
            scan_status: ScanStatus::Success,
        },
        PluginInfo {
            name: "Plate Reverb".to_string(),
            category: "Reverb".to_string(),
            path: "builtin://plate_reverb".to_string(),
            scan_status: ScanStatus::Success,
        },
    ];
    let plugin_mgr = PluginManagerWidget::new(plugins);
    let mod_grid = ModularGrid::new().with_nodes(vec![
        "Oscillator".to_string(),
        "ZDF Filter".to_string(),
        "Sampler".to_string(),
    ]);

    vut! {
        Column { bg_surface_dim, pad: 8.0, width: pct(100.0) } [
            Card {
                @header([
                    Row { pad: 4.0, bg_surface_dim } [
                        "MODULAR & ASSET BROWSERS"
                    ]
                ]),
                @bdy([
                    Column { bg_surface_dim, pad: 6.0, width: pct(100.0) } [
                        Panel { width: pct(100.0), height: px(140.0) } [
                            mod_grid
                        ],
                        Panel { width: pct(100.0), height: px(200.0) } [
                            plugin_mgr
                        ],
                        Panel { width: pct(100.0), height: px(230.0) } [
                            FileBrowser()
                        ],
                        Panel { width: pct(100.0), height: px(160.0) } [
                            TagSearchSystemWidget()
                        ]
                    ]
                ])
            }
        ]
    }
}

pub fn build_inspector_actions_tab() -> impl Widget {
    vut! {
        Column { bg_surface_dim, pad: 8.0, width: pct(100.0) } [
            Panel { width: pct(100.0), height: px(320.0) } [
                CommandPaletteWidget()
            ],
            Panel { width: pct(100.0), height: px(170.0) } [
                FollowActionsWidget()
            ],
            Panel { width: pct(100.0), height: px(250.0) } [
                CustomThemesWidget()
            ]
        ]
    }
}

pub fn build_inspector_export_tab(sigs: &PlaygroundSignals) -> impl Widget {
    let export_dialog = ExportDialogWidget::new().bind_progress(sigs.progress);

    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    let video_panel = Panel::new()
        .width(pct(100.0))
        .height(px(230.0))
        .children((VideoPlayer::new("demo_session.mp4".to_string()),));
    #[cfg(any(target_arch = "wasm32", target_os = "android"))]
    let video_panel = Panel::new()
        .width(pct(100.0))
        .height(px(60.0))
        .children((Label::new("VideoPlayer (Native)"),));

    vut! {
        Column { bg_surface_dim, pad: 8.0, width: pct(100.0) } [
            Panel { width: pct(100.0), height: px(410.0) } [
                export_dialog
            ],
            Panel { width: pct(100.0), height: px(120.0) } [
                StemExportWidget()
            ],
            video_panel
        ]
    }
}

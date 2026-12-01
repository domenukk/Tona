use bevy::prelude::*;
use vut::Interaction;

#[derive(Clone, Debug)]
pub struct TrackedKnob {
    pub entity: Entity,
    pub node_uuid: uuid::Uuid,
    pub param_name: String,
    pub initial_val: f32,
    pub min: f32,
    pub max: f32,
    pub drag_up: bool,
}

#[derive(Default, Debug)]
pub struct KnobDemoState {
    pub tracked_knobs: Vec<TrackedKnob>,
    pub post_drag_vals: Vec<f32>,
    pub pre_seed_vals: Vec<f32>,
    pub target_node_entity: Option<Entity>,
    pub target_node_base_pos: Option<Vec2>,
    pub radio_group_entity: Option<Entity>,
    pub radio_target_index: usize,
    pub toggle_entity: Option<Entity>,
    pub toggle_target_value: bool,
    pub baseline_port_positions:
        std::collections::HashMap<(tonarack::audio::graph::NodeId, String), Vec3>,
    pub tonalang_node_id: Option<tonarack::audio::graph::NodeId>,
    pub mixer_node_id: Option<tonarack::audio::graph::NodeId>,
}

type KnobQueryItem = (
    Entity,
    &'static tonarack::ui::widgets::knob::Knob,
    &'static vut::widgets::encoder::EncoderState,
    &'static mut vut::widgets::encoder::EncoderMomentum,
    &'static Children,
    &'static ChildOf,
    Option<&'static vut::widgets::UserManipulating>,
    Has<tonarack::ui::widgets::DiscreteControl>,
);

type NodeExpansionQueryItem = (
    Entity,
    &'static tonarack::ui::widgets::expansion::NodeExpansion,
    Has<tonarack::ui::widgets::node::NodeCollapsed>,
    Has<tonarack::ui::widgets::blocks_lens::NodeBypassed>,
);

type NodePhysicsQueryItem = (
    Entity,
    &'static tonarack::audio::graph::NodeId,
    &'static mut tonarack::ui::physics::NodePhysics,
    &'static mut Node,
    &'static bevy::ui::UiGlobalTransform,
    &'static ComputedNode,
);

type NodeViewportOnlyFilter = (
    With<tonarack::ui::widgets::node::NodeViewport>,
    Without<tonarack::ui::editor::GraphEditorWorld>,
);

type NonViewportFilter = (
    Without<tonarack::ui::widgets::node::NodeViewport>,
    Without<tonarack::ui::editor::GraphEditorWorld>,
);

type NodeBodyFilter = (
    With<tonarack::ui::widgets::node::NodeBody>,
    Without<tonarack::ui::widgets::node::NodeViewport>,
    Without<tonarack::ui::editor::GraphEditorWorld>,
    Without<tonarack::ui::widgets::expansion::ParameterItem>,
);

type VisualizerBarFilter = (
    With<tonarack::modules::visualizer::VisualizerBar>,
    Without<tonarack::ui::widgets::node::NodeViewport>,
    Without<tonarack::ui::editor::GraphEditorWorld>,
    Without<tonarack::ui::widgets::expansion::ParameterItem>,
    Without<tonarack::ui::widgets::node::NodeBody>,
);

type CollapseToggleQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static ChildOf, &'static Children),
    With<tonarack::ui::widgets::node::CollapseToggle>,
>;

#[derive(bevy::ecs::system::SystemParam)]
pub struct KnobDemoQueries<'w, 's> {
    pub knobs: Query<'w, 's, KnobQueryItem>,
    pub encoder_fills: Query<
        'w,
        's,
        (&'static Transform, Option<&'static UiTransform>),
        With<vut::widgets::encoder::EncoderFill>,
    >,
    pub knob_texts: Query<
        'w,
        's,
        (
            &'static tonarack::ui::widgets::knob::KnobValueText,
            &'static Text,
        ),
    >,
    pub node_ids: Query<'w, 's, &'static tonarack::audio::graph::NodeId>,
    pub parents: Query<'w, 's, &'static ChildOf>,
    pub node_expansions:
        Query<'w, 's, NodeExpansionQueryItem, With<tonarack::ui::widgets::node::NodeViewport>>,
    pub node_physics: Query<'w, 's, NodePhysicsQueryItem, NodeViewportOnlyFilter>,
    pub param_items: Query<
        'w,
        's,
        (
            &'static tonarack::ui::widgets::expansion::ParameterItem,
            &'static Node,
        ),
        NonViewportFilter,
    >,
    pub radio_groups: Query<
        'w,
        's,
        (
            Entity,
            &'static tonarack::ui::widgets::radio_group::RadioGroup,
            &'static ChildOf,
        ),
    >,
    pub radio_buttons: Query<
        'w,
        's,
        (
            Entity,
            &'static tonarack::ui::widgets::radio_group::RadioButton,
            &'static ChildOf,
        ),
    >,
    pub toggles: Query<
        'w,
        's,
        (
            Entity,
            &'static tonarack::ui::widgets::toggle::Toggle,
            &'static ChildOf,
        ),
    >,
    pub seed_buttons: Query<
        'w,
        's,
        (Entity, &'static ChildOf),
        With<tonarack::ui::widgets::blocks_lens::NodeSeedButton>,
    >,
    pub snap_buttons: Query<
        'w,
        's,
        (Entity, &'static ChildOf),
        With<tonarack::ui::widgets::blocks_lens::NodeSnapButton>,
    >,
    pub bypass_buttons: Query<
        'w,
        's,
        (Entity, &'static ChildOf),
        With<tonarack::ui::widgets::blocks_lens::NodeBypassButton>,
    >,
    pub collapse_toggles: CollapseToggleQuery<'w, 's>,
    pub svg_icons: Query<'w, 's, &'static tonarack::ui::widgets::svg_icons::SvgIcon>,
    pub node_bodies: Query<'w, 's, (&'static Node, &'static ChildOf), NodeBodyFilter>,
    pub visualizer_bars: Query<'w, 's, &'static Node, VisualizerBarFilter>,
    pub virtual_keyboard_q: Query<
        'w,
        's,
        (
            &'static mut Visibility,
            &'static bevy::camera::visibility::RenderLayers,
        ),
        With<tonarack::ui::widgets::keyboard::VirtualKeyboardRoot>,
    >,
    pub virtual_keys_q:
        Query<'w, 's, (Entity, &'static tonarack::ui::widgets::keyboard::VirtualKey)>,
    pub files_toggle_q: Query<'w, 's, Entity, With<tonarack::ui::file_browser::FilesToggleButton>>,
    pub key_writer: MessageWriter<'w, bevy::input::keyboard::KeyboardInput>,
}

fn pointer_location() -> bevy::picking::pointer::Location {
    let target = bevy::camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
        .normalize(Some(Entity::PLACEHOLDER))
        .expect("normalize primary window target");
    bevy::picking::pointer::Location {
        target,
        position: Vec2::ZERO,
    }
}

pub fn trigger_knob_drag_start(commands: &mut Commands, entity: Entity) {
    let loc = pointer_location();
    commands
        .entity(entity)
        .trigger(move |e| bevy::prelude::PointerDragStart {
            entity: e,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                loc,
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            hit: bevy::picking::backend::HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
        });
}

pub fn trigger_knob_drag(commands: &mut Commands, entity: Entity, delta: Vec2) {
    let loc = pointer_location();
    commands
        .entity(entity)
        .trigger(move |e| bevy::prelude::PointerDrag {
            entity: e,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                loc,
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            distance: delta.abs(),
            delta,
        });
}

pub fn trigger_knob_drag_end(commands: &mut Commands, entity: Entity) {
    let loc = pointer_location();
    commands
        .entity(entity)
        .trigger(move |e| bevy::prelude::PointerDragEnd {
            entity: e,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                loc,
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            distance: Vec2::ZERO,
        });
}

fn find_ancestor_node(
    start: Entity,
    parents: &Query<&ChildOf>,
    node_ids: &Query<&tonarack::audio::graph::NodeId>,
) -> Option<(Entity, uuid::Uuid)> {
    let mut curr = start;
    for _ in 0..10 {
        if let Ok(nid) = node_ids.get(curr) {
            return Some((curr, nid.0));
        }
        if let Ok(p) = parents.get(curr) {
            curr = p.0;
        } else {
            break;
        }
    }
    None
}

pub fn drive_knob_and_widget_steps(
    vf: u32,
    commands: &mut Commands,
    demo: &mut KnobDemoState,
    is: &mut tonarack::ui::interaction::InteractionState,
    modules_query: &Query<(Entity, &tonarack::core::module::ModuleTypeComponent)>,
    tonarack_state: &mut tonarack::core::state::TonaRackState,
    kq: &mut KnobDemoQueries,
) {
    match vf {
        101 => {
            set_virtual_keyboard_open(commands, kq, true);
            select_and_expand_demo_nodes(commands, demo, is, modules_query, kq);
        }
        104 => start_knob_drags(commands, demo, kq, tonarack_state),
        105..=120 => step_active_knob_drags(vf, commands, demo, is),
        121 => end_knob_drags(commands, demo),
        125 => settle_knob_momentum(demo, kq),
        127 => {
            set_virtual_keyboard_open(commands, kq, true);
            click_radio_and_toggle_options(commands, demo, kq);
        }
        130 => click_seed_button_on_target(commands, demo, kq),
        132 => click_snap_button_on_target(commands, demo, kq),
        134 | 136 => click_bypass_button_on_target(commands, demo, kq),
        137..=145 => step_node_header_drag(vf, demo, tonarack_state, kq),
        146 | 148 => click_collapse_toggle_on_target(commands, demo, kq),
        _ => {}
    }
    drive_synth_performance_demo(vf, commands, kq);
}

fn select_and_expand_demo_nodes(
    commands: &mut Commands,
    demo: &mut KnobDemoState,
    _is: &mut tonarack::ui::interaction::InteractionState,
    modules_query: &Query<(Entity, &tonarack::core::module::ModuleTypeComponent)>,
    kq: &KnobDemoQueries,
) {
    let mut chosen_target = None;
    for (entity, mod_type) in modules_query.iter() {
        let should_select = mod_type.0 == "Wavetable";
        if should_select {
            commands
                .entity(entity)
                .insert(tonarack::ui::widgets::Selected);
            if mod_type.0 == "Wavetable" || chosen_target.is_none() {
                chosen_target = Some(entity);
            }
        } else {
            commands
                .entity(entity)
                .remove::<tonarack::ui::widgets::Selected>();
        }
    }
    demo.target_node_entity = chosen_target;
    if let Some(target_ent) = chosen_target
        && let Ok((_, _, phys, ..)) = kq.node_physics.get(target_ent)
    {
        demo.target_node_base_pos = Some(phys.current_position);
    }
}

fn is_discrete_control_candidate(
    knob: &tonarack::ui::widgets::knob::Knob,
    is_discrete_comp: bool,
    node_uuid: uuid::Uuid,
    tonarack_state: &tonarack::core::state::TonaRackState,
) -> bool {
    if is_discrete_comp {
        return true;
    }
    let span = knob.max - knob.min;
    if span <= 0.05 {
        return true;
    }
    if let Some(node_data) = tonarack_state.nodes.get(&node_uuid) {
        let mut test_state = node_data.state.clone_box();
        let fractional_test = (knob.min + span * 0.25).clamp(knob.min, knob.max);
        test_state.set_parameter(
            &knob.param_name,
            audio_engine::graph::DataValue::Control(fractional_test),
        );
        if let Some(audio_engine::graph::DataValue::Control(got)) =
            test_state.get_parameter(&knob.param_name)
            && (got - fractional_test).abs() > 0.05 * span
        {
            return true;
        }
    }
    false
}

fn start_knob_drags(
    commands: &mut Commands,
    demo: &mut KnobDemoState,
    kq: &KnobDemoQueries,
    tonarack_state: &tonarack::core::state::TonaRackState,
) {
    demo.tracked_knobs.clear();
    let mut candidates = Vec::new();
    let vs_uuid = demo.tonalang_node_id.map(|id| id.0);
    for (entity, knob, _enc_state, _mom, _children, parent, _um, is_discrete_comp) in
        kq.knobs.iter()
    {
        let span = knob.max - knob.min;
        let Ok((_, item_node)) = kq.param_items.get(parent.0) else {
            continue;
        };
        if item_node.display == Display::None {
            continue;
        }
        let Some((node_ent, node_uuid)) = find_ancestor_node(parent.0, &kq.parents, &kq.node_ids)
        else {
            continue;
        };
        if is_discrete_control_candidate(knob, is_discrete_comp, node_uuid, tonarack_state) {
            continue;
        }
        let is_target = Some(node_ent) == demo.target_node_entity;
        let is_tonalang = Some(node_uuid) == vs_uuid;
        let is_expanded = kq
            .node_expansions
            .get(node_ent)
            .is_ok_and(|(_, exp, _, _)| exp.target_expanded);
        if !is_target && !is_tonalang && !is_expanded {
            continue;
        }
        let norm = ((knob.value - knob.min) / span).clamp(0.0, 1.0);
        let drag_up = if is_tonalang && knob.param_name == "gain" {
            false
        } else {
            is_tonalang || norm < 0.55
        };
        let priority = if is_tonalang {
            0usize
        } else if is_target {
            1usize
        } else {
            2usize
        };
        candidates.push((
            priority,
            TrackedKnob {
                entity,
                node_uuid,
                param_name: knob.param_name.clone(),
                initial_val: knob.value,
                min: knob.min,
                max: knob.max,
                drag_up,
            },
        ));
    }
    candidates.sort_by_key(|(prio, _)| *prio);
    for (_, tk) in candidates.into_iter().take(10) {
        trigger_knob_drag_start(commands, tk.entity);
        demo.tracked_knobs.push(tk);
    }
    assert!(
        !demo.tracked_knobs.is_empty(),
        "Expected at least 1 visible expanded Knob to test dragging"
    );
}

fn step_active_knob_drags(
    vf: u32,
    commands: &mut Commands,
    demo: &KnobDemoState,
    is: &mut tonarack::ui::interaction::InteractionState,
) {
    let phase = (vf - 105) as f32;
    is.cursor_pos = Vec2::new(760.0 + phase * 6.0, 420.0 - phase * 4.0);
    for (idx, tk) in demo.tracked_knobs.iter().enumerate() {
        let dir = if vf <= 114 {
            if tk.drag_up { -1.0 } else { 1.0 }
        } else if idx % 2 == 0 {
            if tk.drag_up { -0.55 } else { 0.55 }
        } else if tk.drag_up {
            0.25
        } else {
            -0.25
        };
        let scale = if tk.param_name.contains("freq") {
            6.2
        } else {
            18.0
        };
        let dy = dir * scale;
        trigger_knob_drag(commands, tk.entity, Vec2::new(0.0, dy));
    }
}

fn end_knob_drags(commands: &mut Commands, demo: &KnobDemoState) {
    for tk in &demo.tracked_knobs {
        trigger_knob_drag_end(commands, tk.entity);
    }
}

fn settle_knob_momentum(demo: &KnobDemoState, kq: &mut KnobDemoQueries) {
    for tk in &demo.tracked_knobs {
        if let Ok((_, _, _, mut mom, ..)) = kq.knobs.get_mut(tk.entity) {
            mom.velocity = 0.0;
        }
    }
}

fn click_radio_and_toggle_options(
    commands: &mut Commands,
    demo: &mut KnobDemoState,
    kq: &KnobDemoQueries,
) {
    let candidate = kq
        .radio_groups
        .iter()
        .find(|(_, group, parent)| {
            group.options.len() >= 2
                && kq
                    .param_items
                    .get(parent.0)
                    .is_ok_and(|(_, item_node)| item_node.display != Display::None)
        })
        .or_else(|| {
            kq.radio_groups
                .iter()
                .find(|(_, group, _)| group.options.len() >= 2)
        });
    if let Some((group_ent, group, _)) = candidate {
        let target_idx = (group.selected_index + 1) % group.options.len();
        for (btn_ent, btn, child_of) in kq.radio_buttons.iter() {
            if child_of.0 == group_ent && btn.index == target_idx {
                demo.radio_group_entity = Some(group_ent);
                demo.radio_target_index = target_idx;
                commands.queue(move |world: &mut World| {
                    if let Some(mut inter) = world.get_mut::<Interaction>(btn_ent) {
                        *inter = Interaction::Pressed;
                    }
                    bevy::ecs::system::RunSystemOnce::run_system_once(
                        &mut *world,
                        tonarack::ui::widgets::radio_group::handle_radio_interactions,
                    )
                    .expect("run handle_radio_interactions");
                    if let Some(mut inter) = world.get_mut::<Interaction>(btn_ent) {
                        *inter = Interaction::None;
                    }
                });
                break;
            }
        }
    }

    for (tog_ent, toggle, parent) in kq.toggles.iter() {
        let Ok((_, item_node)) = kq.param_items.get(parent.0) else {
            continue;
        };
        if item_node.display == Display::None {
            continue;
        }
        demo.toggle_entity = Some(tog_ent);
        demo.toggle_target_value = !toggle.value;
        commands.queue(move |world: &mut World| {
            if let Some(mut inter) = world.get_mut::<Interaction>(tog_ent) {
                *inter = Interaction::Pressed;
            }
            bevy::ecs::system::RunSystemOnce::run_system_once(
                &mut *world,
                tonarack::ui::widgets::toggle::handle_toggle_interactions,
            )
            .expect("run handle_toggle_interactions");
            if let Some(mut inter) = world.get_mut::<Interaction>(tog_ent) {
                *inter = Interaction::None;
            }
        });
        break;
    }
}

fn click_seed_button_on_target(
    commands: &mut Commands,
    demo: &mut KnobDemoState,
    kq: &KnobDemoQueries,
) {
    let Some(target_node) = demo.target_node_entity else {
        return;
    };
    demo.pre_seed_vals = demo
        .tracked_knobs
        .iter()
        .filter_map(|tk| {
            kq.knobs
                .get(tk.entity)
                .map_or(None, |(_, k, ..)| Some(k.value))
        })
        .collect();
    for (btn_ent, parent) in kq.seed_buttons.iter() {
        if find_ancestor_node(parent.0, &kq.parents, &kq.node_ids)
            .is_some_and(|(n_ent, _)| n_ent == target_node)
        {
            commands.queue(move |world: &mut World| {
                if let Some(mut inter) = world.get_mut::<Interaction>(btn_ent) {
                    *inter = Interaction::Pressed;
                }
                bevy::ecs::system::RunSystemOnce::run_system_once(
                    &mut *world,
                    tonarack::ui::widgets::blocks_lens::handle_node_seed_and_snap_actions,
                )
                .expect("run handle_node_seed_and_snap_actions");
                if let Some(mut inter) = world.get_mut::<Interaction>(btn_ent) {
                    *inter = Interaction::None;
                }
            });
            break;
        }
    }
}

fn click_snap_button_on_target(
    commands: &mut Commands,
    demo: &KnobDemoState,
    kq: &KnobDemoQueries,
) {
    let Some(target_node) = demo.target_node_entity else {
        return;
    };
    for (btn_ent, parent) in kq.snap_buttons.iter() {
        if find_ancestor_node(parent.0, &kq.parents, &kq.node_ids)
            .is_some_and(|(n_ent, _)| n_ent == target_node)
        {
            commands.queue(move |world: &mut World| {
                if let Some(mut inter) = world.get_mut::<Interaction>(btn_ent) {
                    *inter = Interaction::Pressed;
                }
                bevy::ecs::system::RunSystemOnce::run_system_once(
                    &mut *world,
                    tonarack::ui::widgets::blocks_lens::handle_node_seed_and_snap_actions,
                )
                .expect("run handle_node_seed_and_snap_actions");
                if let Some(mut inter) = world.get_mut::<Interaction>(btn_ent) {
                    *inter = Interaction::None;
                }
            });
            break;
        }
    }
}

fn click_bypass_button_on_target(
    commands: &mut Commands,
    demo: &KnobDemoState,
    kq: &KnobDemoQueries,
) {
    let Some(target_node) = demo.target_node_entity else {
        return;
    };
    for (btn_ent, parent) in kq.bypass_buttons.iter() {
        if find_ancestor_node(parent.0, &kq.parents, &kq.node_ids)
            .is_some_and(|(n_ent, _)| n_ent == target_node)
        {
            commands.queue(move |world: &mut World| {
                if let Some(mut inter) = world.get_mut::<Interaction>(btn_ent) {
                    *inter = Interaction::Pressed;
                }
                bevy::ecs::system::RunSystemOnce::run_system_once(
                    &mut *world,
                    tonarack::ui::widgets::blocks_lens::handle_node_bypass_toggle,
                )
                .expect("run handle_node_bypass_toggle");
                bevy::ecs::system::RunSystemOnce::run_system_once(
                    &mut *world,
                    tonarack::ui::widgets::blocks_lens::update_node_bypass_visuals,
                )
                .expect("run update_node_bypass_visuals");
                bevy::ecs::system::RunSystemOnce::run_system_once(
                    &mut *world,
                    tonarack::ui::widgets::blocks_lens::update_blocks_lenses,
                )
                .expect("run update_blocks_lenses");
                if let Some(mut inter) = world.get_mut::<Interaction>(btn_ent) {
                    *inter = Interaction::None;
                }
            });
            break;
        }
    }
}

fn step_node_header_drag(
    vf: u32,
    demo: &KnobDemoState,
    tonarack_state: &mut tonarack::core::state::TonaRackState,
    kq: &mut KnobDemoQueries,
) {
    let (Some(target_ent), Some(base_pos)) = (demo.target_node_entity, demo.target_node_base_pos)
    else {
        return;
    };
    let progress = (vf - 137) as f32 / 8.0;
    let offset = Vec2::new(
        24.0 * (progress * core::f32::consts::PI).sin(),
        -18.0 * (progress * core::f32::consts::PI).sin(),
    );
    let new_pos = base_pos + offset;
    if let Ok((_, node_id, mut phys, mut node, ..)) = kq.node_physics.get_mut(target_ent) {
        phys.current_position = new_pos;
        phys.target_position = new_pos;
        phys.velocity = Vec2::ZERO;
        node.left = Val::Px(new_pos.x);
        node.top = Val::Px(new_pos.y);
        if let Some(nd) = tonarack_state.nodes.get_mut(&node_id.0) {
            nd.position = new_pos;
        }
    }
}

fn click_collapse_toggle_on_target(
    commands: &mut Commands,
    demo: &KnobDemoState,
    kq: &KnobDemoQueries,
) {
    let Some(target_node) = demo.target_node_entity else {
        return;
    };
    for (btn_ent, parent, _) in kq.collapse_toggles.iter() {
        if find_ancestor_node(parent.0, &kq.parents, &kq.node_ids)
            .is_some_and(|(n_ent, _)| n_ent == target_node)
        {
            commands.queue(move |world: &mut World| {
                if let Some(mut inter) = world.get_mut::<Interaction>(btn_ent) {
                    *inter = Interaction::Pressed;
                }
                bevy::ecs::system::RunSystemOnce::run_system_once(
                    &mut *world,
                    tonarack::ui::widgets::node::handle_collapse_toggle,
                )
                .expect("run handle_collapse_toggle");
                bevy::ecs::system::RunSystemOnce::run_system_once(
                    &mut *world,
                    tonarack::ui::widgets::node::update_node_collapse_visuals,
                )
                .expect("run update_node_collapse_visuals");
                bevy::ecs::system::RunSystemOnce::run_system_once(
                    &mut *world,
                    tonarack::ui::widgets::node::sync_node_collapse_button_text,
                )
                .expect("run sync_node_collapse_button_text");
                bevy::ecs::system::RunSystemOnce::run_system_once(
                    &mut *world,
                    tonarack::ui::widgets::svg_icons::hydrate_and_sync_svg_icons,
                )
                .expect("run hydrate_and_sync_svg_icons");
                if let Some(mut inter) = world.get_mut::<Interaction>(btn_ent) {
                    *inter = Interaction::None;
                }
            });
            break;
        }
    }
}

pub fn verify_knob_and_widget_invariants(
    vf: u32,
    demo: &mut KnobDemoState,
    is: &tonarack::ui::interaction::InteractionState,
    tonarack_state: &tonarack::core::state::TonaRackState,
    kq: &KnobDemoQueries,
) {
    if (105..=126).contains(&vf) {
        assert_eq!(
            is.dragging_node, None,
            "Frame {vf}: Dragging a knob must NEVER start dragging the parent node"
        );
    }

    if vf == 106 {
        for tk in &demo.tracked_knobs {
            let (_, _, _, _, _, _, user_manip, ..) =
                kq.knobs.get(tk.entity).expect("tracked knob exists");
            assert!(
                user_manip.is_some(),
                "PointerDragStart must attach UserManipulating to knob {:?}",
                tk.param_name
            );
        }
    }

    if vf == 121 {
        demo.post_drag_vals = demo
            .tracked_knobs
            .iter()
            .map(|tk| {
                let (_, knob, ..) = kq.knobs.get(tk.entity).expect("tracked knob exists");
                knob.value
            })
            .collect();
    }

    if vf == 126 {
        verify_knobs_after_momentum(demo, tonarack_state, kq);
    }

    if vf == 129 {
        if let Some(rg_ent) = demo.radio_group_entity {
            let (_, rg, _) = kq.radio_groups.get(rg_ent).expect("radio group exists");
            assert_eq!(
                rg.selected_index, demo.radio_target_index,
                "Clicking RadioButton must update RadioGroup::selected_index"
            );
        }
        if let Some(tog_ent) = demo.toggle_entity {
            let (_, tog, _) = kq.toggles.get(tog_ent).expect("toggle exists");
            assert_eq!(
                tog.value, demo.toggle_target_value,
                "Clicking Toggle must flip Toggle::value"
            );
        }
    }

    if vf == 131 && !demo.pre_seed_vals.is_empty() {
        let any_changed = demo
            .tracked_knobs
            .iter()
            .zip(demo.pre_seed_vals.iter())
            .any(|(tk, &before)| {
                kq.knobs
                    .get(tk.entity)
                    .is_ok_and(|(_, k, ..)| (k.value - before).abs() > 1e-4)
            });
        assert!(any_changed, "Pressing [Seed] must mutate knob values");
    }

    if vf == 135
        && let Some(target_ent) = demo.target_node_entity
    {
        let (_, _, _, is_bypassed) = kq
            .node_expansions
            .get(target_ent)
            .expect("target node exists");
        assert!(
            is_bypassed,
            "Pressing [B] must insert NodeBypassed on the target node"
        );
    }

    if vf == 147
        && let Some(target_ent) = demo.target_node_entity
    {
        let (_, _, is_collapsed, _) = kq
            .node_expansions
            .get(target_ent)
            .expect("target node exists");
        assert!(
            is_collapsed,
            "Pressing CollapseToggle (-) must collapse the target node"
        );
        for (body_node, parent) in kq.node_bodies.iter() {
            if parent.0 == target_ent {
                assert_eq!(
                    body_node.display,
                    Display::None,
                    "Collapsed node must hide NodeBody (Display::None)"
                );
            }
        }
        assert_target_collapse_icon_kind(
            target_ent,
            kq,
            tonarack::ui::widgets::svg_icons::SvgIconKind::ExpandPlus,
        );
    }

    if vf == 149
        && let Some(target_ent) = demo.target_node_entity
    {
        let (_, _, is_collapsed, _) = kq
            .node_expansions
            .get(target_ent)
            .expect("target node exists");
        assert!(
            !is_collapsed,
            "Pressing CollapseToggle (+) must re-expand the target node"
        );
        assert_target_collapse_icon_kind(
            target_ent,
            kq,
            tonarack::ui::widgets::svg_icons::SvgIconKind::CollapseMinus,
        );
    }
}

fn assert_target_collapse_icon_kind(
    target_ent: Entity,
    kq: &KnobDemoQueries,
    expected_kind: tonarack::ui::widgets::svg_icons::SvgIconKind,
) {
    let mut found_icon = None;
    for (_btn_ent, parent, children) in kq.collapse_toggles.iter() {
        if find_ancestor_node(parent.0, &kq.parents, &kq.node_ids)
            .is_some_and(|(n_ent, _)| n_ent == target_ent)
        {
            for &child in children {
                if let Ok(icon) = kq.svg_icons.get(child) {
                    found_icon = Some(icon.kind);
                }
            }
        }
    }
    assert_eq!(
        found_icon,
        Some(expected_kind),
        "CollapseToggle on target node must have SvgIcon with kind {expected_kind:?}"
    );
}

fn verify_knobs_after_momentum(
    demo: &KnobDemoState,
    tonarack_state: &tonarack::core::state::TonaRackState,
    kq: &KnobDemoQueries,
) {
    for tk in &demo.tracked_knobs {
        let (ent, knob, enc_state, _mom, children, _parent, user_manip, ..) =
            kq.knobs.get(tk.entity).expect("tracked knob exists");
        assert!(
            user_manip.is_none(),
            "PointerDragEnd must remove UserManipulating from knob {}",
            tk.param_name
        );
        let span = (tk.max - tk.min).max(1e-5);
        assert!(
            (knob.value - tk.initial_val).abs() > 0.05 * span,
            "Knob '{}' must have moved significantly: initial={}, current={}",
            tk.param_name,
            tk.initial_val,
            knob.value
        );
        assert!(
            (knob.value - enc_state.current).abs() < 1e-4,
            "Knob '{}' value ({}) must match EncoderState::current ({})",
            tk.param_name,
            knob.value,
            enc_state.current
        );

        let expected_angle =
            vut::widgets::encoder::encoder_angle(enc_state.current, enc_state.min, enc_state.max);
        let expected_ui_tf = vut::widgets::encoder::encoder_needle_ui_transform(expected_angle);
        let mut found_fill = false;
        for child in children.iter() {
            if let Ok((_tf, Some(ui_tf))) = kq.encoder_fills.get(child) {
                found_fill = true;
                let diff =
                    (ui_tf.rotation.as_radians() - expected_ui_tf.rotation.as_radians()).abs();
                assert!(
                    diff < 1e-3,
                    "Knob '{}' EncoderFill needle rotation ({}) must match expected angle ({})",
                    tk.param_name,
                    ui_tf.rotation.as_radians(),
                    expected_ui_tf.rotation.as_radians()
                );
            }
        }
        assert!(
            found_fill,
            "Knob '{}' must have an EncoderFill child",
            tk.param_name
        );

        let expected_text =
            tonarack::ui::widgets::knob::format_knob_value(&knob.param_name, knob.value);
        let actual_text = kq
            .knob_texts
            .iter()
            .find_map(|(kvt, txt)| (kvt.knob_entity == ent).then(|| txt.0.clone()))
            .expect("KnobValueText must exist for knob");
        assert_eq!(
            actual_text, expected_text,
            "Knob '{}' readout text must match formatted value",
            tk.param_name
        );

        let state_val = tonarack_state
            .nodes
            .get(&tk.node_uuid)
            .and_then(|nd| nd.state.get_parameter(&tk.param_name));
        let Some(audio_engine::graph::DataValue::Control(ctrl_val)) = state_val else {
            panic!(
                "TonaRackState missing Control parameter '{}' on node {}",
                tk.param_name, tk.node_uuid
            );
        };
        let is_int_param = matches!(
            tk.param_name.as_str(),
            "unison" | "voices" | "window" | "program" | "recursion"
        );
        let tol = if is_int_param { 1.01 } else { 1e-3 };
        assert!(
            (ctrl_val - knob.value).abs() < tol,
            "TonaRackState parameter '{}' ({ctrl_val}) must match Knob::value ({}) after drag & momentum",
            tk.param_name,
            knob.value
        );
    }
}

pub fn inject_demo_chord(kq: &mut KnobDemoQueries) {
    send_demo_chord_keys(kq, bevy::input::ButtonState::Pressed, false);
}

pub fn inject_demo_chord_for_frame(vf: u32, kq: &mut KnobDemoQueries) {
    send_demo_chord_keys(kq, bevy::input::ButtonState::Pressed, vf >= 108);
}

pub fn release_demo_chord(kq: &mut KnobDemoQueries) {
    send_demo_chord_keys(kq, bevy::input::ButtonState::Released, false);
}

fn send_demo_chord_keys(
    kq: &mut KnobDemoQueries,
    state: bevy::input::ButtonState,
    single_root: bool,
) {
    let keys: &[KeyCode] = if single_root {
        &[KeyCode::KeyQ, KeyCode::F1, KeyCode::F2]
    } else {
        &[
            KeyCode::KeyQ,
            KeyCode::KeyE,
            KeyCode::KeyT,
            KeyCode::KeyA,
            KeyCode::F1,
            KeyCode::F2,
        ]
    };
    for &key_code in keys {
        kq.key_writer.write(bevy::input::keyboard::KeyboardInput {
            key_code,
            logical_key: bevy::input::keyboard::Key::Unidentified(
                bevy::input::keyboard::NativeKey::Unidentified,
            ),
            state,
            repeat: false,
            window: Entity::PLACEHOLDER,
            text: None,
        });
    }
}

pub fn set_virtual_keyboard_open(commands: &mut Commands, kq: &mut KnobDemoQueries, open: bool) {
    for (mut vis, _) in &mut kq.virtual_keyboard_q {
        *vis = if open {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
    for (ent, vkey) in kq.virtual_keys_q.iter() {
        let should_press =
            open && matches!(vkey.key_code, KeyCode::KeyQ | KeyCode::KeyE | KeyCode::F1);
        commands.entity(ent).insert(if should_press {
            Interaction::Pressed
        } else {
            Interaction::None
        });
    }
}

pub fn open_file_browser_for_demo(commands: &mut Commands, kq: &KnobDemoQueries) {
    if let Some(btn_ent) = kq.files_toggle_q.iter().next() {
        commands.queue(move |world: &mut World| {
            if let Some(mut inter) = world.get_mut::<Interaction>(btn_ent) {
                *inter = Interaction::Pressed;
            }
            bevy::ecs::system::RunSystemOnce::run_system_once(
                &mut *world,
                tonarack::ui::file_browser::handle_file_browser_toggle,
            )
            .expect("run handle_file_browser_toggle");
            if let Some(mut inter) = world.get_mut::<Interaction>(btn_ent) {
                *inter = Interaction::None;
            }
        });
    }
}

pub mod routing;
pub mod sampler_e2e;
pub use routing::*;
pub use sampler_e2e::*;

pub fn save_ppm(img: &image::DynamicImage, path: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    let rgb = img.to_rgb8();
    let mut file = std::fs::File::create(path)?;
    write!(file, "P6\n{} {}\n255\n", rgb.width(), rgb.height())?;
    file.write_all(rgb.as_raw())
}

pub fn encode_overhaul_video(
    mp4_path: &std::path::Path,
    video_frames_dir: &str,
    default_audio_wav_path: &str,
) {
    let wav_path = std::env::var("TONARACK_RECORD_AUDIO_PATH")
        .unwrap_or_else(|_err| default_audio_wav_path.to_string());
    let has_audio = std::path::Path::new(&wav_path)
        .metadata()
        .is_ok_and(|m| m.len() > 1024);

    let frames_pattern = format!("{video_frames_dir}/frame_%04d.ppm");
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args(["-y", "-framerate", "30", "-i", &frames_pattern]);
    if has_audio {
        cmd.args(["-i", &wav_path]);
    }
    cmd.args([
        "-vf",
        "scale=trunc(iw/2)*2:trunc(ih/2)*2",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-crf",
        "18",
    ]);
    if has_audio {
        cmd.args(["-c:a", "aac", "-b:a", "192k", "-shortest"]);
    }
    cmd.arg(mp4_path.to_str().expect("valid mp4 path"));

    match cmd.status() {
        Ok(s) if s.success() => {
            println!(
                "SUCCESS: Encoded overhaul video (has_audio={has_audio}) to {}",
                mp4_path.display()
            );
        }
        Ok(s) => eprintln!("Warning: ffmpeg exited with {s}"),
        Err(e) => eprintln!("Warning: failed to run ffmpeg: {e}"),
    }
}

pub fn verify_visualizer_and_layout(kq: &KnobDemoQueries) {
    let mut max_bar_pct = 0.0_f32;
    let mut active_bars = 0_usize;
    for node in kq.visualizer_bars.iter() {
        if let Val::Percent(p) = node.height {
            max_bar_pct = max_bar_pct.max(p);
            if p > 4.0 {
                active_bars += 1;
            }
        }
    }
    assert!(
        max_bar_pct > 8.0 && active_bars >= 4,
        "Visualizer must display live spectrum bars (max_bar_pct={max_bar_pct:.1}, active_bars={active_bars})"
    );
    let rects: Vec<(tonarack::audio::graph::NodeId, Vec2, Vec2)> = kq
        .node_physics
        .iter()
        .map(|(_, nid, _, _, ui_tf, cn)| (*nid, ui_tf.translation, cn.size()))
        .filter(|(_, _, sz)| sz.x > 1.0 && sz.y > 1.0)
        .collect();
    for i in 0..rects.len() {
        for j in (i + 1)..rects.len() {
            let (id_a, c_a, sz_a) = rects[i];
            let (id_b, c_b, sz_b) = rects[j];
            let overlap_x = f32::midpoint(sz_a.x, sz_b.x) - (c_a.x - c_b.x).abs();
            let overlap_y = f32::midpoint(sz_a.y, sz_b.y) - (c_a.y - c_b.y).abs();
            assert!(
                overlap_x <= 2.0 || overlap_y <= 2.0,
                "Node cards {id_a:?} (center={c_a:?}, size={sz_a:?}) and {id_b:?} (center={c_b:?}, size={sz_b:?}) overlap by ({overlap_x:.1}, {overlap_y:.1}) px!"
            );
        }
    }
}

pub fn resolve_workspace_assets_dir() -> String {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let raw_assets = if manifest_dir.join("assets/fonts").is_dir() {
        manifest_dir.join("assets")
    } else {
        manifest_dir.join("../../assets")
    };
    std::fs::canonicalize(&raw_assets)
        .unwrap_or_else(|err| {
            eprintln!(
                "Warning: failed to canonicalize {}: {err}",
                raw_assets.display()
            );
            raw_assets
        })
        .to_string_lossy()
        .into_owned()
}

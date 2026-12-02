//! Same-origin `window.postMessage` bridge for running `TonaRack` embedded inside `Tondaw` Web
//! (`/modular_synth.html?embed=1&plugin=<id>`).
//!
//! When `?embed=1` is active:
//! - Standalone speaker output in `wasm_worklet.rs` is muted so Tondaw's `AudioWorklet` is the sole
//!   audio renderer (via `tonalang::audio_engine_bridge::TonaRackSubgraphNode`).
//! - Inline [`tona_studio_protocol::TonaRackPatchSpec`] JSON stored in `.tona` `patch: "..."` flows
//!   bidirectionally between Tondaw and the Bevy `TonaRack` canvas.
//! - Host transport (`playing`, `bpm`, `beat`) and automated/live parameter updates mirror into the
//!   embedded `TonaRack` UI.

use std::collections::{BTreeMap, HashMap};

use bevy::prelude::*;
#[cfg(target_arch = "wasm32")]
use tona_studio_protocol::tonarack_patch::MAX_TONARACK_PATCH_JSON_BYTES;
use tona_studio_protocol::{
    params::{TONARACK_EMBED_PLUGIN_QUERY_PARAM, TONARACK_EMBED_QUERY_FLAG},
    tonarack_patch::{
        TONARACK_PATCH_SCHEMA_VERSION, TonaRackMacroTargetSpec, TonaRackPatchNodeSpec,
        TonaRackPatchSpec, TonaRackPatchWireSpec, split_tonarack_node_param,
    },
};
use uuid::Uuid;

use crate::{
    audio::persistence::export::extract_export_data,
    core::{
        module::ModuleRegistry,
        state::{MacroDef, NodeData, NodeMetadata, TonaRackState, WireData},
    },
};

const AUTO_LAYOUT_COLS: usize = 4;
const AUTO_LAYOUT_STEP_X: f32 = 310.0;
const AUTO_LAYOUT_STEP_Y: f32 = 220.0;
const EMBED_TRUE_FLAG: &str = "embed=true";
#[cfg(target_arch = "wasm32")]
const DEFAULT_PLUGIN_ID: &str = "default";

/// Parses a URL query string (with or without leading `?`) into `(is_embed, plugin_id)`.
#[must_use]
pub fn parse_embed_query(raw_search: &str) -> (bool, Option<String>) {
    let trimmed = raw_search.trim().trim_start_matches('?');
    let mut is_embed = false;
    let mut plugin_id: Option<String> = None;
    let plugin_prefix = format!("{TONARACK_EMBED_PLUGIN_QUERY_PARAM}=");
    for part in trimmed.split('&') {
        let p = part.trim();
        if p.eq_ignore_ascii_case(TONARACK_EMBED_QUERY_FLAG)
            || p.eq_ignore_ascii_case(EMBED_TRUE_FLAG)
        {
            is_embed = true;
        } else if let Some(raw_val) = p.strip_prefix(&plugin_prefix) {
            let val = raw_val.trim();
            if !val.is_empty() {
                plugin_id = Some(val.to_string());
            }
        }
    }
    (is_embed, plugin_id)
}

/// Returns `true` when running inside a `wasm32` embedded plugin frame (`?embed=1`).
#[cfg(target_arch = "wasm32")]
#[must_use]
pub fn is_embedded_plugin_mode() -> bool {
    read_browser_search().is_some_and(|s| parse_embed_query(&s).0)
}

/// Returns `true` when running inside a `wasm32` embedded plugin frame (`?embed=1`).
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub const fn is_embedded_plugin_mode() -> bool {
    false
}

/// Returns the `?plugin=<id>` identifier when running in embedded `wasm32` plugin mode.
#[cfg(target_arch = "wasm32")]
#[must_use]
pub fn embedded_plugin_id() -> Option<String> {
    let search = read_browser_search()?;
    let (is_embed, id) = parse_embed_query(&search);
    if is_embed {
        Some(id.unwrap_or_else(|| String::from(DEFAULT_PLUGIN_ID)))
    } else {
        None
    }
}

/// Returns the `?plugin=<id>` identifier when running in embedded `wasm32` plugin mode.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub const fn embedded_plugin_id() -> Option<String> {
    None
}

#[cfg(target_arch = "wasm32")]
fn read_browser_search() -> Option<String> {
    let win = web_sys::window()?;
    match win.location().search() {
        Ok(s) => Some(s),
        Err(err) => {
            bevy::log::debug!("embed_bridge: location.search unavailable: {err:?}");
            None
        }
    }
}

/// Exports the current [`TonaRackState`] into a canonical, deterministic [`TonaRackPatchSpec`]
/// suitable for inline storage inside `.tona` `patch: "..."`.
#[must_use]
pub fn export_state_to_patch_spec(
    state: &TonaRackState,
    registry: &ModuleRegistry,
) -> TonaRackPatchSpec {
    let exported = extract_export_data(state, registry);
    let nodes = exported
        .nodes
        .into_iter()
        .map(|node| {
            let position = state
                .nodes
                .get(&node.uuid)
                .map(|nd| [round_coord(nd.position.x), round_coord(nd.position.y)]);
            let params = node
                .parameters
                .into_iter()
                .filter(|(_, v)| v.is_finite())
                .map(|(k, v)| (k, round_param(v)))
                .collect();
            TonaRackPatchNodeSpec {
                id: node.uuid.to_string(),
                module: node.module_name,
                params,
                sample_path: node.sample_path,
                position,
            }
        })
        .collect();
    let mut wires: Vec<TonaRackPatchWireSpec> = exported
        .wires
        .into_iter()
        .map(|w| TonaRackPatchWireSpec {
            from_node: w.source_node.to_string(),
            from_port: w.source_port,
            to_node: w.dest_node.to_string(),
            to_port: w.dest_port,
        })
        .collect();
    wires.sort_by(|a, b| {
        (&a.from_node, &a.from_port, &a.to_node, &a.to_port).cmp(&(
            &b.from_node,
            &b.from_port,
            &b.to_node,
            &b.to_port,
        ))
    });

    let mut macros: BTreeMap<String, Vec<TonaRackMacroTargetSpec>> = BTreeMap::new();
    for (macro_name, def) in &state.macros {
        macros
            .entry(macro_name.clone())
            .or_default()
            .push(TonaRackMacroTargetSpec {
                node: def.target_node.to_string(),
                param: def.target_param.clone(),
            });
    }

    TonaRackPatchSpec {
        version: TONARACK_PATCH_SCHEMA_VERSION,
        nodes,
        wires,
        macros,
    }
}

/// Converts a canonical [`TonaRackPatchSpec`] back into a [`TonaRackState`] for Bevy rehydration.
#[must_use]
pub fn patch_spec_to_tonarack_state(
    spec: &TonaRackPatchSpec,
    registry: &ModuleRegistry,
) -> TonaRackState {
    let mut out = TonaRackState::default();
    let mut id_map: HashMap<String, Uuid> = HashMap::with_capacity(spec.nodes.len());

    for (idx, node_spec) in spec.nodes.iter().enumerate() {
        let Some(module) = registry.get(&node_spec.module) else {
            bevy::log::warn!(
                module = %node_spec.module,
                "embed_bridge: skipping unknown module in LoadPatch"
            );
            continue;
        };
        let uuid = deterministic_uuid(&node_spec.id);
        id_map.insert(node_spec.id.clone(), uuid);

        let mut node_state = module.default_state();
        for (param_name, &value) in &node_spec.params {
            if value.is_finite() {
                node_state
                    .set_parameter(param_name, audio_engine::graph::DataValue::Control(value));
            }
        }
        if let Some(sample_path) = node_spec.sample_path.as_deref()
            && !sample_path.is_empty()
        {
            node_state.set_string_parameter("sample_path", sample_path);
        }

        let position = node_spec.position.map_or_else(
            || {
                let col = (idx % AUTO_LAYOUT_COLS) as f32;
                let row = (idx / AUTO_LAYOUT_COLS) as f32;
                Vec2::new(col * AUTO_LAYOUT_STEP_X, row * AUTO_LAYOUT_STEP_Y)
            },
            |[x, y]| {
                Vec2::new(
                    if x.is_finite() { x } else { 0.0 },
                    if y.is_finite() { y } else { 0.0 },
                )
            },
        );

        out.nodes.insert(
            uuid,
            NodeData {
                state: node_state,
                name: Some(node_spec.id.clone()),
                position,
                metadata: NodeMetadata::new(),
                group_id: None,
            },
        );
    }

    for wire in &spec.wires {
        if let (Some(&src), Some(&dst)) = (id_map.get(&wire.from_node), id_map.get(&wire.to_node)) {
            out.wires.push(WireData {
                source_node: src,
                source_port: wire.from_port.clone(),
                dest_node: dst,
                dest_port: wire.to_port.clone(),
                color: LinearRgba::WHITE,
            });
        }
    }

    for (macro_name, targets) in &spec.macros {
        if let Some(first) = targets.first()
            && let Some(&target_uuid) = id_map.get(&first.node)
        {
            out.macros.insert(
                macro_name.clone(),
                MacroDef {
                    target_node: target_uuid,
                    target_param: first.param.clone(),
                    min: 0.0,
                    max: 1.0,
                },
            );
        }
    }

    out
}

/// Applies an automated/live host parameter update into matching nodes of `state`.
pub fn apply_param_to_state(state: &mut TonaRackState, raw_param: &str, value: f32) -> bool {
    if !value.is_finite() {
        return false;
    }
    if let Some(def) = state.macros.get(raw_param).cloned()
        && let Some(nd) = state.nodes.get_mut(&def.target_node)
    {
        nd.state.set_parameter(
            &def.target_param,
            audio_engine::graph::DataValue::Control(value),
        );
        return true;
    }
    if let Some((node_sel, param_sel)) = split_tonarack_node_param(raw_param) {
        let mut updated = false;
        for (uuid, nd) in &mut state.nodes {
            let id_matches = uuid.to_string().eq_ignore_ascii_case(node_sel)
                || nd
                    .name
                    .as_deref()
                    .is_some_and(|n| n.eq_ignore_ascii_case(node_sel))
                || nd.state.module_name().eq_ignore_ascii_case(node_sel);
            if id_matches {
                nd.state
                    .set_parameter(param_sel, audio_engine::graph::DataValue::Control(value));
                updated = true;
            }
        }
        if updated {
            return true;
        }
    }
    let mut updated = false;
    for nd in state.nodes.values_mut() {
        if nd.state.get_parameter(raw_param).is_some() {
            nd.state
                .set_parameter(raw_param, audio_engine::graph::DataValue::Control(value));
            updated = true;
        }
    }
    updated
}

fn deterministic_uuid(raw_id: &str) -> Uuid {
    match Uuid::parse_str(raw_id.trim()) {
        Ok(parsed) => parsed,
        Err(err) => {
            bevy::log::trace!("embed_bridge: hashing non-UUID node id '{raw_id}': {err}");
            Uuid::new_v5(&Uuid::NAMESPACE_OID, raw_id.trim().as_bytes())
        }
    }
}

fn round_coord(v: f32) -> f32 {
    if v.is_finite() {
        (v * 10.0).round() * 0.1
    } else {
        0.0
    }
}

fn round_param(v: f32) -> f32 {
    if v.is_finite() {
        (v * 10_000.0).round() * 0.0001
    } else {
        0.0
    }
}

/// Bevy plugin wiring the same-origin `postMessage` bridge on `wasm32` when `?embed=1` is set.
#[derive(Debug, Default)]
pub struct EmbedBridgePlugin;

impl Plugin for EmbedBridgePlugin {
    #[cfg(target_arch = "wasm32")]
    fn build(&self, app: &mut App) {
        if is_embedded_plugin_mode() {
            app.add_systems(Startup, wasm_runtime::setup_embed_bridge)
                .add_systems(Update, wasm_runtime::pump_embed_bridge);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn build(&self, _: &mut App) {}
}

#[cfg(target_arch = "wasm32")]
mod wasm_runtime {
    use bevy::ecs::system::SystemParam;
    use crossbeam_channel::Receiver;
    use tona_studio_protocol::tonarack_patch::{TonaRackEmbedEnvelope, TonaRackEmbedPayload};
    use wasm_bindgen::{JsCast, JsValue, closure::Closure};

    use super::*;
    use crate::{
        audio::{
            graph::NodeId,
            persistence::{
                load::{LoadStateQueries, cleanup_existing_graph, rehydrate_state},
                save::update_state_from_world_with_graph,
            },
        },
        ui::{editor::GraphEditorWorld, physics::NodePhysics, widgets::cables_3d::Cable3d},
    };

    const PATCH_POLL_INTERVAL_SECS: f32 = 0.25;
    const INITIAL_UNHYDRATED_SYNC_DELAY_SECS: f32 = 0.65;
    const DOM_EVENT_MESSAGE: &str = "message";

    #[derive(Resource)]
    pub(super) struct WasmEmbedBridgeState {
        plugin_id: String,
        origin: String,
        inbox: Receiver<TonaRackEmbedEnvelope>,
        sent_ready: bool,
        received_load_patch: bool,
        ready_elapsed_secs: f32,
        poll_accum_secs: f32,
        last_patch_json: String,
    }

    type WorldTfParamSet<'w, 's> = ParamSet<
        'w,
        's,
        (
            Query<'w, 's, &'static Transform, With<GraphEditorWorld>>,
            Query<'w, 's, &'static mut Transform, With<GraphEditorWorld>>,
        ),
    >;

    #[derive(SystemParam)]
    pub(super) struct EmbedBridgeSystemParams<'w, 's> {
        commands: Commands<'w, 's>,
        time: Res<'w, Time>,
        bridge: Option<ResMut<'w, WasmEmbedBridgeState>>,
        state: Option<ResMut<'w, TonaRackState>>,
        registry: Option<Res<'w, ModuleRegistry>>,
        asset_server: Option<Res<'w, AssetServer>>,
        audio_graph: Option<ResMut<'w, crate::audio::graph::AudioGraph>>,
        sync_state: Option<ResMut<'w, crate::audio::backend::SyncState>>,
        backend: Option<Res<'w, crate::audio::backend::AudioBackend>>,
        transport: Option<ResMut<'w, crate::audio::music::Transport>>,
        theme_mode: Option<ResMut<'w, crate::ui::theme::WorkspaceThemeMode>>,
        interaction_state: Option<ResMut<'w, crate::ui::interaction::InteractionState>>,
        node_phys_q: Query<'w, 's, (&'static NodeId, &'static NodePhysics)>,
        wire_q: Query<'w, 's, &'static Cable3d>,
        world_tf_set: WorldTfParamSet<'w, 's>,
        cleanup_q: LoadStateQueries<'w, 's>,
    }

    pub(super) fn setup_embed_bridge(mut commands: Commands) {
        let Some(win) = web_sys::window() else {
            return;
        };
        let origin = match win.location().origin() {
            Ok(o) if !o.is_empty() && o != "null" => o,
            Ok(_) => {
                bevy::log::warn!("embed_bridge: opaque null origin; disabling postMessage bridge");
                return;
            }
            Err(err) => {
                bevy::log::warn!("embed_bridge: failed to read window.location.origin: {err:?}");
                return;
            }
        };
        let plugin_id = embedded_plugin_id().unwrap_or_else(|| String::from(DEFAULT_PLUGIN_ID));
        let (tx, rx) = crossbeam_channel::bounded::<TonaRackEmbedEnvelope>(64);
        let expected_origin = origin.clone();
        let expected_id = plugin_id.clone();

        let listener = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(
            move |event: web_sys::MessageEvent| {
                if event.origin() != expected_origin {
                    return;
                }
                let raw_json = match event.data().as_string() {
                    Some(s) => s,
                    None => match js_sys::JSON::stringify(&event.data()) {
                        Ok(js_str) => js_str.into(),
                        Err(err) => {
                            bevy::log::trace!(
                                "embed_bridge: non-JSON postMessage ignored: {err:?}"
                            );
                            return;
                        }
                    },
                };
                if raw_json.len() > MAX_TONARACK_PATCH_JSON_BYTES {
                    return;
                }
                let envelope = match serde_json::from_str::<TonaRackEmbedEnvelope>(&raw_json) {
                    Ok(env) => env,
                    Err(err) => {
                        bevy::log::trace!("embed_bridge: unrelated message ignored: {err}");
                        return;
                    }
                };
                if envelope.matches_target(Some(&expected_id))
                    && let Err(err) = tx.try_send(envelope)
                {
                    bevy::log::debug!("embed_bridge: inbox full, dropped message: {err}");
                }
            },
        );
        if let Err(err) = win
            .add_event_listener_with_callback(DOM_EVENT_MESSAGE, listener.as_ref().unchecked_ref())
        {
            bevy::log::warn!("embed_bridge: failed to attach message listener: {err:?}");
            return;
        }
        listener.forget();

        commands.insert_resource(WasmEmbedBridgeState {
            plugin_id,
            origin,
            inbox: rx,
            sent_ready: false,
            received_load_patch: false,
            ready_elapsed_secs: 0.0,
            poll_accum_secs: 0.0,
            last_patch_json: String::new(),
        });
    }

    fn post_to_parent(origin: &str, envelope: &TonaRackEmbedEnvelope) {
        let Some(win) = web_sys::window() else {
            return;
        };
        let parent = match win.parent() {
            Ok(Some(p)) => p,
            Ok(None) => return,
            Err(err) => {
                bevy::log::debug!("embed_bridge: window.parent access failed: {err:?}");
                return;
            }
        };
        let json = match serde_json::to_string(envelope) {
            Ok(serialized) => serialized,
            Err(err) => {
                bevy::log::warn!("embed_bridge: failed to serialize envelope: {err}");
                return;
            }
        };
        if let Err(err) = parent.post_message(&JsValue::from_str(&json), origin) {
            bevy::log::debug!("embed_bridge: postMessage to parent failed: {err:?}");
        }
    }

    pub(super) fn pump_embed_bridge(mut params: EmbedBridgeSystemParams<'_, '_>) {
        let (Some(bridge), Some(mut state), Some(registry)) = (
            params.bridge.as_deref_mut(),
            params.state.as_deref_mut(),
            params.registry.as_deref(),
        ) else {
            return;
        };

        if !bridge.sent_ready && !state.nodes.is_empty() {
            bridge.sent_ready = true;
            let ready =
                TonaRackEmbedEnvelope::new(bridge.plugin_id.clone(), TonaRackEmbedPayload::Ready);
            post_to_parent(&bridge.origin, &ready);
        }

        while let Ok(envelope) = bridge.inbox.try_recv() {
            match envelope.payload {
                TonaRackEmbedPayload::LoadPatch { patch_json } => {
                    if patch_json.len() > MAX_TONARACK_PATCH_JSON_BYTES {
                        continue;
                    }
                    match serde_json::from_str::<TonaRackPatchSpec>(&patch_json) {
                        Ok(spec) if !spec.nodes.is_empty() => {
                            if let (Some(asset_server), Some(audio_graph)) = (
                                params.asset_server.as_deref(),
                                params.audio_graph.as_deref_mut(),
                            ) {
                                let loaded = patch_spec_to_tonarack_state(&spec, registry);
                                let canonical = export_state_to_patch_spec(&loaded, registry);
                                bridge.last_patch_json = match serde_json::to_string(&canonical) {
                                    Ok(s) => s,
                                    Err(err) => {
                                        bevy::log::warn!(
                                            "embed_bridge: canonical serialize failed: {err}"
                                        );
                                        patch_json
                                    }
                                };
                                bridge.received_load_patch = true;
                                cleanup_existing_graph(
                                    &mut params.commands,
                                    &params.cleanup_q,
                                    audio_graph,
                                    params.sync_state.as_deref_mut(),
                                    params.backend.as_deref(),
                                );
                                let mut world_mut = params.world_tf_set.p1();
                                rehydrate_state(
                                    &mut params.commands,
                                    asset_server,
                                    registry,
                                    audio_graph,
                                    &params.cleanup_q,
                                    &mut world_mut,
                                    loaded,
                                );
                                if let Some(ref mut is) = params.interaction_state {
                                    is.user_has_navigated = false;
                                    is.focused_node = None;
                                    is.pending_post_layout_reframe = true;
                                }
                                return;
                            }
                        }
                        Ok(_) => {}
                        Err(err) => {
                            bevy::log::warn!("embed_bridge: invalid LoadPatch JSON: {err}");
                        }
                    }
                }
                TonaRackEmbedPayload::SetParam { param, value } => {
                    if apply_param_to_state(&mut state, &param, value) {
                        let spec = export_state_to_patch_spec(&state, registry);
                        match serde_json::to_string(&spec) {
                            Ok(json) => bridge.last_patch_json = json,
                            Err(err) => {
                                bevy::log::debug!("embed_bridge: param mirror serialize: {err}");
                            }
                        }
                    }
                }
                TonaRackEmbedPayload::Transport { playing, bpm, beat } => {
                    if let Some(ref mut tr) = params.transport {
                        if bpm.is_finite() && bpm > 0.0 {
                            tr.bpm = bpm;
                        }
                        tr.is_playing = playing;
                        if beat.is_finite() && beat >= 0.0 {
                            tr.position_beats = beat;
                        }
                    }
                }
                TonaRackEmbedPayload::Theme { is_dark } => {
                    let target = if is_dark {
                        crate::ui::theme::WorkspaceThemeMode::Dark
                    } else {
                        crate::ui::theme::WorkspaceThemeMode::Light
                    };
                    if let Some(ref mut tm) = params.theme_mode
                        && **tm != target
                    {
                        **tm = target;
                    }
                    crate::ui::theme::sync_html_theme_background(target);
                }
                TonaRackEmbedPayload::Ready
                | TonaRackEmbedPayload::PatchChanged { .. }
                | TonaRackEmbedPayload::NoteEvent { .. } => {}
            }
        }

        if !bridge.sent_ready {
            return;
        }
        let dt = params.time.delta_secs();
        bridge.ready_elapsed_secs += dt;
        bridge.poll_accum_secs += dt;
        if bridge.poll_accum_secs < PATCH_POLL_INTERVAL_SECS {
            return;
        }
        bridge.poll_accum_secs = 0.0;
        if !bridge.received_load_patch
            && bridge.ready_elapsed_secs < INITIAL_UNHYDRATED_SYNC_DELAY_SECS
        {
            return;
        }

        let world_ro = params.world_tf_set.p0();
        update_state_from_world_with_graph(
            &mut state,
            &params.node_phys_q,
            &params.wire_q,
            &world_ro,
            params.audio_graph.as_deref(),
        );
        if state.nodes.is_empty() {
            return;
        }
        let spec = export_state_to_patch_spec(&state, registry);
        let json = match serde_json::to_string(&spec) {
            Ok(serialized) => serialized,
            Err(err) => {
                bevy::log::warn!("embed_bridge: failed to serialize PatchChanged: {err}");
                return;
            }
        };
        if json != bridge.last_patch_json {
            bridge.last_patch_json.clone_from(&json);
            let msg = TonaRackEmbedEnvelope::new(
                bridge.plugin_id.clone(),
                TonaRackEmbedPayload::PatchChanged { patch_json: json },
            );
            post_to_parent(&bridge.origin, &msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_embed_query_extracts_flag_and_plugin_id() {
        assert_eq!(
            parse_embed_query("?embed=1&plugin=701"),
            (true, Some(String::from("701")))
        );
        assert_eq!(parse_embed_query("?embed=true"), (true, None));
        assert_eq!(
            parse_embed_query("plugin=42&other=1"),
            (false, Some(String::from("42")))
        );
        assert_eq!(parse_embed_query(""), (false, None));
    }

    #[test]
    fn patch_spec_roundtrips_through_tonarack_state_and_param_mirror() {
        let mut registry = ModuleRegistry::default();
        crate::register_default_modules(&mut registry);

        let mut filter_params = BTreeMap::new();
        filter_params.insert(String::from("cutoff"), 1200.0);
        let mut macros = BTreeMap::new();
        macros.insert(
            String::from("wobble"),
            vec![TonaRackMacroTargetSpec {
                node: String::from("filt"),
                param: String::from("cutoff"),
            }],
        );
        let spec = TonaRackPatchSpec {
            version: TONARACK_PATCH_SCHEMA_VERSION,
            nodes: vec![
                TonaRackPatchNodeSpec {
                    id: String::from("synth"),
                    module: String::from("PolySynth"),
                    params: BTreeMap::new(),
                    sample_path: None,
                    position: Some([20.0, 40.0]),
                },
                TonaRackPatchNodeSpec {
                    id: String::from("filt"),
                    module: String::from("Ladder Filter"),
                    params: filter_params,
                    sample_path: None,
                    position: Some([340.0, 40.0]),
                },
            ],
            wires: vec![TonaRackPatchWireSpec {
                from_node: String::from("synth"),
                from_port: String::from("out"),
                to_node: String::from("filt"),
                to_port: String::from("in"),
            }],
            macros,
        };

        let mut state = patch_spec_to_tonarack_state(&spec, &registry);
        assert_eq!(state.nodes.len(), 2);
        assert_eq!(state.wires.len(), 1);
        assert!(apply_param_to_state(&mut state, "wobble", 4200.0));
        assert!(apply_param_to_state(&mut state, "filt__cutoff", 5600.0));

        let exported = export_state_to_patch_spec(&state, &registry);
        assert_eq!(exported.nodes.len(), 2);
        assert_eq!(exported.wires.len(), 1);

        let default_spec =
            tona_studio_protocol::tonarack_patch::default_embedded_plugin_patch_spec();
        let default_state = patch_spec_to_tonarack_state(&default_spec, &registry);
        assert_eq!(default_state.nodes.len(), 5);
        assert_eq!(default_state.wires.len(), 4);
    }
}

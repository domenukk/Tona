//! Wave 7 regression tests for hot-path engine optimizations:
//! 1. Unclaimed telemetry consumers skip `Instant::now()` block timing and `TripleBuffer`
//!    `AcqRel` atomic swaps during headless/offline rendering.
//! 2. Pre-cached `track_output_dense_ids` feeds live per-track meters and `MultiChannelOutputMatrix`
//!    with zero real-time `HashMap` lookups and stays synchronized across node despawn.
//! 3. `AudioTelemetryAnalyzer` computes its 4096-point Hann FFT immediately on the first
//!    non-silent callback, then hop-decimates FFT recomputation to `60 Hz` (`800` frames @ `48 kHz`)
//!    while updating peak/RMS/LUFS on every 64-frame callback.
//! 4. `AudioCommand::UpdateParam` performs an `O(1)` single-node `latency_samples()` check
//!    instead of scanning all `O(V)` graph nodes when a parameter update leaves latency unchanged,
//!    while still triggering full PDC recalculation when a node's latency changes.

use std::sync::{
    Arc,
    atomic::{AtomicU32, AtomicUsize, Ordering},
};

use tonband::{
    buffer_pool::AudioBufferPool,
    commands::{AudioCommand, RenderWire, TrackRoutingData},
    engine::{AudioThreadState, types::CommandReceiver},
    graph::{
        DataBatch, DataType, DataValue, ExecutionUnit, GraphNode, NodeDefinition, NodeId,
        PortDefinition, PortType, ProcessContext,
    },
    telemetry::{
        AudioTelemetryAnalyzer, DEFAULT_ENGINE_TELEMETRY_TRACKS, TELEMETRY_FFT_SIZE,
        TELEMETRY_SILENCE_FLOOR_DB, TELEMETRY_SPECTRUM_UPDATE_HZ,
    },
    track::TrackOutputRouting,
};

const SR_48K: f64 = 48_000.0;
const SR_48K_F32: f32 = 48_000.0;
const STEREO_CH: usize = 2;
const BLOCK_64: usize = 64;

struct EmptyCommandRx;

impl CommandReceiver for EmptyCommandRx {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[derive(Debug)]
struct CountingConstantSourceNode {
    amplitude: f32,
    reported_latency: Arc<AtomicU32>,
    latency_queries: Arc<AtomicUsize>,
}

impl CountingConstantSourceNode {
    fn new(amplitude: f32) -> (Self, Arc<AtomicU32>, Arc<AtomicUsize>) {
        let lat = Arc::new(AtomicU32::new(0));
        let queries = Arc::new(AtomicUsize::new(0));
        (
            Self {
                amplitude,
                reported_latency: Arc::clone(&lat),
                latency_queries: Arc::clone(&queries),
            },
            lat,
            queries,
        )
    }
}

impl GraphNode for CountingConstantSourceNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from("CountingConstantSource"),
            inputs: Vec::new(),
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Stereo constant output",
            )],
        }
    }

    fn is_generator(&self) -> bool {
        true
    }

    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if name == "gain"
            && let DataValue::Control(v) = value
        {
            self.amplitude = v;
        }
    }

    fn latency_samples(&self) -> u32 {
        self.latency_queries.fetch_add(1, Ordering::Relaxed);
        self.reported_latency.load(Ordering::Relaxed)
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        inputs.return_to_pool(pool);
        let mut buf = pool.get_audio_buffer_zeroed(frames, ctx.channels.max(1));
        buf.as_raw_mut().fill(self.amplitude);
        DataBatch::new(vec![DataValue::Audio(buf)])
    }
}

#[test]
fn test_unclaimed_telemetry_consumers_skip_publishes_until_taken() {
    let mut state = AudioThreadState::new(STEREO_CH, SR_48K);
    let src_id = NodeId::new();
    let (node, _lat, _queries) = CountingConstantSourceNode::new(0.25);
    let def = node.definition();

    assert!(!state.handle_command(AudioCommand::SetRealtimeSafetyChecks(false)));
    assert!(state.handle_command(AudioCommand::SpawnNode(src_id, Box::new(node))));
    assert!(state.handle_command(AudioCommand::SetMasterOutput(Some(src_id))));
    assert!(state.handle_command(AudioCommand::UpdateTopology {
        wires: Vec::new(),
        execution_order: vec![vec![ExecutionUnit::Node(src_id)]],
        definitions: vec![(src_id, def)],
        modulations: Vec::new(),
    }));
    state.pending_rebuild = true;
    state.transport.playing = true;

    let rx = EmptyCommandRx;
    let mut out = vec![0.0_f32; BLOCK_64 * STEREO_CH];
    for _ in 0..8 {
        state.process(&mut out, None, &rx);
    }
    assert!(
        (out[0] - 0.25).abs() < 1e-6,
        "offline/headless render must still produce exact audio, got {}",
        out[0]
    );

    // Taking consumers after unclaimed blocks must see zero unread publishes from headless blocks.
    let mut meter_rx = state
        .take_meter_snapshot_consumer()
        .expect("meter consumer available");
    let mut transport_rx = state
        .take_transport_snapshot_consumer()
        .expect("transport consumer available");
    let mut mod_rx = state
        .take_modulation_snapshot_consumer()
        .expect("modulation consumer available");
    assert!(
        !meter_rx.has_unread() && !transport_rx.has_unread() && !mod_rx.has_unread(),
        "unclaimed triple buffers must not have executed AcqRel swaps during headless blocks"
    );

    state.process(&mut out, None, &rx);
    assert!(meter_rx.refresh(), "claimed meter consumer must update");
    assert!(
        transport_rx.refresh(),
        "claimed transport consumer must update"
    );
    assert!(mod_rx.refresh(), "claimed modulation consumer must update");
    let meter = meter_rx.read_buffer();
    assert!(
        meter.frame.peak_db > -15.0 && meter.frame.peak_db < -11.0,
        "0.25 amplitude must meter near -12.04 dBFS, got {}",
        meter.frame.peak_db
    );
}

#[test]
fn test_track_output_dense_cache_meters_tracks_and_clears_on_despawn() {
    let mut state = AudioThreadState::new(STEREO_CH, SR_48K);
    let track0_id = NodeId::new();
    let track3_id = NodeId::new();
    let (node0, _, _) = CountingConstantSourceNode::new(0.5);
    let (node3, _, _) = CountingConstantSourceNode::new(0.125);
    let def0 = node0.definition();
    let def3 = node3.definition();

    assert!(!state.handle_command(AudioCommand::SetRealtimeSafetyChecks(false)));
    assert!(state.handle_command(AudioCommand::SpawnNode(track0_id, Box::new(node0))));
    assert!(state.handle_command(AudioCommand::SpawnNode(track3_id, Box::new(node3))));
    assert!(
        state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
            TrackRoutingData {
                track_id: 0,
                input: None,
                output_node: Some(track0_id),
                output_routing: Some(TrackOutputRouting::MasterBus),
                first_fx_node: None,
                sends: None,
            }
        )))
    );
    assert!(
        state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
            TrackRoutingData {
                track_id: 3,
                input: None,
                output_node: Some(track3_id),
                output_routing: Some(TrackOutputRouting::MasterBus),
                first_fx_node: None,
                sends: None,
            }
        )))
    );
    assert!(state.handle_command(AudioCommand::UpdateTopology {
        wires: Vec::new(),
        execution_order: vec![vec![
            ExecutionUnit::Node(track0_id),
            ExecutionUnit::Node(track3_id),
        ]],
        definitions: vec![(track0_id, def0), (track3_id, def3)],
        modulations: Vec::new(),
    }));
    state.pending_rebuild = true;
    state.transport.playing = true;

    let mut meter_rx = state
        .take_meter_snapshot_consumer()
        .expect("meter consumer");
    let rx = EmptyCommandRx;
    let mut out = vec![0.0_f32; BLOCK_64 * STEREO_CH];
    state.process(&mut out, None, &rx);

    assert_eq!(state.active_telemetry_track_limit, 4);
    assert_eq!(state.track_output_dense_ids[0], Some(0));
    assert_eq!(state.track_output_dense_ids[3], Some(1));
    const { assert!(DEFAULT_ENGINE_TELEMETRY_TRACKS >= 4) };

    assert!(meter_rx.refresh());
    let snap = meter_rx.read_buffer();
    assert_eq!(snap.frame.active_track_count, 4);
    assert!(
        (snap.frame.track_meters[0].peak_db - (-6.0206)).abs() < 0.15,
        "track 0 (0.5) expected ~-6.02 dBFS, got {}",
        snap.frame.track_meters[0].peak_db
    );
    assert!(
        (snap.frame.track_meters[3].peak_db - (-18.0618)).abs() < 0.15,
        "track 3 (0.125) expected ~-18.06 dBFS, got {}",
        snap.frame.track_meters[3].peak_db
    );

    // Despawning track 3's node must rebuild and clear slot 3 cleanly.
    assert!(state.handle_command(AudioCommand::DespawnNode(track3_id)));
    state.pending_rebuild = true;
    state.process(&mut out, None, &rx);
    assert_eq!(state.active_telemetry_track_limit, 1);
    assert_eq!(state.track_output_dense_ids[3], None);
}

#[test]
fn test_telemetry_analyzer_fft_hop_decimates_64_frame_callbacks_to_60hz() {
    let mut analyzer = AudioTelemetryAnalyzer::new(SR_48K_F32, 4);
    let expected_hop = (f64::from(SR_48K_F32) / f64::from(TELEMETRY_SPECTRUM_UPDATE_HZ)) as usize;
    assert_eq!(expected_hop, 800);

    // 1. First non-silent 64-frame callback (`1 kHz`) computes the spectrum immediately.
    let mut block_1k = [0.0_f32; BLOCK_64];
    for (n, s) in block_1k.iter_mut().enumerate() {
        *s = 0.5 * (core::f32::consts::TAU * 1_000.0 * (n as f32) / SR_48K_F32).sin();
    }
    let tracks: [&[f32]; 0] = [];
    let first_spec = analyzer
        .analyze_block(&tracks, &block_1k, &block_1k, 50_000)
        .spectrum_db;
    assert!(
        first_spec.iter().any(|&db| db > TELEMETRY_SILENCE_FLOOR_DB),
        "first non-silent callback must immediately prime the FFT spectrum"
    );

    // 2. Switch signal to `6 kHz` (`sin(pi * n / 4)` hits exact peak `1.0` at `n = 2`) for 5 callbacks
    //    (`5 * 64 = 320 < 800` frames): `peak_db` updates immediately every block, while `spectrum_db`
    //    holds steady until the 800-frame hop!
    let mut block_6k = [0.0_f32; BLOCK_64];
    for (n, s) in block_6k.iter_mut().enumerate() {
        *s = 0.25 * (core::f32::consts::TAU * 6_000.0 * (n as f32) / SR_48K_F32).sin();
    }
    for _ in 0..5 {
        let frame = analyzer.analyze_block(&tracks, &block_6k, &block_6k, 50_000);
        assert!(
            (frame.peak_db - (-12.0412)).abs() < 0.25,
            "peak_db must update every 64-frame callback, got {}",
            frame.peak_db
        );
        assert_eq!(
            frame.spectrum_db, first_spec,
            "spectrum_db must not re-run 4096-point FFT before the 60 Hz hop boundary"
        );
    }

    // 3. Advancing past `TELEMETRY_FFT_SIZE` + hop boundary refreshes spectrum_db to 6 kHz!
    let blocks_to_fill = (TELEMETRY_FFT_SIZE / BLOCK_64) + 2;
    for _ in 0..blocks_to_fill {
        assert_eq!(
            analyzer
                .analyze_block(&tracks, &block_6k, &block_6k, 50_000)
                .active_track_count,
            0
        );
    }
    let refreshed = analyzer.latest_frame();
    assert_ne!(
        refreshed.spectrum_db, first_spec,
        "spectrum_db must refresh once the 60 Hz hop threshold is crossed"
    );
    let (peak_bin_idx, peak_bin_db) = refreshed.dominant_spectrum_bin();
    let center_hz = analyzer.bin_center_frequencies_hz()[peak_bin_idx];
    assert!(
        peak_bin_db > -30.0 && (center_hz - 6_000.0).abs() < 900.0,
        "dominant FFT bin after 6 kHz fill must track ~6 kHz, got {center_hz} Hz ({peak_bin_db} dB)"
    );
}

#[test]
fn test_update_param_checks_single_node_latency_in_o1_instead_of_all_nodes() {
    const NODE_COUNT: usize = 20;

    let mut state = AudioThreadState::new(STEREO_CH, SR_48K);
    assert!(!state.handle_command(AudioCommand::SetRealtimeSafetyChecks(false)));

    let mut ids = Vec::with_capacity(NODE_COUNT);
    let mut lat_handles = Vec::with_capacity(NODE_COUNT);
    let mut query_counters = Vec::with_capacity(NODE_COUNT);
    let mut units = Vec::with_capacity(NODE_COUNT);
    let mut defs = Vec::with_capacity(NODE_COUNT);

    for _ in 0..NODE_COUNT {
        let nid = NodeId::new();
        let (node, lat, queries) = CountingConstantSourceNode::new(0.05);
        let def = node.definition();
        assert!(state.handle_command(AudioCommand::SpawnNode(nid, Box::new(node))));
        ids.push(nid);
        lat_handles.push(lat);
        query_counters.push(queries);
        units.push(ExecutionUnit::Node(nid));
        defs.push((nid, def));
    }

    let wires: Vec<RenderWire> = Vec::new();
    assert!(state.handle_command(AudioCommand::SetMasterOutput(Some(ids[NODE_COUNT - 1]))));
    assert!(state.handle_command(AudioCommand::UpdateTopology {
        wires,
        execution_order: vec![units],
        definitions: defs,
        modulations: Vec::new(),
    }));
    state.pending_rebuild = true;

    // Run 1 initial block so `ensure_allocations(rebuild == true)` populates `latency_samples_cached`.
    let rx = EmptyCommandRx;
    let mut out = vec![0.0_f32; BLOCK_64 * STEREO_CH];
    state.process(&mut out, None, &rx);

    for q in &query_counters {
        q.store(0, Ordering::Relaxed);
    }

    // Dispatch 50 `UpdateParam` commands on node 0 with unchanged latency:
    // ONLY node 0 may be queried (`50` queries on node 0, `0` queries on nodes 1..20!).
    for step in 0..50_u32 {
        let gain = 0.05 + (step as f32) * 0.001;
        assert!(!state.handle_command(AudioCommand::UpdateParam(
            ids[0],
            std::borrow::Cow::Borrowed("gain"),
            gain,
        )));
    }
    assert_eq!(
        query_counters[0].load(Ordering::Relaxed),
        50,
        "target node 0 must check latency_samples() once per UpdateParam"
    );
    let other_queries: usize = query_counters[1..]
        .iter()
        .map(|q| q.load(Ordering::Relaxed))
        .sum();
    assert_eq!(
        other_queries, 0,
        "UpdateParam on node 0 must NOT scan untouched nodes 1..{NODE_COUNT} (got {other_queries} wasted vtable calls)"
    );

    // Now mutate node 0's reported latency to 128 samples and fire one UpdateParam on node 0:
    // `node_latency_differs(0)` detects the change and triggers full PDC recalculation!
    lat_handles[0].store(128, Ordering::Relaxed);
    assert!(!state.handle_command(AudioCommand::UpdateParam(
        ids[0],
        std::borrow::Cow::Borrowed("gain"),
        0.1,
    )));
    assert_eq!(state.latency_samples_cached[0], 128);
}

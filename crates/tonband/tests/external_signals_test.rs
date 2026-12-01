use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    net::UdpSocket,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use rtrb::RingBuffer;
use tonband::{
    AudioCommand, ControlVoltageOutNode, DmxOutNode, MidiEvent, MidiOutputNode, NodeSubsystemRole,
    OscOutNode, RenderSubsystemMask, ShmSinkNode, TimedMidiEvent,
    commands::RenderWire,
    graph::{
        AudioBufferPool, DataBatch, DataValue, ExecutionUnit, GraphNode, NodeId, ProcessContext,
        Transport,
    },
    io::{
        ExternalEndpointConfig, ExternalEndpointRegistry, ExternalIoWorker, ExternalSignalEvent,
        ExternalSignalKind,
        osc::{OscArg, parse_message},
        parse_artnet_dmx_packet, read_shm_external_frame,
    },
    modules::{net_dsp::NetworkDspNode, oscillator::OscillatorNode},
    offline_renderer::OfflineRenderContext,
    shm::ShmRingBuffer,
};

struct ExternalSignalTestAllocator;

static RT_ALLOCS: AtomicUsize = AtomicUsize::new(0);
static RT_DEALLOCS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static TRACK_RT: Cell<bool> = const { Cell::new(false) };
}

// SAFETY: Delegates directly to `std::alloc::System` while counting allocations on tracked threads.
unsafe impl GlobalAlloc for ExternalSignalTestAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRACK_RT.try_with(Cell::get).is_ok_and(|tracked| tracked) {
            RT_ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Forwards directly to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if TRACK_RT.try_with(Cell::get).is_ok_and(|tracked| tracked) {
            RT_DEALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Forwards directly to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: ExternalSignalTestAllocator = ExternalSignalTestAllocator;

#[test]
fn test_external_signal_sinks_zero_alloc_and_loopback_protocols() {
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(128);

    // 1. Verify all external signal sinks report `NodeSubsystemRole::ExternalSignalSink`
    let (osc_prod, mut osc_cons) = RingBuffer::<ExternalSignalEvent>::new(2048);
    let (dmx_prod, mut dmx_cons) = RingBuffer::<ExternalSignalEvent>::new(2048);
    let (shm_prod, mut shm_cons) = RingBuffer::<ExternalSignalEvent>::new(2048);
    let (midi_prod, mut midi_cons) = RingBuffer::<ExternalSignalEvent>::new(2048);
    let (cv_prod, mut cv_cons) = RingBuffer::<ExternalSignalEvent>::new(2048);
    let (net_prod, mut net_cons) = RingBuffer::<ExternalSignalEvent>::new(2048);

    let mut osc_node = OscOutNode::new(0, Some(osc_prod));
    let mut dmx_node = DmxOutNode::new(1, Some(dmx_prod));
    let mut shm_node = ShmSinkNode::new(2, Some(shm_prod));
    let mut midi_node = MidiOutputNode::new(0, Some(midi_prod));
    let mut cv_node = ControlVoltageOutNode::new(0, Some(cv_prod));
    cv_node.hardware_channel = 2;
    cv_node.min_voltage = -10.0;
    cv_node.max_voltage = 10.0;
    cv_node.interface_max_voltage = 10.0;
    let mut net_dsp_node =
        NetworkDspNode::with_producer(String::from("127.0.0.1:9000"), 3, Some(net_prod));

    assert_eq!(
        osc_node.subsystem_role(),
        NodeSubsystemRole::ExternalSignalSink
    );
    assert_eq!(
        dmx_node.subsystem_role(),
        NodeSubsystemRole::ExternalSignalSink
    );
    assert_eq!(
        shm_node.subsystem_role(),
        NodeSubsystemRole::ExternalSignalSink
    );
    assert_eq!(
        midi_node.subsystem_role(),
        NodeSubsystemRole::ExternalSignalSink
    );
    assert_eq!(
        cv_node.subsystem_role(),
        NodeSubsystemRole::ExternalSignalSink
    );
    assert_eq!(
        net_dsp_node.subsystem_role(),
        NodeSubsystemRole::ExternalSignalSink
    );

    let frames = 128usize;
    let channels = 2usize;
    let sample_rate = 48_000.0;
    let transport = Transport {
        bpm: 128.0,
        playing: true,
        ..Transport::default()
    };
    let ctx = ProcessContext {
        sample_rate,
        channels,
        transport: &transport,
        delta_time: frames as f32 / sample_rate as f32,
        ..ProcessContext::default()
    };

    // Pre-warm buffer pool with one block on each node before enabling TrackingAllocator
    {
        let mut osc_in = pool.get_data_batch(7);
        osc_in.push(DataValue::Audio(
            pool.get_audio_buffer_zeroed(frames, channels),
        ));
        osc_in.push(DataValue::Control(0.25)); // arg2
        osc_in.push(DataValue::Control(0.50)); // arg3
        osc_in.push(DataValue::Control(0.75)); // arg4
        osc_in.push(DataValue::Control(120.0)); // rate
        osc_in.push(DataValue::Control(0.001)); // epsilon
        osc_in.push(DataValue::Control(2.0)); // arg_count = 2
        osc_node
            .process_buffer(osc_in, frames, &mut pool, &ctx)
            .return_to_pool(&mut pool);

        let mut dmx_in = pool.get_data_batch(8);
        dmx_in.push(DataValue::Audio(
            pool.get_audio_buffer_zeroed(frames, channels),
        ));
        dmx_in.push(DataValue::Control(1.0)); // ch2
        dmx_in.push(DataValue::Control(0.5)); // ch3
        dmx_in.push(DataValue::Control(0.25)); // ch4
        dmx_in.push(DataValue::Control(1.0)); // universe = 1
        dmx_in.push(DataValue::Control(1.0)); // channel = 1
        dmx_in.push(DataValue::Control(4.0)); // slot_count = 4
        dmx_in.push(DataValue::Control(44.0)); // rate = 44 Hz
        dmx_node
            .process_buffer(dmx_in, frames, &mut pool, &ctx)
            .return_to_pool(&mut pool);

        let mut shm_in = pool.get_data_batch(5);
        shm_in.push(DataValue::Audio(
            pool.get_audio_buffer_zeroed(frames, channels),
        ));
        shm_in.push(DataValue::Control(0.11)); // aux1
        shm_in.push(DataValue::Control(0.22)); // aux2
        shm_in.push(DataValue::Control(4.0)); // channels = 4
        shm_in.push(DataValue::Control(240.0)); // rate = 240 Hz
        shm_node
            .process_buffer(shm_in, frames, &mut pool, &ctx)
            .return_to_pool(&mut pool);

        let mut midi_in = pool.get_data_batch(1);
        let mut midi_buf = pool.get_midi_buffer();
        midi_buf.push(TimedMidiEvent {
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 100.0,
            },
            timing: 0,
        });
        midi_in.push(DataValue::Midi(midi_buf));
        midi_node
            .process_buffer(midi_in, frames, &mut pool, &ctx)
            .return_to_pool(&mut pool);

        let mut cv_in = pool.get_data_batch(1);
        cv_in.push(DataValue::Audio(
            pool.get_audio_buffer_zeroed(frames, channels),
        ));
        cv_node
            .process_buffer(cv_in, frames, &mut pool, &ctx)
            .return_to_pool(&mut pool);

        let mut net_in = pool.get_data_batch(1);
        net_in.push(DataValue::Audio(
            pool.get_audio_buffer_zeroed(frames, channels),
        ));
        net_dsp_node
            .process_buffer(net_in, frames, &mut pool, &ctx)
            .return_to_pool(&mut pool);

        while osc_cons.pop().is_ok() {}
        while dmx_cons.pop().is_ok() {}
        while shm_cons.pop().is_ok() {}
        while midi_cons.pop().is_ok() {}
        while cv_cons.pop().is_ok() {}
        while net_cons.pop().is_ok() {}
    }

    // 2. Run 1,000 blocks across all 6 external signal sinks under `TrackingAllocator`
    RT_ALLOCS.store(0, Ordering::SeqCst);
    RT_DEALLOCS.store(0, Ordering::SeqCst);

    TRACK_RT.with(|c| c.set(true));
    for block_idx in 0..1_000usize {
        let mod_val = ((block_idx as f32) * 0.05).sin() * 0.5 + 0.5;

        // OscOutNode (inputs: in, arg2, arg3, arg4, rate, epsilon, arg_count)
        let mut osc_in: DataBatch = pool.get_data_batch(7);
        let mut osc_audio = pool.get_audio_buffer(frames, channels);
        osc_audio.as_raw_mut().fill(mod_val);
        osc_in.push(DataValue::Audio(osc_audio));
        osc_in.push(DataValue::Control(0.75));
        osc_in.push(DataValue::Control(0.0));
        osc_in.push(DataValue::Control(0.0));
        osc_in.push(DataValue::Control(120.0));
        osc_in.push(DataValue::Control(0.001));
        osc_in.push(DataValue::Control(2.0));
        osc_node
            .process_buffer(osc_in, frames, &mut pool, &ctx)
            .return_to_pool(&mut pool);

        // DmxOutNode (inputs: in, ch2, ch3, ch4, universe, channel, slot_count, rate)
        let mut dmx_in: DataBatch = pool.get_data_batch(8);
        let mut dmx_audio = pool.get_audio_buffer(frames, channels);
        dmx_audio.as_raw_mut().fill(1.0); // slot 0 = 255
        dmx_in.push(DataValue::Audio(dmx_audio));
        dmx_in.push(DataValue::Control(1.0)); // slot 1 = 255
        dmx_in.push(DataValue::Control(0.5)); // slot 2 = ~128
        dmx_in.push(DataValue::Control(0.25)); // slot 3 = 64
        dmx_in.push(DataValue::Control(1.0)); // universe 1
        dmx_in.push(DataValue::Control(1.0)); // start channel 1
        dmx_in.push(DataValue::Control(4.0)); // 4 slots
        dmx_in.push(DataValue::Control(44.0)); // 44 Hz
        dmx_node
            .process_buffer(dmx_in, frames, &mut pool, &ctx)
            .return_to_pool(&mut pool);

        // ShmSinkNode (inputs: in, aux1, aux2, channels, rate)
        let mut shm_in: DataBatch = pool.get_data_batch(5);
        let mut shm_audio = pool.get_audio_buffer(frames, channels);
        shm_audio.as_raw_mut().fill(0.42);
        shm_in.push(DataValue::Audio(shm_audio));
        shm_in.push(DataValue::Control(0.11));
        shm_in.push(DataValue::Control(0.22));
        shm_in.push(DataValue::Control(4.0));
        shm_in.push(DataValue::Control(240.0));
        shm_node
            .process_buffer(shm_in, frames, &mut pool, &ctx)
            .return_to_pool(&mut pool);

        // MidiOutputNode
        let mut midi_in: DataBatch = pool.get_data_batch(1);
        let mut midi_buf = pool.get_midi_buffer();
        if block_idx % 50 == 0 {
            midi_buf.push(TimedMidiEvent {
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 110.0,
                },
                timing: 0,
            });
        }
        midi_in.push(DataValue::Midi(midi_buf));
        midi_node
            .process_buffer(midi_in, frames, &mut pool, &ctx)
            .return_to_pool(&mut pool);

        // ControlVoltageOutNode
        let mut cv_in: DataBatch = pool.get_data_batch(1);
        let mut cv_audio = pool.get_audio_buffer(frames, channels);
        cv_audio.as_raw_mut().fill(mod_val);
        cv_in.push(DataValue::Audio(cv_audio));
        cv_node
            .process_buffer(cv_in, frames, &mut pool, &ctx)
            .return_to_pool(&mut pool);

        // NetworkDspNode
        let mut net_in: DataBatch = pool.get_data_batch(1);
        let mut net_audio = pool.get_audio_buffer(frames, channels);
        net_audio.as_raw_mut().fill(0.25);
        net_in.push(DataValue::Audio(net_audio));
        net_dsp_node
            .process_buffer(net_in, frames, &mut pool, &ctx)
            .return_to_pool(&mut pool);

        while midi_cons.pop().is_ok() {}
        while net_cons.pop().is_ok() {}
    }
    TRACK_RT.with(|c| c.set(false));

    let allocs = RT_ALLOCS.load(Ordering::SeqCst);
    let deallocs = RT_DEALLOCS.load(Ordering::SeqCst);
    assert_eq!(
        allocs, 0,
        "External signal sinks must perform 0 heap allocations on audio thread across 1,000 blocks, got {allocs}"
    );
    assert_eq!(
        deallocs, 0,
        "External signal sinks must perform 0 heap deallocations on audio thread across 1,000 blocks, got {deallocs}"
    );

    // 3. Verify DC step preservation on `ControlVoltageOutNode` (min_voltage = -10V, max_voltage = +10V, interface = 10V)
    {
        let mut cv_step_in = pool.get_data_batch(1);
        let mut step_buf = pool.get_audio_buffer(frames, channels);
        for f in 0..frames {
            // 0.125 in [0..1] -> -7.5V -> -0.75 digital; 0.95 in [0..1] -> +9.0V -> +0.90 digital
            let v = if f < 64 { 0.125 } else { 0.95 };
            step_buf.as_raw_mut()[f * 2] = v;
            step_buf.as_raw_mut()[f * 2 + 1] = v;
        }
        cv_step_in.push(DataValue::Audio(step_buf));

        let mut cv_out = cv_node.process_buffer(cv_step_in, frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = cv_out.pop() else {
            panic!("Expected CV audio output buffer");
        };
        for f in 0..64 {
            let s = out_buf.get(f, 0).expect("sample");
            assert!(
                (s - (-0.75)).abs() < 1e-6,
                "Expected exact DC -0.75 at sample {f}, got {s}"
            );
        }
        for f in 64..frames {
            let s = out_buf.get(f, 0).expect("sample");
            assert!(
                (s - 0.90).abs() < 1e-6,
                "Expected exact DC +0.90 step at sample {f}, got {s}"
            );
        }
        out_buf.recycle(&mut pool);
        cv_out.return_to_pool(&mut pool);

        let mut last_cv_ev = None;
        while let Ok(ev) = cv_cons.pop() {
            last_cv_ev = Some(ev);
        }
        let cv_ev = last_cv_ev.expect("Expected CV ExternalSignalEvent");
        assert_eq!(cv_ev.signal_kind, ExternalSignalKind::CvSample as u8);
        assert_eq!(cv_ev.channel, 2);
        // 0.95 * 20V - 10V = +9.0V
        assert!((cv_ev.values[0] - 9.0).abs() < 1e-4);
    }

    // 4. Verify `ExternalIoWorker` loopback UDP for OSC and Art-Net DMX512 + POSIX SHM IPC
    let osc_recv_sock = UdpSocket::bind("127.0.0.1:0").expect("bind osc_recv_sock");
    osc_recv_sock
        .set_read_timeout(Some(Duration::from_millis(500)))
        .expect("set_read_timeout");
    let osc_target_addr = osc_recv_sock.local_addr().expect("osc local_addr");

    let dmx_recv_sock = UdpSocket::bind("127.0.0.1:0").expect("bind dmx_recv_sock");
    dmx_recv_sock
        .set_read_timeout(Some(Duration::from_millis(500)))
        .expect("set_read_timeout");
    let dmx_target_addr = dmx_recv_sock.local_addr().expect("dmx local_addr");

    let shm_name = format!("/tona_ext_test_{}", std::process::id());
    let mut registry = ExternalEndpointRegistry::new();
    let osc_ep = registry.register(ExternalEndpointConfig::OscUdp {
        target_addr: osc_target_addr.to_string(),
        address_pattern: String::from("/tona/kick/env"),
    });
    let dmx_ep = registry.register(ExternalEndpointConfig::ArtNetUdp {
        target_addr: dmx_target_addr.to_string(),
        universe: 1,
    });
    let shm_ep = registry.register(ExternalEndpointConfig::ShmRing {
        name: shm_name,
        capacity_bytes: 4096,
    });
    assert_eq!(osc_ep, 0);
    assert_eq!(dmx_ep, 1);
    assert_eq!(shm_ep, 2);

    let (mut worker_prod, worker_cons) = RingBuffer::<ExternalSignalEvent>::new(512);
    let worker = ExternalIoWorker::new(worker_cons, registry);
    let actual_shm_name = worker
        .shm_segment_name(shm_ep)
        .expect("shm_segment_name")
        .to_string();
    let worker_handle = worker.spawn_thread(Duration::from_millis(1));

    // Drain OSC, DMX, and SHM events into the worker
    let osc_ev = osc_cons.pop().expect("Expected queued OSC event");
    let dmx_ev = dmx_cons.pop().expect("Expected queued DMX event");
    let shm_ev = shm_cons.pop().expect("Expected queued SHM event");
    worker_prod.push(osc_ev).expect("push osc_ev");
    worker_prod.push(dmx_ev).expect("push dmx_ev");
    worker_prod.push(shm_ev).expect("push shm_ev");

    // 4a. Receive and decode OSC UDP packet via `tonband::io::osc::parse_message`
    let mut udp_buf = [0u8; 1024];
    let (osc_len, _) = osc_recv_sock
        .recv_from(&mut udp_buf)
        .expect("receive OSC UDP packet on localhost");
    let osc_msg = parse_message(&udp_buf[..osc_len]).expect("valid OSC 1.0 packet");
    assert_eq!(osc_msg.address, "/tona/kick/env");
    assert_eq!(
        osc_msg.args.len(),
        2,
        "Expected 2 float args in OSC message, got {:?}",
        osc_msg.args
    );
    assert!(matches!(osc_msg.args[0], OscArg::Float(_)));
    assert!(matches!(osc_msg.args[1], OscArg::Float(v) if (v - 0.75).abs() < 1e-4));

    // 4b. Receive and decode Art-Net OpOutput (0x5000) DMX512 UDP packet
    let (dmx_len, _) = dmx_recv_sock
        .recv_from(&mut udp_buf)
        .expect("receive Art-Net DMX512 UDP packet on localhost");
    let (universe, _seq, dmx_slots) =
        parse_artnet_dmx_packet(&udp_buf[..dmx_len]).expect("valid Art-Net OpOutput 0x5000 packet");
    assert_eq!(&udp_buf[0..8], b"Art-Net\0");
    assert_eq!(u16::from_le_bytes([udp_buf[8], udp_buf[9]]), 0x5000);
    assert_eq!(universe, 1);
    assert_eq!(dmx_slots.len(), 512);
    assert_eq!(dmx_slots[0], 255);
    assert_eq!(dmx_slots[1], 255);
    assert!(dmx_slots[2] >= 127 && dmx_slots[2] <= 128);
    assert_eq!(dmx_slots[3], 64);

    // 4c. Open and read the POSIX shared memory ring buffer written by `ShmSinkNode` -> `ExternalIoWorker`
    let deadline = Instant::now() + Duration::from_millis(500);
    let shm_reader = ShmRingBuffer::open(&actual_shm_name, 4096).expect("open ShmRingBuffer");
    let shm_frame = loop {
        if let Some(frame) = read_shm_external_frame(&shm_reader) {
            break frame;
        }
        assert!(
            Instant::now() < deadline,
            "Timed out waiting for ShmExternalFrame in shared memory"
        );
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!((shm_frame.values[0] - 0.42).abs() < 1e-4);
    assert!((shm_frame.values[1] - 0.42).abs() < 1e-4);
    assert!((shm_frame.values[2] - 0.11).abs() < 1e-4);
    assert!((shm_frame.values[3] - 0.22).abs() < 1e-4);

    let final_worker = worker_handle.stop().expect("stop ExternalIoWorker");
    let stats = final_worker.stats();
    assert!(stats.osc_packets_sent >= 1);
    assert!(stats.dmx_packets_sent >= 1);
    assert!(stats.shm_frames_written >= 1);

    // 5. Verify backward transitive-closure pruning skips all external signal sinks under `HEADLESS_AUDIO_ONLY`
    let mut render_ctx = OfflineRenderContext::new(sample_rate, 2)
        .with_subsystem_mask(RenderSubsystemMask::HEADLESS_AUDIO_ONLY);
    let src_id = NodeId::new();
    let osc_id = NodeId::new();
    let dmx_id = NodeId::new();
    let shm_id = NodeId::new();
    let cv_id = NodeId::new();
    let midi_id = NodeId::new();

    let (p_osc, mut c_osc) = RingBuffer::<ExternalSignalEvent>::new(64);
    let (p_dmx, mut c_dmx) = RingBuffer::<ExternalSignalEvent>::new(64);
    let (p_shm, mut c_shm) = RingBuffer::<ExternalSignalEvent>::new(64);
    let (p_cv, mut c_cv) = RingBuffer::<ExternalSignalEvent>::new(64);
    let (p_midi, mut c_midi) = RingBuffer::<ExternalSignalEvent>::new(64);

    let sender = render_ctx.command_sender();
    sender
        .send(AudioCommand::SpawnNode(
            src_id,
            Box::new(OscillatorNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            osc_id,
            Box::new(OscOutNode::new(0, Some(p_osc))),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            dmx_id,
            Box::new(DmxOutNode::new(1, Some(p_dmx))),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            shm_id,
            Box::new(ShmSinkNode::new(2, Some(p_shm))),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            cv_id,
            Box::new(ControlVoltageOutNode::new(0, Some(p_cv))),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            midi_id,
            Box::new(MidiOutputNode::new(0, Some(p_midi))),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SetMasterOutput(Some(src_id)))
        .unwrap();
    sender
        .send(AudioCommand::UpdateTopology {
            wires: vec![
                RenderWire {
                    source: src_id,
                    source_port: 0,
                    target: osc_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: src_id,
                    source_port: 0,
                    target: dmx_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: src_id,
                    source_port: 0,
                    target: shm_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: src_id,
                    source_port: 0,
                    target: cv_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(src_id)],
                vec![
                    ExecutionUnit::Node(osc_id),
                    ExecutionUnit::Node(dmx_id),
                    ExecutionUnit::Node(shm_id),
                    ExecutionUnit::Node(cv_id),
                    ExecutionUnit::Node(midi_id),
                ],
            ],
            definitions: vec![],
            modulations: vec![],
        })
        .unwrap();

    let rendered = render_ctx.render(0.05, |_| {});
    assert_ne!(rendered.len(), 0);
    assert!(
        c_osc.pop().is_err(),
        "OscOutNode must be pruned in HEADLESS_AUDIO_ONLY"
    );
    assert!(
        c_dmx.pop().is_err(),
        "DmxOutNode must be pruned in HEADLESS_AUDIO_ONLY"
    );
    assert!(
        c_shm.pop().is_err(),
        "ShmSinkNode must be pruned in HEADLESS_AUDIO_ONLY"
    );
    assert!(
        c_cv.pop().is_err(),
        "ControlVoltageOutNode must be pruned in HEADLESS_AUDIO_ONLY"
    );
    assert!(
        c_midi.pop().is_err(),
        "MidiOutputNode must be pruned in HEADLESS_AUDIO_ONLY"
    );
}

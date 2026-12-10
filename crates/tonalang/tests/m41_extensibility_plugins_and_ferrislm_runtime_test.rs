//! Verification of zero-touch `tonalang` module/plugin extensibility and pluggable `ferrisLM`
//! (`agy-bridge` custom `Runtime` + `OpenAI`/`ferrisLM` `/v1/chat/completions`) Co-Producer execution.

extern crate audio_engine as tonband;

use std::{
    io::{Read as _, Write as _},
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use tonalang::{
    agent_tools::{
        CoProducerRunConfig, execute_developer_agent_streaming_configured,
        has_custom_coproducer_agy_bridge, install_coproducer_agy_runtime,
        reset_coproducer_agy_bridge,
    },
    audio_engine_bridge::compile_to_serialized_graph,
    prelude::*,
    types::constants::{MODULE_CLAP, MODULE_VST3, PARAM_PLUGIN_PATH},
};
use tonband::{modules::ModuleDescriptor, prelude::*};

#[audio_node]
#[derive(Debug, Default)]
#[node(
    name = "TestCustomDriveFx",
    doc = "docs/modules/test_custom_drive_fx.md"
)]
#[inputs(audio_in(Audio, required, doc = "Stereo input"))]
#[outputs(audio_out(Audio, required, doc = "Driven stereo output"))]
pub struct TestCustomDriveFxNode {
    #[parameter(label = "Drive", min = 0.5, max = 4.0, default = 1.5)]
    pub drive_gain: f32,
}

impl TestCustomDriveFxNode {
    pub fn process(
        &mut self,
        inputs: TestCustomDriveFxNodeInputs<'_>,
        outputs: &mut TestCustomDriveFxNodeOutputsWriter<'_>,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        let mut out = pool.get_audio_buffer(frames, ctx.channels);
        if let Some(in_buf) = inputs.audio_in {
            for (dst, &src) in out.as_raw_mut().iter_mut().zip(in_buf.as_raw().iter()) {
                *dst = (src * self.drive_gain).tanh();
            }
            pool.return_audio_buffer(in_buf);
        } else {
            out.as_raw_mut().fill(0.0);
        }
        outputs.set_audio_out(out, pool);
    }
}

#[test]
fn test_dynamic_custom_module_registration_and_inline_chain_addressing() {
    // Prime the valid-parameters set BEFORE registration so we verify atomic set refresh on register/unregister.
    assert!(
        !tonalang::audio_engine_bridge::is_valid_module_parameter("drive_gain"),
        "unique custom parameter drive_gain must be unknown prior to register_custom_module"
    );

    register_custom_module(ModuleDescriptor {
        name: "TestCustomDriveFx",
        category: "custom_processor",
        aliases: &["custom_drive"],
        parameter_aliases: &[("amount", "drive_gain")],
        macro_parameters: &["drive_gain"],
        description: "Runtime-registered custom saturation processor.",
        factory: || Box::new(TestCustomDriveFxNode::default()),
    });

    assert!(
        tonalang::audio_engine_bridge::is_valid_module_parameter("drive_gain"),
        "is_valid_module_parameter must immediately recognize newly registered custom parameters"
    );

    let script = r#"
bpm: 124
lead = Saw(cutoff: 2.2khz).test_custom_drive_fx(amount: 2.4)

#intro 1bar {
    lead.test_custom_drive_fx.drive_gain = 3.1
    lead [C4 E4 G4 B4]
}

song {
    #intro
}
"#;

    let compiled = compile(script)
        .graph
        .expect("custom registered module must compile cleanly");
    let fx_node = compiled
        .nodes
        .values()
        .find(|n| n.module_type == "TestCustomDriveFx")
        .expect("inline .test_custom_drive_fx(...) node must exist");
    assert_eq!(
        fx_node.params.get("drive_gain").and_then(|v| v.as_f64()),
        Some(3.1),
        "stage addressing lead.test_custom_drive_fx.drive_gain must resolve on custom category"
    );

    let rendered = render_script(script, 48_000.0, Some(0.4)).expect("render_script succeeds");
    let peak = rendered
        .samples
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > 1.0e-3 && rendered.samples.iter().all(|s| s.is_finite()),
        "custom module audio must be finite and audible, got peak={peak}"
    );

    assert!(unregister_custom_module("TestCustomDriveFx"));
    assert!(
        !tonalang::audio_engine_bridge::is_valid_module_parameter("drive_gain"),
        "is_valid_module_parameter must drop unregistered custom parameters immediately"
    );
}

#[test]
fn test_inline_plugin_fx_chain_stages_and_stage_parameter_addressing() {
    let script = r#"
bpm: 120
lead = Saw(cutoff: 1.8khz)
    .vst3("dummy_vst3.vst3")
    .clap_plugin("dummy_clap.clap")

#main 1bar {
    lead.vst3.p7 = 0.42
    lead.clap_plugin.p3 = 0.65
    lead [C4 E4 G4 C5]
}

song {
    #main
}
"#;

    let res = tonalang::compile_with_missing_policy(
        script,
        tonalang::capabilities::MissingPolicy::Ignore,
    );
    let compiled = res.graph.unwrap_or_else(|| {
        panic!(
            "inline .vst3() and .clap_plugin() FX chains must compile: {:?}",
            res.diagnostics
        )
    });

    let vst_stage = compiled
        .nodes
        .values()
        .find(|n| n.module_type == MODULE_VST3)
        .expect("inline Vst3 stage must exist");
    assert_eq!(
        vst_stage
            .params
            .get(PARAM_PLUGIN_PATH)
            .and_then(|v| v.as_str()),
        Some("dummy_vst3.vst3")
    );
    assert_eq!(
        vst_stage.params.get("p7").and_then(|v| v.as_f64()),
        Some(0.42)
    );

    let clap_stage = compiled
        .nodes
        .values()
        .find(|n| n.module_type == MODULE_CLAP)
        .expect("inline Clap stage must exist");
    assert_eq!(
        clap_stage
            .params
            .get(PARAM_PLUGIN_PATH)
            .and_then(|v| v.as_str()),
        Some("dummy_clap.clap")
    );
    assert_eq!(
        clap_stage.params.get("p3").and_then(|v| v.as_f64()),
        Some(0.65)
    );

    let (serialized, _) = compile_to_serialized_graph(&compiled);
    assert!(serialized.nodes.len() >= 3);
}

#[derive(Clone, Default)]
struct MockFerrisLmAgyRuntime {
    chats_executed: Arc<AtomicUsize>,
}

impl agy_bridge::agent::Runtime for MockFerrisLmAgyRuntime {
    fn create_agent(
        &self,
        agent_id: u64,
        _config: agy_bridge::AgentConfig,
    ) -> impl std::future::Future<
        Output = Result<
            (agy_bridge::agent::AgentId, Vec<agy_bridge::AvailableTool>),
            agy_bridge::Error,
        >,
    > {
        std::future::ready(Ok((agent_id, Vec::new())))
    }

    fn chat(
        &self,
        agent_id: agy_bridge::agent::AgentId,
        _content: &agy_bridge::Content,
    ) -> impl std::future::Future<Output = Result<agy_bridge::ChatResponseHandle, agy_bridge::Error>>
    {
        self.chats_executed.fetch_add(1, Ordering::SeqCst);
        let registry = agy_bridge::runtime::agent_registry(agent_id)
            .expect("custom ToolRegistry must be registered for agent_id");
        let (writer, handle) = agy_bridge::streaming::channel_with_buffer(32);
        tokio::spawn(async move {
            writer
                .emit_thought(String::from("Planning acid bassline via FlmRuntime..."))
                .await;
            let args = serde_json::from_str::<serde_json::Value>(
                r#"{"path":"main.tona","base_rev":1,"start_line":1,"end_line":3,"replacement":"bpm: 130\nroot: C2\nscale: #minor\nbass = Saw(cutoff: 420hz, res: 0.45)\n#loop 1bar {\n    bass [C2 C2 G2 Bb2]\n}\nsong {\n    #loop\n}\n","explanation":"Add driving 130 BPM acid bassline"}"#,
            )
            .expect("valid args JSON");
            writer
                .emit_tool_call(agy_bridge::streaming::ToolCallEvent {
                    name: String::from("propose_workspace_edit"),
                    args: args.clone(),
                    id: Some(String::from("flm-call-1")),
                    canonical_path: None,
                })
                .await;
            let ctx = llm_tool::ToolContext::new();
            let out = registry
                .dispatch("propose_workspace_edit", args, &ctx)
                .await
                .expect("propose_workspace_edit succeeds");
            let raw_content = out.into_content();
            let parsed_res =
                serde_json::from_str::<serde_json::Value>(&raw_content).expect("valid patch JSON");
            writer
                .emit_event(agy_bridge::ResponseEvent::ToolResult(
                    agy_bridge::types::ToolResult {
                        name: String::from("propose_workspace_edit"),
                        id: Some(String::from("flm-call-1")),
                        result: parsed_res,
                        error: None,
                    },
                ))
                .await;
            writer
                .emit_text(String::from(
                    "Added a 130 BPM acid bassline ready to audition.",
                ))
                .await;
        });
        std::future::ready(Ok(handle))
    }

    fn shutdown_agent(
        &self,
        agent_id: agy_bridge::agent::AgentId,
    ) -> impl std::future::Future<Output = Result<(), agy_bridge::Error>> {
        agy_bridge::runtime::remove_agent_bridge_state(agent_id);
        std::future::ready(Ok(()))
    }

    fn cancel(
        &self,
        _agent_id: agy_bridge::agent::AgentId,
    ) -> impl std::future::Future<Output = Result<(), agy_bridge::Error>> {
        std::future::ready(Ok(()))
    }

    fn wait_for_idle(
        &self,
        _agent_id: agy_bridge::agent::AgentId,
    ) -> impl std::future::Future<Output = Result<(), agy_bridge::Error>> {
        std::future::ready(Ok(()))
    }

    fn send(
        &self,
        _agent_id: agy_bridge::agent::AgentId,
        _content: &agy_bridge::Content,
    ) -> impl std::future::Future<Output = Result<(), agy_bridge::Error>> {
        std::future::ready(Ok(()))
    }

    fn signal_idle(
        &self,
        _agent_id: agy_bridge::agent::AgentId,
    ) -> impl std::future::Future<Output = Result<(), agy_bridge::Error>> {
        std::future::ready(Ok(()))
    }

    fn wait_for_wakeup(
        &self,
        _agent_id: agy_bridge::agent::AgentId,
        _timeout: Duration,
    ) -> impl std::future::Future<Output = Result<bool, agy_bridge::Error>> {
        std::future::ready(Ok(false))
    }

    fn history(
        &self,
        _agent_id: agy_bridge::agent::AgentId,
    ) -> impl std::future::Future<Output = Result<Vec<agy_bridge::ConversationMessage>, agy_bridge::Error>>
    {
        std::future::ready(Ok(Vec::new()))
    }

    fn turn_count(
        &self,
        _agent_id: agy_bridge::agent::AgentId,
    ) -> impl std::future::Future<Output = Result<u32, agy_bridge::Error>> {
        std::future::ready(Ok(1))
    }

    fn total_usage(
        &self,
        _agent_id: agy_bridge::agent::AgentId,
    ) -> impl std::future::Future<Output = Result<agy_bridge::UsageMetadata, agy_bridge::Error>>
    {
        std::future::ready(Ok(agy_bridge::UsageMetadata::default()))
    }

    fn last_turn_usage(
        &self,
        _agent_id: agy_bridge::agent::AgentId,
    ) -> impl std::future::Future<Output = Result<agy_bridge::UsageMetadata, agy_bridge::Error>>
    {
        std::future::ready(Ok(agy_bridge::UsageMetadata::default()))
    }

    fn clear_history(
        &self,
        _agent_id: agy_bridge::agent::AgentId,
    ) -> impl std::future::Future<Output = Result<(), agy_bridge::Error>> {
        std::future::ready(Ok(()))
    }
}

#[test]
fn test_pluggable_ferrislm_agy_runtime_and_openai_v1_http_tool_loop() {
    // Part A: Pluggable in-process `agy_bridge::agent::Runtime` (matching `flm_agy_bridge::FlmRuntime`).
    let mock_flm = MockFerrisLmAgyRuntime::default();
    let counter = Arc::clone(&mock_flm.chats_executed);
    install_coproducer_agy_runtime(mock_flm);
    assert!(has_custom_coproducer_agy_bridge());

    let cfg = CoProducerRunConfig {
        session_id: Some(String::from("test_flm_runtime_session")),
        endpoint_url: Some(String::from("http://127.0.0.1:18080/v1")),
        model: Some(String::from("qwen3.5-coder")),
        context_clip_id: None,
        task_mode: None,
        request_id: Some(String::from("req-flm-1")),
        replace_workspace_if_empty: false,
    };
    let resp = execute_developer_agent_streaming_configured(
        "Add a 130 BPM acid bassline",
        r#"bpm: 128
root: C2
scale: #minor
"#,
        128.0,
        "C2",
        "minor",
        &cfg,
        |_| {},
    );
    reset_coproducer_agy_bridge();
    assert!(!has_custom_coproducer_agy_bridge());

    assert_eq!(counter.load(Ordering::SeqCst), 1);
    assert_eq!(resp.status, "success", "error: {:?}", resp.error);
    assert_eq!(resp.proposed_patches.len(), 1);
    assert!(
        resp.proposed_patches[0]
            .formatted_source
            .contains("bpm: 130")
    );
    assert!(resp.proposed_patches[0].peak_dbfs.is_finite());

    // Part B: Out-of-the-box `flm serve` / OpenAI `/v1/chat/completions` multi-turn tool loop!
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    let round_counter = Arc::new(AtomicUsize::new(0));
    let round_counter_srv = Arc::clone(&round_counter);

    let server_thread = std::thread::spawn(move || {
        for _ in 0..3 {
            let (mut stream, _) = listener.accept().expect("accept HTTP request");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("set read timeout");
            let mut req_buf = Vec::new();
            let mut tmp = [0_u8; 4096];
            let mut expected_total = None;
            loop {
                let n = match stream.read(&mut tmp) {
                    Ok(count) => count,
                    Err(err)
                        if matches!(
                            err.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        break;
                    }
                    Err(err) => panic!("mock HTTP server read failed: {err}"),
                };
                if n == 0 {
                    break;
                }
                req_buf.extend_from_slice(&tmp[..n]);
                if expected_total.is_none()
                    && let Some(h_end) = req_buf.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    let head = String::from_utf8_lossy(&req_buf[..h_end]);
                    let mut cl = 0_usize;
                    for l in head.lines() {
                        if let Some((k, v)) = l.split_once(':')
                            && k.trim().eq_ignore_ascii_case("content-length")
                        {
                            cl = v.trim().parse::<usize>().expect("valid Content-Length");
                            break;
                        }
                    }
                    expected_total = Some(h_end + 4 + cl);
                }
                if let Some(tot) = expected_total
                    && req_buf.len() >= tot
                {
                    break;
                }
            }
            let req_text = String::from_utf8_lossy(&req_buf);
            let body_json = if req_text.starts_with("GET /v1/models") {
                String::from(r#"{"data":[{"id":"ferrislm-qwen3.5"}]}"#)
            } else {
                let step = round_counter_srv.fetch_add(1, Ordering::SeqCst);
                assert!(
                    req_text.contains("\"propose_workspace_edit\""),
                    "request must advertise #[llm_tool] schemas: {req_text}"
                );
                if step == 0 {
                    String::from(
                        r#"{"id":"cmpl-1","model":"ferrislm-qwen3.5","choices":[{"index":0,"message":{"role":"assistant","reasoning_content":"Inspecting workspace and proposing groove.","tool_calls":[{"id":"call_edit_1","type":"function","function":{"name":"propose_workspace_edit","arguments":"{\"path\":\"main.tona\",\"base_rev\":1,\"start_line\":1,\"end_line\":3,\"replacement\":\"bpm: 126\\nroot: D2\\nscale: #dorian\\npad = Saw(voices: 4, cutoff: 1.6khz)\\n#intro 1bar {\\n    pad [<D3 F3 A3 C4>]\\n}\\nsong {\\n    #intro\\n}\\n\",\"explanation\":\"Add warm Dorian pad\"}"}}]}}]}"#,
                    )
                } else {
                    assert!(
                        req_text.contains("\"role\":\"tool\"") && req_text.contains("call_edit_1"),
                        "round 2 must include tool execution result: {req_text}"
                    );
                    String::from(
                        r#"{"id":"cmpl-2","model":"ferrislm-qwen3.5","choices":[{"index":0,"message":{"role":"assistant","content":"Staged a warm D Dorian pad patch for audition."}}]}"#,
                    )
                }
            };
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body_json.len(),
                body_json
            );
            stream
                .write_all(http_resp.as_bytes())
                .expect("write HTTP response");
        }
    });

    let http_cfg = CoProducerRunConfig {
        session_id: Some(String::from("test_flm_http_v1_session")),
        endpoint_url: Some(format!("http://{addr}/v1")),
        model: None, // Also exercises `/v1/models` auto-discovery!
        context_clip_id: None,
        task_mode: None,
        request_id: Some(String::from("req-flm-http-1")),
        replace_workspace_if_empty: false,
    };
    let http_resp = execute_developer_agent_streaming_configured(
        "Create a warm Dorian pad",
        r#"bpm: 120
root: C2
scale: #minor
"#,
        120.0,
        "C2",
        "minor",
        &http_cfg,
        |_| {},
    );
    server_thread.join().expect("mock flm serve thread joins");

    assert_eq!(round_counter.load(Ordering::SeqCst), 2);
    assert_eq!(http_resp.status, "success", "error: {:?}", http_resp.error);
    assert_eq!(http_resp.proposed_patches.len(), 1);
    assert!(
        http_resp.proposed_patches[0]
            .formatted_source
            .contains("scale: #dorian")
    );
    assert!(http_resp.text.contains("Dorian pad"));
}

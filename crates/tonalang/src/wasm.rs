#[cfg(feature = "wasm")]
use alloc::vec::Vec;

#[cfg(feature = "wasm")]
use serde::Serialize;
#[cfg(feature = "wasm")]
use wasm_bindgen::prelude::*;

#[cfg(feature = "wasm")]
use crate::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};

#[cfg(feature = "wasm")]
#[derive(Debug, Serialize)]
struct OfflineRenderStereoPcm {
    left: Vec<f32>,
    right: Vec<f32>,
}

#[cfg(feature = "wasm")]
#[wasm_bindgen]
#[must_use]
pub fn compile_tona_script(code: &str) -> JsValue {
    let res = compile(code);
    serde_wasm_bindgen::to_value(&res).unwrap_or(JsValue::NULL)
}

#[cfg(feature = "wasm")]
#[wasm_bindgen]
#[must_use]
pub fn get_tona_completions(prefix: &str) -> JsValue {
    let completions = crate::completion::get_completions(prefix);
    serde_wasm_bindgen::to_value(&completions).unwrap_or(JsValue::NULL)
}

#[cfg(feature = "wasm")]
#[wasm_bindgen]
#[must_use]
pub fn get_tona_completions_at(source: &str, line: usize, col: usize) -> JsValue {
    let completions = crate::completion::get_completions_at(source, line, col);
    serde_wasm_bindgen::to_value(&completions).unwrap_or(JsValue::NULL)
}

/// Documented standard-library catalog (instruments, drum kits, FX chains, fills).
#[cfg(feature = "wasm")]
#[wasm_bindgen]
#[must_use]
pub fn get_tona_stdlib_catalog() -> JsValue {
    serde_wasm_bindgen::to_value(&crate::stdlib::catalog()).unwrap_or(JsValue::NULL)
}

#[cfg(feature = "wasm")]
#[wasm_bindgen]
#[must_use]
pub fn get_tona_hover_info(source: &str, line: usize, column: usize) -> JsValue {
    let hover = crate::completion::get_hover_info(source, line, column);
    serde_wasm_bindgen::to_value(&hover).unwrap_or(JsValue::NULL)
}

#[cfg(feature = "wasm")]
#[wasm_bindgen]
#[must_use]
pub fn get_tona_semantic_tokens(source: &str) -> JsValue {
    let tokens = crate::completion::get_semantic_tokens(source);
    serde_wasm_bindgen::to_value(&tokens).unwrap_or(JsValue::NULL)
}

#[cfg(feature = "wasm")]
#[wasm_bindgen]
#[must_use]
pub fn compile_to_audio_engine_graph(code: &str) -> JsValue {
    let res = compile(code);
    if let Some(graph) = &res.graph {
        let (serialized_graph, node_id_map) =
            crate::audio_engine_bridge::compile_to_serialized_graph(graph);
        serde_wasm_bindgen::to_value(&(serialized_graph, node_id_map)).unwrap_or(JsValue::NULL)
    } else {
        JsValue::NULL
    }
}

#[cfg(feature = "wasm")]
#[wasm_bindgen]
#[must_use]
pub fn analyze_audio_buffer(samples: &[f32], sample_rate: f32) -> JsValue {
    let analyzer = AudioAnalyzer::new(sample_rate);
    let analysis = analyzer.analyze(samples, samples, 120.0);
    serde_wasm_bindgen::to_value(&analysis).unwrap_or(JsValue::NULL)
}

#[cfg(feature = "wasm")]
#[wasm_bindgen]
#[derive(Debug)]
pub struct TonalangRuntimeWasm {
    inner: AudioRuntime,
}

#[cfg(feature = "wasm")]
#[wasm_bindgen]
impl TonalangRuntimeWasm {
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        Self {
            inner: AudioRuntime::new(sample_rate),
        }
    }

    pub fn load_script(&mut self, code: &str, smooth: bool) -> JsValue {
        let res = compile(code);
        if let Some(graph) = res.graph.clone() {
            self.inner.load_graph(graph, smooth);
        }
        serde_wasm_bindgen::to_value(&res).unwrap_or(JsValue::NULL)
    }

    #[expect(
        clippy::missing_const_for_fn,
        reason = "wasm_bindgen methods cannot be declared const fn"
    )]
    pub fn play(&mut self) {
        self.inner.play();
    }

    #[expect(
        clippy::missing_const_for_fn,
        reason = "wasm_bindgen methods cannot be declared const fn"
    )]
    pub fn pause(&mut self) {
        self.inner.pause();
    }

    pub fn stop(&mut self) {
        self.inner.stop();
    }

    pub fn process(&mut self, output_l: &mut [f32], output_r: &mut [f32]) {
        self.inner.process(output_l, output_r);
    }

    #[must_use]
    pub fn get_scope_buffer(&self) -> Vec<f32> {
        self.inner.scope_buffer.clone()
    }

    #[must_use]
    pub fn get_spectrum_buffer(&self) -> Vec<f32> {
        self.inner.spectrum_buffer.clone()
    }

    pub fn hot_reload_quantized(&mut self, code: &str, quantize_bars: f64) -> JsValue {
        let res = compile(code);
        if let Some(graph) = res.graph.clone() {
            self.inner.hot_reload_quantized(graph, quantize_bars);
        }
        serde_wasm_bindgen::to_value(&res).unwrap_or(JsValue::NULL)
    }

    #[must_use]
    #[expect(
        clippy::missing_const_for_fn,
        reason = "wasm_bindgen methods cannot be declared const fn"
    )]
    pub fn get_current_beat(&self) -> f64 {
        self.inner.current_beat
    }

    #[must_use]
    #[expect(
        clippy::missing_const_for_fn,
        reason = "wasm_bindgen methods cannot be declared const fn"
    )]
    pub fn get_bpm(&self) -> f64 {
        self.inner.bpm
    }

    #[must_use]
    #[expect(
        clippy::missing_const_for_fn,
        reason = "wasm_bindgen methods cannot be declared const fn"
    )]
    pub fn is_running(&self) -> bool {
        self.inner.is_running
    }

    #[must_use]
    pub fn render_offline(&mut self, duration_secs: f32) -> JsValue {
        let (left, right) = self.inner.render_offline(duration_secs);
        serde_wasm_bindgen::to_value(&OfflineRenderStereoPcm { left, right })
            .unwrap_or(JsValue::NULL)
    }
}

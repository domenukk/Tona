use core::ffi::c_void;
use std::{collections::BTreeMap, io::Cursor};

use clap_sys::stream::{clap_istream, clap_ostream};

use super::{
    TonaRackClapPlugin,
    extensions::{
        deserialize_state_bytes, read_all_clap_istream, serialize_export_state,
        write_all_clap_ostream,
    },
};
use crate::{
    audio::persistence::{ExportGraphData, ExportNode},
    core::state::WireData,
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;
const TEST_FREQ_HZ: f32 = 4_186.01;
const TEST_NUM_SAMPLES: usize = 4_096;

extern "C" fn vec_write_cb(stream: *const clap_ostream, buffer: *const c_void, size: u64) -> i64 {
    // SAFETY: Test owns `Vec<u8>` in `stream.ctx` and passes valid `buffer` of `size` bytes.
    let (sink, slice) = unsafe {
        (
            &mut *(*stream).ctx.cast::<Vec<u8>>(),
            core::slice::from_raw_parts(buffer.cast::<u8>(), size as usize),
        )
    };
    sink.extend_from_slice(slice);
    slice.len() as i64
}

extern "C" fn cursor_read_cb(stream: *const clap_istream, buffer: *mut c_void, size: u64) -> i64 {
    // SAFETY: Test owns `Cursor<Vec<u8>>` in `stream.ctx` and passes writable `buffer` of `size` bytes.
    let (cursor, slice) = unsafe {
        (
            &mut *(*stream).ctx.cast::<Cursor<Vec<u8>>>(),
            core::slice::from_raw_parts_mut(buffer.cast::<u8>(), size as usize),
        )
    };
    std::io::Read::read(cursor, slice).map_or(-1, |n| n as i64)
}

#[test]
fn clap_state_stream_roundtrips_export_graph_data() {
    let osc_id = uuid::Uuid::from_u128(0x101);
    let out_id = uuid::Uuid::from_u128(0x202);
    let mut parameters = BTreeMap::new();
    parameters.insert("cutoff".to_string(), 1_200.0_f32);
    let original = ExportGraphData {
        nodes: vec![
            ExportNode {
                uuid: osc_id,
                module_name: "Oscillator".to_string(),
                parameters,
                sample_path: None,
            },
            ExportNode {
                uuid: out_id,
                module_name: "AudioOut".to_string(),
                parameters: BTreeMap::new(),
                sample_path: None,
            },
        ],
        wires: vec![WireData {
            source_node: osc_id,
            source_port: "Out".to_string(),
            dest_node: out_id,
            dest_port: "In".to_string(),
            color: bevy::color::LinearRgba::WHITE,
        }],
    };

    let bytes = serialize_export_state(&original).expect("serialize state");
    assert!(!bytes.is_empty(), "serialized CLAP state must be non-empty");

    let mut sink: Vec<u8> = Vec::new();
    let out_stream = clap_ostream {
        ctx: (&raw mut sink).cast::<c_void>(),
        write: Some(vec_write_cb),
    };
    assert!(write_all_clap_ostream(&raw const out_stream, &bytes));

    let mut cursor = Cursor::new(sink);
    let in_stream = clap_istream {
        ctx: (&raw mut cursor).cast::<c_void>(),
        read: Some(cursor_read_cb),
    };
    let raw_read = read_all_clap_istream(&raw const in_stream).expect("read CLAP stream");
    let restored = deserialize_state_bytes(&raw_read).expect("deserialize state");

    assert_eq!(restored.nodes.len(), 2);
    assert_eq!(restored.wires.len(), 1);
    assert_eq!(restored.nodes[0].uuid, osc_id);
    assert_eq!(restored.nodes[0].module_name, "Oscillator");
    assert_eq!(
        restored.nodes[0].parameters.get("cutoff"),
        Some(&1_200.0_f32)
    );
    assert_eq!(restored.wires[0].dest_node, out_id);
}

#[test]
fn clap_polyblep_saw_reduces_step_discontinuity_vs_naive_saw() {
    let dt = TEST_FREQ_HZ / TEST_SAMPLE_RATE;
    let mut phase = 0.0_f32;
    let mut prev_blep = 0.0_f32;
    let mut prev_naive = 0.0_f32;
    let mut max_diff_blep = 0.0_f32;
    let mut max_diff_naive = 0.0_f32;
    for i in 0..TEST_NUM_SAMPLES {
        let blep = crate::audio::plugin_synth::bandlimited_saw(phase, dt);
        let naive = 2.0 * phase - 1.0;
        assert!(blep.is_finite());
        if i > 0 {
            max_diff_blep = max_diff_blep.max((blep - prev_blep).abs());
            max_diff_naive = max_diff_naive.max((naive - prev_naive).abs());
        }
        prev_blep = blep;
        prev_naive = naive;
        phase = (phase + dt).fract();
    }
    assert!(
        max_diff_blep < max_diff_naive * 0.85,
        "PolyBLEP saw must smooth wrap discontinuity: blep={max_diff_blep:.4} vs naive={max_diff_naive:.4}"
    );
}

#[test]
fn clap_descriptor_exposes_null_terminated_features() {
    let raw = TonaRackClapPlugin::raw_descriptor();
    assert!(!raw.features.is_null());
    // SAFETY: `TONARACK_CLAP_FEATURES` has 3 non-null entries followed by a NULL sentinel at index 3.
    unsafe {
        for idx in 0..3 {
            assert!(!(*raw.features.add(idx)).is_null());
        }
        assert!(
            (*raw.features.add(3)).is_null(),
            "CLAP features array must end with NULL"
        );
    }
}

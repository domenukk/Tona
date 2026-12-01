use std::{fmt::Write as _, fs};

use super::*;

/// Verifies that every writable (`SHF_WRITE`) `SHT_PROGBITS` / `SHT_NOBITS` section in an
/// emitted 64-bit little-endian ELF object carries `sh_addralign >= 16`.
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    target_endian = "little"
))]
fn assert_elf64_writable_data_sections_aligned_16(elf: &[u8]) {
    const SHT_PROGBITS: u32 = 1;
    const SHT_NOBITS: u32 = 8;
    const SHF_WRITE: u64 = 0x1;
    const SHF_ALLOC: u64 = 0x2;
    assert_eq!(&elf[0..4], b"\x7fELF");
    let e_shoff = u64::from_le_bytes(elf[40..48].try_into().expect("e_shoff")) as usize;
    let e_shentsize = u16::from_le_bytes(elf[58..60].try_into().expect("e_shentsize")) as usize;
    let e_shnum = u16::from_le_bytes(elf[60..62].try_into().expect("e_shnum")) as usize;
    let mut writable_count = 0_usize;
    for idx in 0..e_shnum {
        let base = e_shoff + idx * e_shentsize;
        let sh_type = u32::from_le_bytes(elf[base + 4..base + 8].try_into().expect("sh_type"));
        let sh_flags = u64::from_le_bytes(elf[base + 8..base + 16].try_into().expect("sh_flags"));
        let sh_size = u64::from_le_bytes(elf[base + 32..base + 40].try_into().expect("sh_size"));
        let sh_addralign =
            u64::from_le_bytes(elf[base + 48..base + 56].try_into().expect("sh_addralign"));
        if (sh_type == SHT_PROGBITS || sh_type == SHT_NOBITS)
            && (sh_flags & (SHF_WRITE | SHF_ALLOC)) == (SHF_WRITE | SHF_ALLOC)
            && sh_size > 0
        {
            writable_count += 1;
            assert!(
                sh_addralign >= 16,
                "Writable ELF section #{idx} (type={sh_type}, size={sh_size}) alignment {sh_addralign} < 16"
            );
        }
    }
    assert!(
        writable_count >= 2,
        "Expected .data (node_states) and .bss (node_out_*/tmp_in_buf) sections, saw {writable_count}"
    );
}

fn temp_output_path(dir: &tempfile::TempDir, file_name: &str) -> String {
    dir.path()
        .join(file_name)
        .to_str()
        .expect("UTF-8 tempdir path")
        .to_string()
}

struct HostCCompiler {
    program: String,
    msvc_style: bool,
}

impl HostCCompiler {
    fn discover() -> Self {
        let target_env = format!("CC_{}", target_lexicon::HOST.to_string().replace('-', "_"));
        let mut candidates: Vec<String> = Vec::new();
        for env_key in [target_env.as_str(), "CC"] {
            if let Some(os_val) = std::env::var_os(env_key) {
                let val = os_val.to_string_lossy();
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    candidates.push(trimmed.to_string());
                }
            }
        }
        let defaults: &[&str] = if cfg!(windows) {
            &["clang-cl", "clang", "gcc", "cc", "cl"]
        } else {
            &["cc", "clang", "gcc"]
        };
        for &name in defaults {
            candidates.push(name.to_string());
        }

        for candidate in candidates {
            let file_stem = match std::path::Path::new(&candidate)
                .file_stem()
                .and_then(|s| s.to_str())
            {
                Some(stem) => stem.to_ascii_lowercase(),
                None => String::new(),
            };
            let msvc_style = matches!(file_stem.as_str(), "clang-cl" | "cl");
            let probe_arg = if file_stem == "cl" { "/?" } else { "--version" };
            let is_working = match std::process::Command::new(&candidate)
                .arg(probe_arg)
                .output()
            {
                Ok(out) => out.status.success(),
                Err(_probe_err) => false,
            };
            if is_working {
                return Self {
                    program: candidate,
                    msvc_style,
                };
            }
        }
        panic!(
            "no working host C compiler found (checked CC_<target>, CC, and standard PATH compilers)"
        );
    }

    fn check_c11_syntax(&self, c_file: &std::path::Path) -> std::process::ExitStatus {
        let mut cmd = std::process::Command::new(&self.program);
        if self.msvc_style {
            cmd.args(["/nologo", "/TC", "/std:c11", "/Zs", "/W3", "/WX"])
                .arg(c_file);
        } else {
            cmd.args(["-std=c11", "-fsyntax-only", "-Wall", "-Werror"])
                .arg(c_file);
        }
        cmd.status().expect("C compiler syntax check")
    }

    fn link_executable(
        &self,
        tmp_dir: &std::path::Path,
        driver: &std::path::Path,
        patch_input: &std::path::Path,
        out_exe: &std::path::Path,
    ) -> std::process::ExitStatus {
        let mut cmd = std::process::Command::new(&self.program);
        if self.msvc_style {
            let mut obj_dir = tmp_dir.to_string_lossy().into_owned();
            if !obj_dir.ends_with(std::path::MAIN_SEPARATOR) {
                obj_dir.push(std::path::MAIN_SEPARATOR);
            }
            cmd.args(["/nologo", "/std:c11"])
                .arg(format!("/Fo:{obj_dir}"))
                .arg(driver)
                .arg(patch_input)
                .arg(format!("/Fe:{}", out_exe.display()));
        } else {
            cmd.arg(driver)
                .arg(patch_input)
                .arg("-lm")
                .arg("-o")
                .arg(out_exe);
        }
        cmd.status().expect("link executable")
    }
}

#[test]
fn test_compile_patch() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let json_str = r#"{
        "nodes": {
            "00000000-0000-0000-0000-000000000000": {
                "id": "00000000-0000-0000-0000-000000000000",
                "module_type": "OscillatorNode",
                "parameters": {},
                "position": [0.0, 0.0]
            }
        },
        "wires": []
    }"#;

    let output_path = temp_output_path(&tmp, "test_patch.o");
    let target = target_lexicon::HOST.to_string();

    compile_patch(json_str, &output_path, &target).expect("compile_patch");
    let meta = fs::metadata(&output_path).expect("output metadata");
    assert!(meta.len() > 0);
}

#[test]
fn test_compile_patch_more_than_32_nodes() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut json_str = String::from(r#"{"nodes": {"#);
    for i in 0..35 {
        write!(
            json_str,
            r#""00000000-0000-0000-0000-0000000000{i:02x}": {{
                "id": "00000000-0000-0000-0000-0000000000{i:02x}",
                "module_type": "OscillatorNode",
                "parameters": {{}},
                "position": [0.0, 0.0]
            }}"#
        )
        .expect("write node json");
        if i < 34 {
            json_str.push(',');
        }
    }
    json_str.push_str(r#"}, "wires": []}"#);

    let output_path = temp_output_path(&tmp, "test_patch_35.c");
    compile_patch(&json_str, &output_path, "c-fallback").expect("compile >32 nodes");
    let c_code = fs::read_to_string(&output_path).expect("read C output");
    assert!(c_code.contains("static void* node_states[35];"));
    assert!(c_code.contains("i < 35"));
}

#[test]
fn test_compile_patch_feedback_loop_from_last_node() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let json_str = r#"{
        "nodes": {
            "00000000-0000-0000-0000-000000000001": {
                "id": "00000000-0000-0000-0000-000000000001",
                "module_type": "MixerNode",
                "parameters": {},
                "position": [0.0, 0.0]
            },
            "00000000-0000-0000-0000-000000000002": {
                "id": "00000000-0000-0000-0000-000000000002",
                "module_type": "DelayNode",
                "parameters": {},
                "position": [100.0, 0.0]
            }
        },
        "wires": [
            {
                "source_node": "00000000-0000-0000-0000-000000000001",
                "source_port": "out",
                "target_node": "00000000-0000-0000-0000-000000000002",
                "target_port": "in"
            },
            {
                "source_node": "00000000-0000-0000-0000-000000000002",
                "source_port": "out",
                "target_node": "00000000-0000-0000-0000-000000000001",
                "target_port": "in"
            }
        ]
    }"#;

    let c_output_path = temp_output_path(&tmp, "test_patch_feedback.c");
    compile_patch(json_str, &c_output_path, "c-fallback").expect("C feedback compile");
    let c_code = fs::read_to_string(&c_output_path).expect("read feedback C");
    assert!(c_code.contains(&format!(
        "static _Alignas(16) float node_out_0[{MAX_SAMPLES}] = {{0}};"
    )));
    assert!(c_code.contains(&format!(
        "static _Alignas(16) float node_out_1[{MAX_SAMPLES}] = {{0}};"
    )));

    let obj_output_path = temp_output_path(&tmp, "test_patch_feedback.o");
    compile_patch(
        json_str,
        &obj_output_path,
        &target_lexicon::HOST.to_string(),
    )
    .expect("Cranelift feedback compile");
}

#[test]
fn test_compile_patch_parameters_and_port_routing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let json_str = r#"{
        "nodes": {
            "00000000-0000-0000-0000-000000000001": {
                "id": "00000000-0000-0000-0000-000000000001",
                "module_type": "LfoNode",
                "parameters": {"rate": 4.5},
                "position": [0.0, 0.0]
            },
            "00000000-0000-0000-0000-000000000002": {
                "id": "00000000-0000-0000-0000-000000000002",
                "module_type": "FilterSelectionNode",
                "parameters": {"cutoff": 1200.0, "resonance": 0.7},
                "position": [100.0, 0.0]
            }
        },
        "wires": [
            {
                "source_node": "00000000-0000-0000-0000-000000000001",
                "source_port": "out_r",
                "target_node": "00000000-0000-0000-0000-000000000002",
                "target_port": "cutoff"
            }
        ]
    }"#;

    let c_output_path = temp_output_path(&tmp, "test_patch_params_ports.c");
    compile_patch(json_str, &c_output_path, "c-fallback").expect("C params/ports compile");
    let c_code = fs::read_to_string(&c_output_path).expect("read C");
    assert!(c_code.contains("aot_set_param_lfonode(node_states[0], \"rate\", 4, 4.500000f);"));
    assert!(c_code.contains(
        "aot_set_param_filterselectionnode(node_states[1], \"cutoff\", 6, 1200.000000f);"
    ));
    assert!(c_code.contains(
        "aot_set_param_filterselectionnode(node_states[1], \"cutoff\", 6, node_out_0[1]);"
    ));

    let obj_output_path = temp_output_path(&tmp, "test_patch_params_ports.o");
    compile_patch(
        json_str,
        &obj_output_path,
        &target_lexicon::HOST.to_string(),
    )
    .expect("Cranelift params/ports compile");
}

#[test]
fn ml89_compiler_rejects_injection_nonfinite_dangling_wires_escapes_and_aligns_16() {
    // 1. Module type C injection & non-ASCII/empty identifiers rejected.
    for bad_mod in ["osc); int pwned(void", "", "osc-node", "osc node", "osc\"x"] {
        let injected = format!(
            r#"{{"nodes":{{"00000000-0000-0000-0000-000000000001":{{"id":"00000000-0000-0000-0000-000000000001","module_type":{bad_mod:?},"parameters":{{}},"position":[0.0,0.0]}}}},"wires":[]}}"#
        );
        assert!(
            parse_graph(&injected).is_err(),
            "module_type {bad_mod:?} outside [A-Za-z0-9_]+ must be rejected"
        );
    }

    // 2. Dangling wire source/target and unknown order ID rejected without panic.
    for (src, tgt) in [
        (
            "00000000-0000-0000-0000-000000000099",
            "00000000-0000-0000-0000-000000000001",
        ),
        (
            "00000000-0000-0000-0000-000000000001",
            "00000000-0000-0000-0000-000000000088",
        ),
    ] {
        let dangling = format!(
            r#"{{"nodes":{{"00000000-0000-0000-0000-000000000001":{{"id":"00000000-0000-0000-0000-000000000001","module_type":"OscillatorNode","parameters":{{}},"position":[0.0,0.0]}}}},"wires":[{{"source_node":"{src}","source_port":"out","target_node":"{tgt}","target_port":"in"}}]}}"#
        );
        assert!(
            parse_graph(&dangling).is_err(),
            "Dangling wire {src}->{tgt} must return Err without panicking"
        );
    }

    // 3. C string literal escaping & nested comment `*/*/` break-out sanitization.
    let escaped_json = r#"{
        "nodes": {
            "00000000-0000-0000-0000-000000000001": {
                "id": "00000000-0000-0000-0000-000000000001",
                "module_type": "Lfo_Node_1",
                "parameters": {"bad\"param\\x\n": 1.0},
                "position": [0.0, 0.0]
            },
            "00000000-0000-0000-0000-000000000002": {
                "id": "00000000-0000-0000-0000-000000000002",
                "module_type": "Filter_Node_2",
                "parameters": {},
                "position": [1.0, 0.0]
            }
        },
        "wires": [
            {
                "source_node": "00000000-0000-0000-0000-000000000001",
                "source_port": "out */*/ pwn(); /*",
                "target_node": "00000000-0000-0000-0000-000000000002",
                "target_port": "cut\"off */"
            }
        ]
    }"#;
    let parsed = parse_graph(escaped_json).expect("valid escaped graph");
    let order = toposort(&parsed).expect("toposort");
    let c_src = emit_c(&parsed, &order).expect("emit_c");
    let comment_line = c_src
        .lines()
        .find(|l| l.contains("/* wire "))
        .expect("comment line");
    let before_call = comment_line
        .split("aot_set_param_")
        .next()
        .expect("comment prefix");
    assert!(
        before_call.matches("/*").count() == 1 && before_call.matches("*/").count() == 1,
        "Sanitized C comment must never break out before aot_set_param_:\n{comment_line}"
    );
    assert!(c_src.contains(r#""bad\"param\\x\n", 12"#));
    assert!(c_src.contains(r#""cut\"off */", 10"#));
    let host_cc = HostCCompiler::discover();
    {
        let tmp_c = tempfile::tempdir().expect("tempdir c syntax");
        let c_file = tmp_c.path().join("escaped.c");
        fs::write(&c_file, &c_src).expect("write escaped.c");
        assert!(
            host_cc.check_c11_syntax(&c_file).success(),
            "Escaped/sanitized C output must compile cleanly with warnings-as-errors:\n{c_src}"
        );
    }

    // 4. Non-finite float params (NaN, Inf, -Inf) rejected cleanly in both backends.
    let host = target_lexicon::HOST.to_string();
    for bad_f in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut bad_graph = parse_graph(
            r#"{"nodes":{"00000000-0000-0000-0000-000000000001":{"id":"00000000-0000-0000-0000-000000000001","module_type":"GainNode","parameters":{},"position":[0.0,0.0]}},"wires":[]}"#,
        )
        .expect("base graph");
        bad_graph.sorted_nodes[0]
            .1
            .parameters
            .insert(String::from("gain"), bad_f);
        let ord = vec![bad_graph.sorted_nodes[0].0];
        assert!(emit_c(&bad_graph, &ord).is_err());
        assert!(emit_cranelift(&bad_graph, &ord, &host).is_err());
    }

    // 5. Verify 16-byte alignment on `node_states`, `node_out_*`, and `tmp_in_buf` AND
    //    channel-selective Cranelift routing (`out_r -> in_l`, `out_l -> in_r`) compiles & links!
    let stereo_split_json = r#"{
        "nodes": {
            "00000000-0000-0000-0000-000000000001": {
                "id": "00000000-0000-0000-0000-000000000001",
                "module_type": "SrcNode",
                "parameters": {},
                "position": [0.0, 0.0]
            },
            "00000000-0000-0000-0000-000000000002": {
                "id": "00000000-0000-0000-0000-000000000002",
                "module_type": "SwapSinkNode",
                "parameters": {},
                "position": [1.0, 0.0]
            }
        },
        "wires": [
            {
                "source_node": "00000000-0000-0000-0000-000000000001",
                "source_port": "out_r",
                "target_node": "00000000-0000-0000-0000-000000000002",
                "target_port": "in_l"
            },
            {
                "source_node": "00000000-0000-0000-0000-000000000001",
                "source_port": "out_l",
                "target_node": "00000000-0000-0000-0000-000000000002",
                "target_port": "in_r"
            }
        ]
    }"#;
    let split_graph = parse_graph(stereo_split_json).expect("parse stereo split");
    let split_order = toposort(&split_graph).expect("toposort stereo split");
    let obj_bytes =
        emit_cranelift(&split_graph, &split_order, &host).expect("emit stereo split object");
    #[cfg(all(
        target_os = "linux",
        target_pointer_width = "64",
        target_endian = "little"
    ))]
    assert_elf64_writable_data_sections_aligned_16(&obj_bytes);

    // Link and execute both C and Cranelift stereo-swap patches against a C test driver to
    // prove runtime 16-byte buffer alignment AND `out_r -> in_l` + `out_l -> in_r` parity!
    {
        let tmp = tempfile::tempdir().expect("cc tempdir");
        let obj_ext = if host_cc.msvc_style { "obj" } else { "o" };
        let obj_path = tmp.path().join(format!("cranelift_swap.{obj_ext}"));
        let c_patch_path = tmp.path().join("c_swap.c");
        let driver_path = tmp.path().join("driver.c");
        let cl_bin = tmp
            .path()
            .join("run_cl")
            .with_extension(std::env::consts::EXE_EXTENSION);
        let c_bin = tmp
            .path()
            .join("run_c")
            .with_extension(std::env::consts::EXE_EXTENSION);
        fs::write(&obj_path, &obj_bytes).expect("write .o");
        fs::write(
            &c_patch_path,
            emit_c(&split_graph, &split_order).expect("emit_c swap"),
        )
        .expect("write .c");
        let driver_c = r#"
#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
extern void process_patch(const float*, float*, size_t, void*, const void*);
static int align_failed = 0;
void aot_copy_buffers(float* dst, const float* src, size_t n) { memcpy(dst, src, n * sizeof(float)); }
void aot_add_buffers(float* dst, const float* src, size_t n) { for (size_t i = 0; i < n; i++) dst[i] += src[i]; }
void aot_process_srcnode(void* s, const float* in, float* out, size_t frames, void* p, const void* c) {
(void)s; (void)p; (void)c;
if (((uintptr_t)out & 15u) != 0u) align_failed = 1;
memcpy(out, in, frames * 2 * sizeof(float));
}
void aot_process_swapsinknode(void* s, const float* in, float* out, size_t frames, void* p, const void* c) {
(void)s; (void)p; (void)c;
if (((uintptr_t)in & 15u) != 0u || ((uintptr_t)out & 15u) != 0u) align_failed = 2;
memcpy(out, in, frames * 2 * sizeof(float));
}
int main(void) {
_Alignas(16) float in[8]  = { 0.25f, 0.75f, -0.50f, 0.90f, 0.10f, -0.30f, 0.40f, -0.80f };
_Alignas(16) float out[8] = { 0 };
float exp[8] = { 0.75f, 0.25f, 0.90f, -0.50f, -0.30f, 0.10f, -0.80f, 0.40f };
process_patch(in, out, 4, NULL, NULL);
if (align_failed) {
    fprintf(stderr, "alignment check failed: %d\n", align_failed);
    return 2;
}
for (int i = 0; i < 8; i++) {
    if (fabsf(out[i] - exp[i]) > 1e-6f) {
        fprintf(stderr, "mismatch at %d: got %f expected %f\n", i, out[i], exp[i]);
        return 1;
    }
}
return 0;
}
"#;
        fs::write(&driver_path, driver_c).expect("write driver.c");
        assert!(
            host_cc
                .link_executable(tmp.path(), &driver_path, &obj_path, &cl_bin)
                .success()
        );
        assert!(
            host_cc
                .link_executable(tmp.path(), &driver_path, &c_patch_path, &c_bin)
                .success()
        );
        assert!(
            std::process::Command::new(&cl_bin)
                .status()
                .expect("run cranelift stereo swap")
                .success(),
            "Cranelift stereo port routing (out_r->in_l, out_l->in_r) must match expected L/R swap"
        );
        assert!(
            std::process::Command::new(&c_bin)
                .status()
                .expect("run C stereo swap")
                .success(),
            "C stereo port routing must match expected L/R swap"
        );
    }
}

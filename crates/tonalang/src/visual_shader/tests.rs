//! Unit tests for the `Tona` visual shader transpiler. Every generated kernel is validated
//! with naga so tests catch invalid WGSL, not just missing substrings.

use alloc::{string::String, vec::Vec};

use super::*;
use crate::{compile, types::SourceLocation};

/// Canonical SPEC copy embedded for drift checks.
const SPEC_SOURCE: &str = include_str!("../../SPEC.md");

fn env_from(src: &str) -> Environment {
    let res = compile(src);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let mut evaluator = crate::evaluator::Evaluator::new();
    let mut env = Environment::new();
    for stmt in &res.ast.as_ref().expect("parsed program").body {
        evaluator.eval_statement(stmt, &mut env);
    }
    env
}

fn ident(name: &str) -> Expression {
    Expression::Identifier {
        name: name.into(),
        loc: SourceLocation::default(),
    }
}

/// Parses and validates a kernel with naga, panicking with the WGSL on failure.
fn assert_valid_wgsl(wgsl: &str) {
    let module = naga::front::wgsl::parse_str(wgsl).unwrap_or_else(|err| {
        panic!(
            "generated WGSL does not parse: {}\n{wgsl}",
            err.emit_to_string(wgsl)
        )
    });
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .unwrap_or_else(|err| panic!("generated WGSL does not validate: {err:?}\n{wgsl}"));
}

fn compile_pixel(src: &str, entry: &str) -> Result<String, String> {
    let env = env_from(src);
    compile_tonalang_visual_shader(Some(&ident(entry)), None, &env)
}

fn compile_pixel_ok(src: &str, entry: &str) -> String {
    let wgsl = compile_pixel(src, entry).unwrap_or_else(|err| panic!("compile failed: {err}"));
    assert_valid_wgsl(&wgsl);
    wgsl
}

fn compile_pixel_err(src: &str, entry: &str) -> String {
    compile_pixel(src, entry).expect_err("expected a transpile error")
}

#[test]
fn transpiles_2d_shader_with_helper_stems_and_both_dialects() {
    let src = r"
    fn pulse_ring(p, r) {
        let d = sd_ring(p, r, 0.03)
        glow(d, 0.02, 1.4)
    }

    fn custom_nebula(p, t) {
        let q = p.rot2(t * 0.3).kaleido(6)
        let w = fbm(q * 2.5 + vec2(t * 0.2, 0.0))
        let ring = pulse_ring(q, 0.45 + bass * 0.2 + kick.rms * 0.15)
        let col = palette(w + morph * 0.5 + centroid * 0.25, #cyberpunk)
        col * (0.4 + ring + spectrum(length(p) * 0.5) * 0.6)
    }
    ";
    let wgsl = compile_pixel_ok(src, "custom_nebula");
    assert!(wgsl.contains("@compute @workgroup_size(WORKGROUP_SIZE_X, WORKGROUP_SIZE_Y, 1)"));
    assert!(wgsl.contains("vs_user_pulse_ring_"));
    assert!(wgsl.contains("u.stems[0].rms"));
    assert!(wgsl.contains("const HAS_CUSTOM_2D: bool = true;"));

    let env = env_from(src);
    let webgpu = compile_tonalang_visual_shader_for_dialect(
        Some(&ident("custom_nebula")),
        None,
        &env,
        TargetDialect::WebGpu,
    )
    .expect("WebGpu dialect");
    assert_valid_wgsl(&webgpu);
}

#[test]
fn transpiles_3d_sdf_shader() {
    let src = r"
    fn crystal_sdf(pos, t) {
        let q = pos.rot_y(t * 0.6).twist3(0.4 + morph * 0.8)
        let a = sd_octahedron(q, 0.85 + bass * 0.25)
        let b = sd_torus(q, 1.05, 0.18 + high * 0.08)
        smin(a, b, 0.22)
    }
    ";
    let env = env_from(src);
    let wgsl = compile_tonalang_visual_shader(None, Some(&ident("crystal_sdf")), &env)
        .expect("3D SDF compile");
    assert_valid_wgsl(&wgsl);
    assert!(wgsl.contains("const HAS_CUSTOM_SDF: bool = true;"));
    assert!(wgsl.contains("vs_sd_octahedron"));
    assert!(wgsl.contains("vs_smin"));
}

#[test]
fn user_scene_reports_stages_and_matches_kernel() {
    let src = "fn flat(p, t) { vec3(p.x, p.y, 0.5) }";
    let env = env_from(src);
    let scene =
        compile_tonalang_user_scene(Some(&ident("flat")), None, &env, TargetDialect::Vulkan)
            .expect("scene");
    let hooks = scene.hooks.expect("transpiled hooks");
    assert_eq!(
        hooks.stages,
        CustomStages {
            pixel_2d: true,
            sdf_3d: false
        }
    );
    assert!(hooks.fragment.contains("name: user_scene_hooks"));
    assert_valid_wgsl(&scene.kernel_wgsl);
}

#[test]
fn fold_lowers_to_bounded_loop_with_typed_accumulator() {
    let src = r"
    ROWS = 8
    fn ridges(p, t) {
        let ink = fold(ROWS, 0.0, (i, acc) => {
            let y = 0.3 - i * 0.08
            max(acc, stroke(p.y - y, 1.5))
        })
        vec3(ink)
    }
    ";
    let wgsl = compile_pixel_ok(src, "ridges");
    assert!(
        wgsl.contains("< 8u;"),
        "loop bound must come from ROWS:\n{wgsl}"
    );
    assert!(wgsl.contains("vs_stroke("));
}

#[test]
fn fold_accumulates_vectors_and_nests() {
    let src = r"
    fn grid(p, t) {
        fold(3, vec3(0.0), (i, col) => {
            col + fold(2, vec3(0.0), (j, inner) => inner + palette(i * 0.1 + j * 0.05) * 0.1)
        })
    }
    ";
    compile_pixel_ok(src, "grid");
}

#[test]
fn fold_rejects_dynamic_or_oversized_counts_and_type_drift() {
    let dynamic = "fn f(p, t) { vec3(fold(bass, 0.0, (i, a) => a + 1.0)) }";
    assert!(compile_pixel_err(dynamic, "f").contains("count must be"));
    let huge = "fn f(p, t) { vec3(fold(100000, 0.0, (i, a) => a + 1.0)) }";
    assert!(compile_pixel_err(huge, "f").contains("1..=256"));
    let drift = "fn f(p, t) { fold(4, 0.0, (i, a) => vec3(a)) }";
    assert!(compile_pixel_err(drift, "f").contains("accumulator"));
}

#[test]
fn curve_dist_accepts_lambdas_and_named_functions() {
    let src = r"
    fn wave_y(x) { 0.3 * sin(x * 4.0) }
    fn curves(p, t) {
        let a = stroke(curve_dist(p, x => 0.2 * sin(x * 3.0 + t)), 2.0)
        let b = stroke(curve_dist(p, wave_y), 1.0)
        vec3(a + b)
    }
    ";
    let wgsl = compile_pixel_ok(src, "curves");
    assert!(
        wgsl.contains("vs_px"),
        "curve_dist must difference over one pixel:\n{wgsl}"
    );
    assert!(wgsl.contains("sqrt(1.0 +"));
}

#[test]
fn higher_order_helpers_inline_function_arguments() {
    let src = r"
    fn plot(p, f, width) { stroke(curve_dist(p, f), width) }
    fn scope_lines(p, t) {
        let a = plot(p, x => 0.25 * wave(x * 0.5 + 0.5), 2.0)
        let b = plot(p, x => -0.25 + 0.05 * sin(x * 9.0 + t), 1.0)
        vec3(a, b, a * b)
    }
    ";
    let wgsl = compile_pixel_ok(src, "scope_lines");
    assert!(wgsl.contains("vs_wave("));
}

#[test]
fn px_binding_and_aa_builtins_are_resolution_independent() {
    let wgsl = compile_pixel_ok(
        "fn dot_(p, t) { vec3(fill(length(p) - 0.2) + stroke(length(p) - 0.4, 3.0) * px) }",
        "dot_",
    );
    assert!(wgsl.contains("vs_fill("));
    assert!(wgsl.contains("vs_px = VS_VIEW_HEIGHT"));
}

#[test]
fn theme_tags_use_canonical_ids_and_unknown_tags_fail() {
    let wgsl = compile_pixel_ok("fn f(p, t) { palette(0.3, #ultraviolet) }", "f");
    let expected = format!(
        "vs_palette(0.3, {}.0)",
        crate::visual_vocabulary::VisualTheme::Ultraviolet.id()
    );
    assert!(wgsl.contains(&expected), "missing `{expected}`");
    assert!(
        compile_pixel_err("fn f(p, t) { palette(0.3, #plaid) }", "f")
            .contains("Unknown color theme")
    );
}

#[test]
fn stem_aliases_match_videoout_stem_slots() {
    use crate::visual_vocabulary::VideoStemSlot;
    let wgsl = compile_pixel_ok("fn f(p, t) { vec3(arp_stem.rms + fx_stem.env) }", "f");
    assert!(wgsl.contains(&format!("u.stems[{}].rms", VideoStemSlot::Lead.index())));
    assert!(wgsl.contains(&format!("u.stems[{}].envelope", VideoStemSlot::Fx.index())));
    assert!(
        compile_pixel_err("fn f(p, t) { vec3(kick.wobble) }", "f")
            .contains("Unknown stem audio property")
    );
}

#[test]
fn let_shadowing_and_typed_assignment() {
    compile_pixel_ok(
        r#"fn f(p, t) { let x = 0.5
 let x = vec2(x, x)
 x = x * 2.0
 vec3(x, 1.0) }"#,
        "f",
    );
    let err = compile_pixel_err(
        r#"fn f(p, t) { let c = 0.5
 c = vec3(1.0)
 c }"#,
        "f",
    );
    assert!(err.contains("Cannot assign"), "{err}");
}

#[test]
fn rejects_no_op_expressions_early_returns_and_recursion() {
    assert!(
        compile_pixel_err(
            r#"fn f(p, t) { sin(t)
 vec3(1.0) }"#,
            "f"
        )
        .contains("no effect")
    );
    assert!(
        compile_pixel_err(
            r#"fn f(p, t) { return vec3(0.0)
 vec3(1.0) }"#,
            "f"
        )
        .contains("final `return")
    );
    let recursive = r#"fn r(x) { r(x) }
fn f(p, t) { vec3(r(1.0)) }"#;
    assert!(compile_pixel_err(recursive, "f").contains("Recursive"));
}

#[test]
fn builtins_check_arity_and_broadcast_scalars() {
    let err = compile_pixel_err("fn f(p, t) { vec3(sd_ring(p, 0.3)) }", "f");
    assert!(err.contains("`sd_ring(...)` expects 3"), "{err}");
    let wgsl = compile_pixel_ok(
        "fn f(p, t) { clamp(mix(vec3(0.1), vec3(0.9), 0.5), 0.0, 1.0) * step(0.2, vec3(p, 0.0)) }",
        "f",
    );
    assert!(
        wgsl.contains("vec3<f32>(0.5)"),
        "scalar must be splatted for mix:\n{wgsl}"
    );
}

#[test]
fn operators_type_check_operands() {
    assert!(
        compile_pixel_err("fn f(p, t) { vec3(select(p > 0.0, 1.0, 0.0)) }", "f")
            .contains("expects f32")
    );
    assert!(compile_pixel_err("fn f(p, t) { vec3(p.xyz) }", "f").contains("Invalid swizzle"));
    compile_pixel_ok(
        "fn f(p, t) { vec3(select(p.x > 0.0 && t < 4.0 || bass > 0.5, 1.0, 0.0)) }",
        "f",
    );
    compile_pixel_ok("fn f(p, t) { vec3(pow(p, 2.0), (p.x % 0.25) * 4.0) }", "f");
    assert!(
        compile_pixel_err("fn f(p, t) { vec3(select(p.x && t, 1.0, 0.0)) }", "f")
            .contains("expects bool")
    );
}

#[test]
fn raw_wgsl_kernels_pass_through_untouched() {
    let kernel = "@compute @workgroup_size(1) fn main() {}";
    let raw = Expression::StringLiteral {
        value: kernel.into(),
        loc: SourceLocation::default(),
    };
    let env = Environment::new();
    let scene =
        compile_tonalang_user_scene(Some(&raw), None, &env, TargetDialect::Vulkan).expect("raw");
    assert!(scene.hooks.is_none());
    assert_eq!(scene.kernel_wgsl, kernel);
}

#[test]
fn raw_wgsl_tmpl_kernel_can_include_visual_uniforms_fragment() {
    let kernel = r#"/*! ---
name: hand_written_custom
description: "Hand-written wgsl-tmpl kernel sharing visual_uniforms."
--- */
//!include "include/visual_uniforms.tmpl.wgsl"
@group(0) @binding(0) var<uniform> u: GpuVisualUniforms;
@group(0) @binding(1) var<storage, read_write> hdr_canvas: array<vec4<f32>>;
@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= u.resolution.x || gid.y >= u.resolution.y { return; }
    hdr_canvas[gid.y * u.resolution.x + gid.x] = vec4<f32>(u.master_rms.x, 0.0, 0.0, 1.0);
}
"#;
    let raw = Expression::StringLiteral {
        value: kernel.into(),
        loc: SourceLocation::default(),
    };
    let env = Environment::new();
    let scene = compile_tonalang_user_scene(Some(&raw), None, &env, TargetDialect::Vulkan)
        .expect("raw wgsl-tmpl with visual_uniforms include");
    assert!(scene.hooks.is_none());
    assert_valid_wgsl(&scene.kernel_wgsl);
    assert!(scene.kernel_wgsl.contains("struct GpuVisualUniforms"));
}

/// Every canonical builtin, special form, binding, stem feature, and theme must be documented
/// in SPEC §19.2.
#[test]
fn spec_documents_every_shader_name() {
    let mut patterns: Vec<String> = builtins::SHADER_BUILTINS
        .iter()
        .map(|b| b.names[0])
        .chain(builtins::SpecialForm::ALL.iter().map(|f| f.names()[0]))
        .chain(bindings::SHADER_BINDINGS.iter().map(|b| b.names[0]))
        .chain(bindings::StemFeature::ALL.iter().map(|f| f.aliases()[0]))
        .filter(|name| !matches!(*name, "true" | "false"))
        .map(|name| format!("`{name}"))
        .collect();
    patterns.extend(
        crate::visual_vocabulary::VisualTheme::ALL
            .iter()
            .map(|theme| format!("`#{}`", theme.as_str())),
    );
    let missing: Vec<&String> = patterns
        .iter()
        .filter(|pattern| !SPEC_SOURCE.contains(pattern.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "SPEC §19.2 is missing shader names: {missing:?}"
    );
    assert!(shader_builtin_names().contains(&"curve_dist"));
    assert!(shader_binding_names().contains(&"px"));
}

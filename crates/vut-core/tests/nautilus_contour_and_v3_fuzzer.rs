//! `LibAFL` Nautilus context-free grammar fuzzing suite for VUT v3 `ShapeContour` (all 13 SDF
//! variants), `StylizedSurfaceSpec`, `OffsetInkShadowSpec`, and `InlineStr<N>` UTF-8 truncation.
//!
//! Uses `NautilusContext`, `NautilusGenerator`, `NautilusRandomMutator`,
//! `NautilusRecursionMutator`, and `NautilusSpliceMutator` with `NautilusChunksMetadata`.

use core::fmt::Write;
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
};

use libafl::{
    HasMetadata,
    corpus::InMemoryCorpus,
    feedbacks::NautilusChunksMetadata,
    generators::{Generator, NautilusContext, NautilusGenerator},
    inputs::NautilusInput,
    mutators::{Mutator, NautilusRandomMutator, NautilusRecursionMutator, NautilusSpliceMutator},
    state::{NopState, StdState},
};
use libafl_bolts::rands::StdRand;
use vut_core::{
    ButtonShape, InlineStr, OffsetInkShadowSpec, ShapeContour, StylizedSurfaceSpec, SurfaceSkin,
};

fn build_state(
    seed: u64,
) -> StdState<InMemoryCorpus<NautilusInput>, NautilusInput, StdRand, InMemoryCorpus<NautilusInput>>
{
    let mut state = StdState::new(
        StdRand::with_seed(seed),
        InMemoryCorpus::new(),
        InMemoryCorpus::new(),
        &mut (),
        &mut (),
    )
    .expect("libafl state init");
    state.add_metadata(NautilusChunksMetadata::new(String::from("/tmp")));
    state
}

fn assert_contour_sdf_invariants(contour: ShapeContour) {
    let packed = contour.pack_shader_params();
    assert!(packed.kind_id <= 14, "invalid kind_id {}", packed.kind_id);
    for p in packed.params {
        assert!(
            p.is_finite(),
            "packed param non-finite for {contour:?}: {p}"
        );
    }
    let pad = contour.safe_content_padding(32.0);
    assert!(pad.iter().all(|v| v.is_finite() && *v >= 0.0));

    let sample_sizes = [
        [200.0_f32, 80.0],
        [128.0, 128.0],
        [4.0, 4.0],
        [1.0, 2048.0],
        [2048.0, 1.0],
        [0.0, 100.0],
        [-50.0, 50.0],
        [f32::NAN, 80.0],
        [f32::INFINITY, 80.0],
    ];
    let sample_points = [
        [0.0_f32, 0.0],
        [-100.0, -40.0],
        [100.0, 40.0],
        [50.0, -15.0],
        [-12.5, 27.3],
        [f32::NAN, 0.0],
        [0.0, f32::INFINITY],
    ];

    for size in sample_sizes {
        for pos in sample_points {
            let d = contour.signed_distance(pos, size);
            assert!(
                !d.is_nan(),
                "ShapeContour::signed_distance returned NaN for {contour:?} pos={pos:?} size={size:?}"
            );
            if pos[0].is_finite()
                && pos[1].is_finite()
                && size[0].is_finite()
                && size[1].is_finite()
                && size[0] > 0.0
                && size[1] > 0.0
            {
                assert!(
                    d.is_finite(),
                    "ShapeContour::signed_distance returned Inf for finite valid inputs: {contour:?} pos={pos:?} size={size:?}"
                );
            }
            let _inside = contour.contains_point(pos, size);
        }
        let _uv_inside = contour.contains_uv([0.5, 0.5], size);
        let _uv_nan = contour.contains_uv([f32::NAN, 0.5], size);
    }
}

#[test]
fn nautilus_fuzz_all_13_shape_contours_sdf_and_serde() {
    let rules: Vec<(&str, &[u8])> = vec![
        ("CONTOUR", b"Rect"),
        ("CONTOUR", b"RoundedRect(radius_px: {NUM})"),
        ("CONTOUR", b"Pill"),
        ("CONTOUR", b"Circle"),
        (
            "CONTOUR",
            b"SlantedParallelogram(skew_tan: {NUM}, radius_px: {NUM})",
        ),
        (
            "CONTOUR",
            b"SteppedDecoZiggurat(steps: {U8}, step_inset_px: {NUM})",
        ),
        ("CONTOUR", b"ChamferedOctagon(chamfer_px: {NUM})"),
        (
            "CONTOUR",
            b"SunburstArch(arch_height_ratio: {NUM}, radius_px: {NUM})",
        ),
        (
            "CONTOUR",
            b"TicketNotch(notch_radius_px: {NUM}, radius_px: {NUM})",
        ),
        (
            "CONTOUR",
            b"AnnularSector(inner_r_ratio: {NUM}, start_rad: {NUM}, sweep_rad: {NUM}, gap_px: {NUM})",
        ),
        (
            "CONTOUR",
            b"HandDrawnRibbon(taper: {NUM}, wave_amp_px: {NUM})",
        ),
        (
            "CONTOUR",
            b"RegularStar(points: {U8}, inner_ratio: {NUM}, radius_px: {NUM})",
        ),
        ("CONTOUR", b"Squircle(radius_px: {NUM}, power: {NUM})"),
        (
            "CONTOUR",
            b"AsymmetricCutCard(cut_tl_px: {NUM}, cut_tr_px: {NUM}, cut_br_px: {NUM}, cut_bl_px: {NUM})",
        ),
        (
            "CONTOUR",
            b"ChevronBanner(point_px: {NUM}, tail_notch_px: {NUM}, radius_px: {NUM})",
        ),
        ("U8", b"0"),
        ("U8", b"1"),
        ("U8", b"3"),
        ("U8", b"5"),
        ("U8", b"8"),
        ("U8", b"16"),
        ("U8", b"255"),
        ("NUM", b"0.0"),
        ("NUM", b"-0.0"),
        ("NUM", b"0.25"),
        ("NUM", b"0.5"),
        ("NUM", b"1.0"),
        ("NUM", b"4.0"),
        ("NUM", b"14.0"),
        ("NUM", b"6.283185"),
        ("NUM", b"-1.570796"),
        ("NUM", b"-120.0"),
        ("NUM", b"9999.0"),
        ("NUM", b"NaN"),
        ("NUM", b"inf"),
    ];

    let ctx = NautilusContext::with_rules(8, &rules).expect("valid contour nautilus grammar");
    let mut generator = NautilusGenerator::new(&ctx);
    let mut rand_mut = NautilusRandomMutator::new(&ctx);
    let mut rec_mut = NautilusRecursionMutator::new(&ctx);
    let mut splice_mut = NautilusSpliceMutator::new(&ctx);
    let mut state = build_state(0x5655_5433_0001_a11c);
    let _nop: NopState<NautilusInput> = NopState::new();

    let mut bytes = Vec::with_capacity(256);
    let mut seen_kinds = [false; 15];
    let mut valid_count = 0_usize;

    for i in 0..1600 {
        let mut input = generator.generate(&mut state).expect("nautilus generate");
        let _r1 = rand_mut.mutate(&mut state, &mut input).expect("rand mut");
        if i % 3 == 0 {
            let _r2 = rec_mut.mutate(&mut state, &mut input).expect("rec mut");
        }
        if i % 5 == 0 {
            let _r3 = splice_mut
                .mutate(&mut state, &mut input)
                .expect("splice mut");
        }

        bytes.clear();
        input.unparse(&ctx, &mut bytes);
        let Ok(text) = core::str::from_utf8(&bytes) else {
            continue;
        };

        let Ok(contour) = ron::from_str::<ShapeContour>(text) else {
            continue;
        };
        valid_count += 1;
        seen_kinds[contour.shader_kind_id() as usize] = true;
        assert_contour_sdf_invariants(contour);

        // Verify JSON round-trip whenever raw RON inputs are finite (JSON encodes NaN/Inf as null).
        if !text.contains("NaN") && !text.contains("inf") {
            let json_str = serde_json::to_string(&ButtonShape::Contour(contour))
                .expect("finite ButtonShape JSON serialize");
            let parsed: ButtonShape =
                serde_json::from_str(&json_str).expect("finite ButtonShape JSON round-trip");
            assert_eq!(parsed, ButtonShape::Contour(contour));
        }
    }

    assert!(
        valid_count >= 500,
        "expected >= 500 valid contour parses, got {valid_count}"
    );
    for (idx, hit) in seen_kinds.iter().enumerate() {
        assert!(
            hit,
            "Nautilus fuzzer must exercise ShapeContour kind_id {idx}"
        );
    }
}

#[test]
fn nautilus_fuzz_stylized_surface_spec_and_offset_ink_inset() {
    let rules: Vec<(&str, &[u8])> = vec![
        (
            "SPEC",
            br#"\{"contour":{CONTOUR},"fill":\{"r":{C},"g":{C},"b":{C},"a":{C}\},"gradient":\{"enabled":{BOOL},"stops":[\{"r":1.0,"g":0.3,"b":0.5,"a":1.0\},\{"r":0.9,"g":0.5,"b":0.2,"a":1.0\},\{"r":0.1,"g":0.8,"b":0.9,"a":1.0\}],"mid_stop":{NUM},"angle_deg":{NUM}\},"pattern":\{"scanline_opacity":{NUM},"scanline_pitch_px":{NUM},"halftone_opacity":{NUM},"halftone_pitch_px":{NUM},"tint":\{"r":1.0,"g":1.0,"b":1.0,"a":0.2\}\},"ink_shadow":\{"offset_px":[{NUM},{NUM}],"blur_px":{NUM},"color":\{"r":0.05,"g":0.02,"b":0.1,"a":{C}\}\},"rim":\{"stroke_color":\{"r":1.0,"g":0.8,"b":0.4,"a":1.0\},"stroke_width_px":{NUM},"pinstripe_color":\{"r":0.2,"g":0.9,"b":1.0,"a":1.0\},"pinstripe_width_px":{NUM},"pinstripe_inset_px":{NUM},"neon_glow_color":\{"r":1.0,"g":0.2,"b":0.7,"a":1.0\},"neon_glow_px":{NUM},"outer_halo_px":{NUM}\},"edge_fade":\{"left":{C},"right":{C},"top":{C},"bottom":{C}\}\}"#,
        ),
        ("CONTOUR", br#""Rect""#),
        ("CONTOUR", br#""Pill""#),
        ("CONTOUR", br#""Circle""#),
        (
            "CONTOUR",
            br#"\{"SlantedParallelogram":\{"skew_tan":0.25,"radius_px":6.0\}\}"#,
        ),
        (
            "CONTOUR",
            br#"\{"SteppedDecoZiggurat":\{"steps":3,"step_inset_px":10.0\}\}"#,
        ),
        ("CONTOUR", br#"\{"ChamferedOctagon":\{"chamfer_px":12.0\}\}"#),
        (
            "CONTOUR",
            br#"\{"SunburstArch":\{"arch_height_ratio":0.35,"radius_px":8.0\}\}"#,
        ),
        (
            "CONTOUR",
            br#"\{"TicketNotch":\{"notch_radius_px":8.0,"radius_px":10.0\}\}"#,
        ),
        (
            "CONTOUR",
            br#"\{"HandDrawnRibbon":\{"taper":0.2,"wave_amp_px":3.0\}\}"#,
        ),
        (
            "CONTOUR",
            br#"\{"RegularStar":\{"points":5,"inner_ratio":0.45,"radius_px":2.0\}\}"#,
        ),
        (
            "CONTOUR",
            br#"\{"Squircle":\{"radius_px":14.0,"power":4.0\}\}"#,
        ),
        (
            "CONTOUR",
            br#"\{"AsymmetricCutCard":\{"cut_tl_px":0.0,"cut_tr_px":14.0,"cut_br_px":0.0,"cut_bl_px":14.0\}\}"#,
        ),
        (
            "CONTOUR",
            br#"\{"ChevronBanner":\{"point_px":16.0,"tail_notch_px":8.0,"radius_px":3.0\}\}"#,
        ),
        ("BOOL", b"true"),
        ("BOOL", b"false"),
        ("C", b"0.0"),
        ("C", b"0.5"),
        ("C", b"1.0"),
        ("NUM", b"0.0"),
        ("NUM", b"2.5"),
        ("NUM", b"-8.0"),
        ("NUM", b"12.0"),
        ("NUM", b"45.0"),
        ("NUM", b"500.0"),
    ];

    let ctx = NautilusContext::with_rules(48, &rules).expect("stylized surface grammar");
    let mut generator = NautilusGenerator::new(&ctx);
    let mut rand_mut = NautilusRandomMutator::new(&ctx);
    let mut rec_mut = NautilusRecursionMutator::new(&ctx);
    let mut splice_mut = NautilusSpliceMutator::new(&ctx);
    let mut state = build_state(0x5655_5433_0002_beef);

    let mut bytes = Vec::with_capacity(512);
    let mut valid = 0_usize;

    for i in 0..800 {
        let mut input = generator.generate(&mut state).expect("nautilus generate");
        let _r1 = rand_mut.mutate(&mut state, &mut input).expect("rand mut");
        if i % 4 == 0 {
            let _r2 = rec_mut.mutate(&mut state, &mut input).expect("rec mut");
        }
        if i % 6 == 0 {
            let _r3 = splice_mut
                .mutate(&mut state, &mut input)
                .expect("splice mut");
        }
        bytes.clear();
        input.unparse(&ctx, &mut bytes);
        let Ok(text) = core::str::from_utf8(&bytes) else {
            continue;
        };
        let Ok(spec) = serde_json::from_str::<StylizedSurfaceSpec>(text) else {
            continue;
        };
        valid += 1;
        let skin = SurfaceSkin::StylizedContour(spec.clone());
        let encoded = ron::to_string(&skin).expect("SurfaceSkin RON encode");
        let decoded: SurfaceSkin = ron::from_str(&encoded).expect("SurfaceSkin RON decode");
        assert_eq!(decoded, skin);

        for sz in [
            [240.0_f32, 64.0],
            [12.0, 12.0],
            [0.0, 10.0],
            [f32::NAN, 40.0],
        ] {
            let (insets, center_off, csize) = spec
                .ink_shadow
                .compute_contour_inset(spec.rim.outer_halo_px, sz);
            for v in insets.into_iter().chain(center_off).chain(csize) {
                assert!(v.is_finite(), "compute_contour_inset non-finite: {v}");
            }
            if sz[0].is_finite() && sz[1].is_finite() && sz[0] > 0.0 && sz[1] > 0.0 {
                assert!(csize[0] >= 1.0 && csize[1] >= 1.0);
                assert!(insets.iter().all(|&m| m >= 0.0));
            }
        }
    }

    // Direct extreme edge check on OffsetInkShadowSpec with NaN/Inf.
    let extreme = OffsetInkShadowSpec {
        offset_px: [f32::NAN, f32::INFINITY],
        blur_px: -10.0,
        color: vut_core::RgbaColor::new(0.0, 0.0, 0.0, 1.0),
    };
    let (insets, off, csize) = extreme.compute_contour_inset(f32::NAN, [100.0, 40.0]);
    assert!(
        insets
            .iter()
            .chain(&off)
            .chain(&csize)
            .all(|v| v.is_finite())
    );
    assert!(
        valid >= 400,
        "expected >= 400 valid StylizedSurfaceSpec parses, got {valid}"
    );
}

#[test]
fn nautilus_fuzz_inline_str_utf8_truncation_and_hash_invariants() {
    let rules: Vec<(&str, &[u8])> = vec![
        ("STR", b"{CHUNK}"),
        ("STR", b"{CHUNK}{STR}"),
        ("CHUNK", b"COASTAL SUNSET 1986 "),
        ("CHUNK", b"HP 100/100 "),
        ("CHUNK", "café naïve ".as_bytes()),
        ("CHUNK", "東京ネオン ".as_bytes()),
        ("CHUNK", "🌴🚗★⚡ ".as_bytes()),
        ("CHUNK", b""),
    ];

    let ctx = NautilusContext::with_rules(10, &rules).expect("inline str grammar");
    let mut generator = NautilusGenerator::new(&ctx);
    let mut rand_mut = NautilusRandomMutator::new(&ctx);
    let mut rec_mut = NautilusRecursionMutator::new(&ctx);
    let mut state = build_state(0x5655_5433_0003_feed);

    let mut bytes = Vec::with_capacity(256);
    for i in 0..600 {
        let mut input = generator.generate(&mut state).expect("nautilus generate");
        let _r1 = rand_mut.mutate(&mut state, &mut input).expect("rand mut");
        if i % 3 == 0 {
            let _r2 = rec_mut.mutate(&mut state, &mut input).expect("rec mut");
        }
        bytes.clear();
        input.unparse(&ctx, &mut bytes);
        let Ok(text) = core::str::from_utf8(&bytes) else {
            continue;
        };

        let mut a = InlineStr::<64>::new();
        assert!(write!(&mut a, "{text}").is_ok());
        assert!(a.len() <= 64);
        assert!(text.starts_with(a.as_str()));

        // Verify dirty-tail bytes never affect Eq or Hash after clear + rewrite.
        let mut b = InlineStr::<64>::new();
        b.push_str("ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ");
        b.clear();
        b.push_str(a.as_str());
        assert_eq!(a, b);
        let mut ha = DefaultHasher::new();
        let mut hb = DefaultHasher::new();
        a.hash(&mut ha);
        b.hash(&mut hb);
        assert_eq!(ha.finish(), hb.finish());
    }
}

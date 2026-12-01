use std::fmt::{self, Write};

use tonalang::visual_shader::{shader_binding_names, shader_builtin_names};

use super::VisualTheme;

const BUILTINS_META: &[(&str, &str, &str, &str, &str)] = &[
    ("sin", "—", "sin(x)", "1", "Sine trigonometric function"),
    ("cos", "—", "cos(x)", "1", "Cosine trigonometric function"),
    ("tan", "—", "tan(x)", "1", "Tangent trigonometric function"),
    ("asin", "—", "asin(x)", "1", "Arc sine inverse function"),
    ("acos", "—", "acos(x)", "1", "Arc cosine inverse function"),
    ("atan", "—", "atan(x)", "1", "Arc tangent inverse function"),
    (
        "atan2",
        "—",
        "atan2(y, x)",
        "2",
        "Two-argument angle computation",
    ),
    ("sinh", "—", "sinh(x)", "1", "Hyperbolic sine"),
    ("cosh", "—", "cosh(x)", "1", "Hyperbolic cosine"),
    ("tanh", "—", "tanh(x)", "1", "Hyperbolic tangent"),
    ("sqrt", "—", "sqrt(x)", "1", "Square root"),
    ("abs", "—", "abs(x)", "1", "Absolute value"),
    ("sign", "—", "sign(x)", "1", "Signum (-1.0, 0.0, +1.0)"),
    ("floor", "—", "floor(x)", "1", "Floor rounding down"),
    ("ceil", "—", "ceil(x)", "1", "Ceil rounding up"),
    ("round", "—", "round(x)", "1", "Nearest integer rounding"),
    (
        "fract",
        "—",
        "fract(x)",
        "1",
        "Fractional part `x - floor(x)`",
    ),
    ("exp", "—", "exp(x)", "1", "Natural base-e exponential"),
    ("exp2", "—", "exp2(x)", "1", "Base-2 exponential"),
    ("log", "—", "log(x)", "1", "Natural base-e logarithm"),
    ("log2", "—", "log2(x)", "1", "Base-2 logarithm"),
    (
        "saturate",
        "—",
        "saturate(x)",
        "1",
        "Clamps value into `0.0..1.0`",
    ),
    ("min", "—", "min(a, b)", "2", "Minimum of two values"),
    ("max", "—", "max(a, b)", "2", "Maximum of two values"),
    (
        "clamp",
        "—",
        "clamp(x, min, max)",
        "3",
        "Constrains value to range",
    ),
    (
        "step",
        "—",
        "step(edge, x)",
        "2",
        "Step function (0.0 if x < edge else 1.0)",
    ),
    (
        "smoothstep",
        "—",
        "smoothstep(e0, e1, x)",
        "3",
        "Hermite ease-in/ease-out interpolation",
    ),
    (
        "mix",
        "`lerp`",
        "mix(a, b, t)",
        "3",
        "Linear interpolation between a and b",
    ),
    (
        "length",
        "—",
        "length(v)",
        "1",
        "Vector Euclidean length / magnitude",
    ),
    (
        "distance",
        "—",
        "distance(a, b)",
        "2",
        "Euclidean distance between points",
    ),
    ("dot", "—", "dot(a, b)", "2", "Vector dot product"),
    ("cross", "—", "cross(a, b)", "2", "3D vector cross product"),
    (
        "normalize",
        "—",
        "normalize(v)",
        "1",
        "Normalizes vector to unit length",
    ),
    (
        "reflect",
        "—",
        "reflect(i, n)",
        "2",
        "Reflects vector along normal",
    ),
    (
        "hsv",
        "—",
        "vs_hsv(h, s, v)",
        "3",
        "Converts HSV color to RGB vec3",
    ),
    (
        "iq_palette",
        "—",
        "vs_iq_palette(t, a, b, c, d)",
        "5",
        "Custom Inigo Quilez 4-vector cosine palette",
    ),
    (
        "palette",
        "`cosine_palette`",
        "vs_palette(t, theme)",
        "1..2",
        "Theme-aware IQ cosine procedural color palette",
    ),
    (
        "glow",
        "`neon_glow`",
        "vs_glow(d, radius, intensity)",
        "2..3",
        "Antialiased neon bloom / glow falloff",
    ),
    (
        "stroke",
        "—",
        "vs_stroke(d, width)",
        "2",
        "Antialiased outline stroke for SDFs",
    ),
    (
        "fill",
        "—",
        "vs_fill(d)",
        "1",
        "Antialiased interior fill for SDFs",
    ),
    (
        "rot2",
        "`rotate2d`",
        "vs_rot2(p, angle)",
        "2",
        "2D coordinate space rotation",
    ),
    (
        "rot_x",
        "—",
        "vs_rot_x(p, angle)",
        "2",
        "3D rotation around X axis",
    ),
    (
        "rot_y",
        "—",
        "vs_rot_y(p, angle)",
        "2",
        "3D rotation around Y axis",
    ),
    (
        "rot_z",
        "—",
        "vs_rot_z(p, angle)",
        "2",
        "3D rotation around Z axis",
    ),
    (
        "kaleido",
        "`kaleidoscope2d`",
        "vs_kaleido(p, folds)",
        "2",
        "2D radial kaleidoscope fold repetition",
    ),
    (
        "fold_radial3",
        "`kaleido3`",
        "vs_fold_radial3(p, folds)",
        "2",
        "3D radial kaleidoscope fold repetition",
    ),
    (
        "repeat2",
        "`mod2`",
        "vs_repeat2(p, spacing)",
        "2",
        "2D infinite domain grid repetition",
    ),
    (
        "repeat3",
        "`mod3`",
        "vs_repeat3(p, spacing)",
        "2",
        "3D infinite domain grid repetition",
    ),
    (
        "twist3",
        "`twist`",
        "vs_twist3(p, k)",
        "2",
        "3D axial twist deformation",
    ),
    (
        "bend3",
        "`bend`",
        "vs_bend3(p, k)",
        "2",
        "3D domain bend deformation",
    ),
    (
        "smin",
        "`smooth_min`",
        "vs_smin(a, b, k)",
        "3",
        "Smooth polynomial SDF union",
    ),
    (
        "smax",
        "`smooth_max`",
        "vs_smax(a, b, k)",
        "3",
        "Smooth polynomial SDF intersection",
    ),
    (
        "ssub",
        "`smooth_sub`",
        "vs_ssub(a, b, k)",
        "3",
        "Smooth polynomial SDF subtraction",
    ),
    (
        "op_onion",
        "`onion`, `shell`",
        "vs_op_onion(d, r)",
        "2",
        "Hollow SDF shell expansion",
    ),
    (
        "sd_circle",
        "`circle`",
        "vs_sd_circle(p, r)",
        "2",
        "2D circle signed distance function",
    ),
    (
        "sd_ring",
        "`ring`",
        "vs_sd_ring(p, r, th)",
        "3",
        "2D ring signed distance function",
    ),
    (
        "sd_box2",
        "`rect`",
        "vs_sd_box2(p, size)",
        "2",
        "2D rectangle signed distance function",
    ),
    (
        "sd_hex",
        "`hexagon`",
        "vs_sd_hex(p, r)",
        "2",
        "2D regular hexagon signed distance function",
    ),
    (
        "sd_polygon",
        "`polygon`",
        "vs_sd_polygon(p, r, n)",
        "3",
        "2D regular n-gon signed distance function",
    ),
    (
        "sd_star",
        "`star`",
        "vs_sd_star(p, r, n, m)",
        "4",
        "2D n-pointed star signed distance function",
    ),
    (
        "sd_segment",
        "`segment`, `line`",
        "vs_sd_segment2(p, a, b)",
        "3",
        "2D line segment signed distance function",
    ),
    (
        "sd_sphere",
        "`sphere`",
        "vs_sd_sphere(p, r)",
        "2",
        "3D sphere signed distance function",
    ),
    (
        "sd_box",
        "`box3`",
        "vs_sd_box(p, size)",
        "2",
        "3D box signed distance function",
    ),
    (
        "sd_cube",
        "`cube`",
        "vs_sd_cube(p, size)",
        "2",
        "3D cube signed distance function",
    ),
    (
        "sd_torus",
        "`torus`",
        "vs_sd_torus(p, t)",
        "3",
        "3D torus signed distance function",
    ),
    (
        "sd_octahedron",
        "`octahedron`",
        "vs_sd_octahedron(p, s)",
        "2",
        "3D octahedron signed distance function",
    ),
    (
        "sd_hex_prism",
        "`hex_prism`",
        "vs_sd_hex_prism(p, h)",
        "2",
        "3D hexagonal prism signed distance function",
    ),
    (
        "sd_cylinder",
        "`cylinder`",
        "vs_sd_cylinder(p, r, h)",
        "3",
        "3D capped cylinder signed distance function",
    ),
    (
        "sd_capsule",
        "`capsule`",
        "vs_sd_capsule(p, a, b, r)",
        "4",
        "3D capsule signed distance function",
    ),
    (
        "sd_gyroid",
        "`gyroid`",
        "vs_sd_gyroid(p, scale, thickness)",
        "3",
        "3D triply periodic gyroid surface",
    ),
    (
        "sd_mandelbulb",
        "`mandelbulb`",
        "vs_sd_mandelbulb(p, power)",
        "2",
        "3D Mandelbulb fractal distance estimation",
    ),
    (
        "hash21",
        "`hash`",
        "vs_hash21(p)",
        "1",
        "Deterministic 2D-to-1D pseudorandom hash",
    ),
    (
        "noise",
        "`perlin`",
        "vs_noise(p)",
        "1",
        "Perlin gradient noise",
    ),
    (
        "fbm",
        "—",
        "vs_fbm(p)",
        "1",
        "Fractional Brownian Motion fractal noise",
    ),
    (
        "domain_warp",
        "`warp_domain`",
        "vs_domain_warp(p, freq, amp)",
        "3",
        "Iterated domain turbulence warping",
    ),
    (
        "voronoi",
        "—",
        "vs_voronoi(p, time)",
        "2",
        "Cellular Voronoi diagram distance & ID",
    ),
    (
        "chladni",
        "—",
        "vs_chladni(p, n, m)",
        "3",
        "Chladni cymatics standing-wave nodal pattern",
    ),
    (
        "starfield",
        "`stars`",
        "vs_starfield(p, t)",
        "2",
        "Multi-layer parallax starfield",
    ),
    (
        "neon_grid",
        "`horizon_grid`",
        "vs_neon_grid(p, t)",
        "2",
        "Perspective synthwave horizon grid",
    ),
    (
        "spectrum",
        "`fft`",
        "vs_spectrum(band)",
        "1",
        "Live master FFT audio spectrum magnitude",
    ),
    (
        "wave",
        "`waveform`, `scope`",
        "vs_wave(t)",
        "1",
        "Live master mono oscilloscope waveform amplitude",
    ),
    (
        "wave_l",
        "`scope_l`",
        "vs_wave_l(t)",
        "1",
        "Live left-channel oscilloscope waveform amplitude",
    ),
    (
        "wave_r",
        "`scope_r`",
        "vs_wave_r(t)",
        "1",
        "Live right-channel oscilloscope waveform amplitude",
    ),
];

const BINDINGS_META: &[(&str, &str, &str, &str, &str)] = &[
    ("true", "—", "true", "bool", "Boolean true literal"),
    ("false", "—", "false", "bool", "Boolean false literal"),
    (
        "uv",
        "`screen_p`, `coord`",
        "vs_uv",
        "vec2<f32>",
        "Normalized screen coordinates (-1.0 to +1.0)",
    ),
    (
        "px",
        "`pixel`",
        "vs_px",
        "f32",
        "Size of one output display pixel in shader space",
    ),
    (
        "t",
        "`time`",
        "vs_time",
        "f32",
        "Elapsed scaled transport time in seconds",
    ),
    (
        "beat",
        "`beats`",
        "u.beat_position",
        "f32",
        "Current musical playhead position in beats",
    ),
    (
        "bar",
        "`bars`",
        "(u.beat_position * 0.25)",
        "f32",
        "Current musical playhead position in bars",
    ),
    (
        "bpm",
        "—",
        "u.bpm",
        "f32",
        "Active song tempo in beats per minute",
    ),
    (
        "r",
        "`radius`",
        "length(vs_uv)",
        "f32",
        "Polar distance from screen center",
    ),
    (
        "angle",
        "`theta`",
        "atan2(vs_uv.y, vs_uv.x)",
        "f32",
        "Polar angle around screen center",
    ),
    (
        "pi",
        "`PI`",
        "PI",
        "f32",
        "Mathematical constant π (3.14159...)",
    ),
    (
        "tau",
        "`TAU`",
        "TAU",
        "f32",
        "Mathematical constant τ = 2π (6.28318...)",
    ),
    (
        "phi",
        "`PHI`",
        "PHI",
        "f32",
        "Golden ratio constant φ (1.61803...)",
    ),
    (
        "bass",
        "`sub`, `kick_env`, `low`",
        "vs_bass",
        "f32",
        "Live low-frequency audio energy envelope",
    ),
    (
        "mid",
        "`mids`",
        "vs_mid",
        "f32",
        "Live midrange audio energy envelope",
    ),
    (
        "high",
        "`highs`, `air`, `treble`",
        "vs_high",
        "f32",
        "Live high-frequency audio energy envelope",
    ),
    (
        "rms",
        "`energy`, `level`",
        "vs_rms",
        "f32",
        "Root-mean-square audio amplitude level",
    ),
    ("peak", "—", "vs_peak", "f32", "Peak audio signal amplitude"),
    (
        "flux",
        "`onset`",
        "vs_flux",
        "f32",
        "Spectral flux (onset / transient detection)",
    ),
    (
        "gate",
        "`transient`",
        "vs_gate",
        "f32",
        "Transient gate envelope trigger",
    ),
    (
        "centroid",
        "`brightness`",
        "vs_centroid",
        "f32",
        "Spectral centroid (perceptual brightness)",
    ),
    (
        "corr",
        "`correlation`",
        "u.stereo_correlation",
        "f32",
        "Stereo phase correlation (-1.0 to +1.0)",
    ),
    (
        "lufs",
        "—",
        "(6.0206 * log2(max(vs_rms, 0.0001)))",
        "f32",
        "Integrated loudness estimate in LUFS",
    ),
    (
        "morph",
        "—",
        "vs_morph",
        "f32",
        "Active section morph transition progress (0.0 to 1.0)",
    ),
    (
        "zoom",
        "—",
        "vs_zoom",
        "f32",
        "Camera zoom modulation factor",
    ),
    (
        "rotation",
        "`tilt`",
        "vs_rotation",
        "f32",
        "Camera rotation angle",
    ),
    ("speed", "—", "vs_speed", "f32", "Playback speed multiplier"),
    (
        "bloom",
        "`glow_amt`",
        "u.shader_params[0][0]",
        "f32",
        "Glow / bloom intensity control",
    ),
    (
        "kaleidoscope",
        "—",
        "vs_kaleido_folds",
        "f32",
        "Active kaleidoscope fold count",
    ),
    (
        "reactivity",
        "—",
        "vs_reactivity",
        "f32",
        "Audio reactivity sensitivity multiplier",
    ),
    (
        "p0..p19",
        "—",
        "u.shader_params[i][j]",
        "f32",
        "Generic programmable parameter bank (20 lanes)",
    ),
];

fn append_plain_builtins(out: &mut String) -> fmt::Result {
    out.push_str("## 1. WGSL Built-in Shader Functions\n\n");
    out.push_str(
        "Plain built-in functions map directly to optimized WGSL kernel implementations.\n\n",
    );
    writeln!(
        out,
        "| Function | Aliases | WGSL Callee | Arity | Description |"
    )?;
    writeln!(out, "|:---|:---|:---|:---|:---|")?;
    for (func, aliases, callee, arity, desc) in BUILTINS_META {
        writeln!(
            out,
            "| **`{func}`** | {aliases} | `{callee}` | {arity} | {desc} |"
        )?;
    }
    writeln!(out)?;
    Ok(())
}

fn append_special_forms(out: &mut String) {
    out.push_str("## 2. Special Lowering Forms\n\n");
    out.push_str(
        "Special forms require customized transpiler AST lowering or compile-time unrolling:\n\n\
         - **`vec2` (`vec2(x, y)`)**: Constructs a 2D floating-point vector (`vec2<f32>(x, y)`).\n\
         - **`vec3` / `rgb` (`vec3(x, y, z)`)**: Constructs a 3D vector or RGB color vector.\n\
         - **`vec4` / `rgba` / `sdf_mat` (`vec4(x, y, z, w)`)**: Constructs a 4D vector or material property.\n\
         - **`pow` (`pow(base, exp)`)**: Safe exponentiation with positive-base guarding.\n\
         - **`mod` / `fmod` (`mod(x, y)`)**: Floored modulo operation matching GLSL/WGSL mathematical modulo.\n\
         - **`select` (`select(cond, if_true, if_false)`)**: Ternary component selection with branchless evaluation.\n\
         - **`fold` (`fold(n, init, (i, acc) => next)`)**: Compile-time bounded loop unrolling up to `n` iterations.\n\
         - **`curve_dist` (`curve_dist(p, x => y)`)**: Slope-corrected Euclidean distance to the functional graph `y = f(x)`.\n\n",
    );
}

fn append_shader_bindings(out: &mut String) -> fmt::Result {
    out.push_str("## 3. Shader Identifier Bindings\n\n");
    out.push_str(
        "Global identifiers automatically bound and available in visual shader expressions:\n\n",
    );
    writeln!(
        out,
        "| Identifier | Aliases | WGSL Binding | Type | Description |"
    )?;
    writeln!(out, "|:---|:---|:---|:---|:---|")?;
    for (ident, aliases, wgsl, ty, desc) in BINDINGS_META {
        writeln!(
            out,
            "| **`{ident}`** | {aliases} | `{wgsl}` | `{ty}` | {desc} |"
        )?;
    }
    writeln!(out)?;
    Ok(())
}

fn append_theme_and_stem_tags(out: &mut String) -> fmt::Result {
    out.push_str("## 4. Per-Track Audio Feature Bindings\n\n");
    out.push_str(
        "Any declared audio track or role stem can be inspected by name (`<track>.<feature>` or `<role>_stem.<feature>`):\n\n\
         - **Track / Stem Selectors:** any track identifier (`kick.env`, `bass.rms`, `lead.centroid`, `hats.flux`) or role slot (`kick_stem`, `snare_stem`, `hat_stem`, `bass_stem`, `lead_stem`, `pad_stem`, `vocal_stem`, `fx_stem`).\n\
         - **Features:** `.rms` (`energy`, `level`), `.peak`, `.env` (`envelope`, `gate`, `transient`, `hit`), `.flux` (`onset`, `attack`), `.centroid` (`bright`, `brightness`), `.low` (`bass`, `sub`), `.mid` (`body`), `.high` (`air`, `treble`).\n\n",
    );

    out.push_str("## 5. Visual Color Grading Themes\n\n");
    out.push_str(
        "Color grading themes selectable via `VideoOut(theme: #...)` or `palette(t, #...)`:\n\n",
    );
    writeln!(
        out,
        "| ID | Theme Tag | Accepted Aliases | Aesthetic Description |"
    )?;
    writeln!(out, "|:---|:---|:---|:---|")?;

    for theme in VisualTheme::ALL {
        let aliases_str = theme
            .aliases()
            .iter()
            .map(|a| format!("`#{a}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let desc = match theme {
            VisualTheme::Auto => "Scene-native dynamic color grading",
            VisualTheme::Cyberpunk => "Neon magenta, cyan, and retro-futuristic synthwave violet",
            VisualTheme::EmeraldCrt => "Vintage green phosphor monochrome CRT monitor",
            VisualTheme::SolarGold => "Warm solar amber, gold, and incandescent radiation",
            VisualTheme::ArcticIce => "Glacial cyan, arctic frost blue, and deep sapphire",
            VisualTheme::Ultraviolet => "Deep ultraviolet indigo, electric purple, and neon violet",
            VisualTheme::Monochrome => "High-contrast silver gelatin black-and-white noir",
            VisualTheme::Infrared => {
                "Thermal imaging false-color gradient (crimson, magma, white-hot)"
            }
        };
        writeln!(
            out,
            "| {} | **`#{}`** | {} | {} |",
            theme.id(),
            theme.as_str(),
            aliases_str,
            desc
        )?;
    }
    writeln!(out)?;
    Ok(())
}

pub fn generate_shader_builtins_markdown() -> Result<String, fmt::Error> {
    let mut out = String::new();
    out.push_str("# Tona Visual Shader Engine Reference\n\n");
    out.push_str(
        "> **Normative Reference**: Transpiler builtins & bindings in `crates/tonalang/src/visual_shader/`\n\n",
    );
    out.push_str(
        "Tona includes a built-in domain-specific shader sub-language for custom 2D/3D visualizers\n\
         (`VideoOut(shader: ...)`). The transpiler converts mathematical expressions directly to validated WGSL compute kernels.\n\n",
    );

    append_plain_builtins(&mut out)?;
    append_special_forms(&mut out);
    append_shader_bindings(&mut out)?;
    append_theme_and_stem_tags(&mut out)?;

    for sym in shader_builtin_names()
        .into_iter()
        .chain(shader_binding_names())
    {
        assert!(
            out.contains(&format!("`{sym}`")),
            "visual_shader SSOT symbol `{sym}` missing from generated shader_builtins.md"
        );
    }

    Ok(out)
}

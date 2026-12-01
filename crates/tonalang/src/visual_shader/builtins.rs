//! Built-in function table of the `Tona` visual shader sub-language.
//!
//! Plain builtins map 1:1 onto a WGSL function (`sd_ring` → `vs_sd_ring`) with a fixed arity,
//! optional trailing defaults, and a return-type rule. Constructs that need bespoke lowering
//! (`vec2`, `pow`, `mod`, `select`, `fold`, `curve_dist`) are [`SpecialForm`]s.

use super::{WgslType, bindings::THEME_PARAM_WGSL};

/// How the WGSL return type of a plain builtin is derived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReturnRule {
    /// Always this type.
    Fixed(WgslType),
    /// Same type as the first argument (`sin(v)`, `normalize(v)`).
    SameAsFirst,
    /// Component-wise: all vector arguments must agree and scalar arguments are splatted to
    /// that vector type (`mix(a, b, 0.5)`, `clamp(v, 0.0, 1.0)`, `step(0.5, v)`).
    Broadcast,
}

/// One plain builtin shader function.
pub(super) struct BuiltinFn {
    /// Accepted `Tona` spellings (canonical first).
    pub(super) names: &'static [&'static str],
    /// WGSL callee.
    pub(super) wgsl: &'static str,
    /// Number of required arguments.
    pub(super) required: usize,
    /// WGSL expressions appended for omitted trailing optional arguments.
    pub(super) defaults: &'static [&'static str],
    /// Return type rule.
    pub(super) ret: ReturnRule,
}

impl BuiltinFn {
    /// Maximum accepted argument count.
    pub(super) const fn max_args(&self) -> usize {
        self.required + self.defaults.len()
    }
}

const NO_DEFAULTS: &[&str] = &[];
const GLOW_DEFAULT_INTENSITY: &[&str] = &["1.0"];
const PALETTE_DEFAULT_THEME: &[&str] = &[THEME_PARAM_WGSL];

const fn builtin(
    names: &'static [&'static str],
    wgsl: &'static str,
    required: usize,
    ret: ReturnRule,
) -> BuiltinFn {
    BuiltinFn {
        names,
        wgsl,
        required,
        defaults: NO_DEFAULTS,
        ret,
    }
}

const fn to_f32(names: &'static [&'static str], wgsl: &'static str, required: usize) -> BuiltinFn {
    builtin(names, wgsl, required, ReturnRule::Fixed(WgslType::F32))
}

const fn to_vec2(names: &'static [&'static str], wgsl: &'static str, required: usize) -> BuiltinFn {
    builtin(names, wgsl, required, ReturnRule::Fixed(WgslType::Vec2))
}

const fn to_vec3(names: &'static [&'static str], wgsl: &'static str, required: usize) -> BuiltinFn {
    builtin(names, wgsl, required, ReturnRule::Fixed(WgslType::Vec3))
}

const fn same(names: &'static [&'static str], wgsl: &'static str, required: usize) -> BuiltinFn {
    builtin(names, wgsl, required, ReturnRule::SameAsFirst)
}

const fn broadcast(
    names: &'static [&'static str],
    wgsl: &'static str,
    required: usize,
) -> BuiltinFn {
    builtin(names, wgsl, required, ReturnRule::Broadcast)
}

/// All plain builtins.
pub(super) const SHADER_BUILTINS: &[BuiltinFn] = &[
    // Component-wise math.
    same(&["sin"], "sin", 1),
    same(&["cos"], "cos", 1),
    same(&["tan"], "tan", 1),
    same(&["asin"], "asin", 1),
    same(&["acos"], "acos", 1),
    same(&["atan"], "atan", 1),
    same(&["sinh"], "sinh", 1),
    same(&["cosh"], "cosh", 1),
    same(&["tanh"], "tanh", 1),
    same(&["sqrt"], "sqrt", 1),
    same(&["abs"], "abs", 1),
    same(&["sign"], "sign", 1),
    same(&["floor"], "floor", 1),
    same(&["ceil"], "ceil", 1),
    same(&["round"], "round", 1),
    same(&["fract"], "fract", 1),
    same(&["exp"], "exp", 1),
    same(&["exp2"], "exp2", 1),
    same(&["log"], "log", 1),
    same(&["log2"], "log2", 1),
    same(&["saturate"], "saturate", 1),
    same(&["normalize"], "normalize", 1),
    same(&["reflect"], "reflect", 2),
    to_f32(&["atan2"], "atan2", 2),
    broadcast(&["min"], "min", 2),
    broadcast(&["max"], "max", 2),
    broadcast(&["clamp"], "clamp", 3),
    broadcast(&["step"], "step", 2),
    broadcast(&["smoothstep"], "smoothstep", 3),
    broadcast(&["mix", "lerp"], "mix", 3),
    to_f32(&["length"], "length", 1),
    to_f32(&["distance"], "distance", 2),
    to_f32(&["dot"], "dot", 2),
    to_vec3(&["cross"], "cross", 2),
    // Color.
    to_vec3(&["hsv"], "vs_hsv", 3),
    to_vec3(&["iq_palette"], "vs_iq_palette", 5),
    BuiltinFn {
        names: &["palette", "cosine_palette"],
        wgsl: "vs_palette",
        required: 1,
        defaults: PALETTE_DEFAULT_THEME,
        ret: ReturnRule::Fixed(WgslType::Vec3),
    },
    // Antialiased drawing.
    BuiltinFn {
        names: &["glow", "neon_glow"],
        wgsl: "vs_glow",
        required: 2,
        defaults: GLOW_DEFAULT_INTENSITY,
        ret: ReturnRule::Fixed(WgslType::F32),
    },
    to_f32(&["stroke"], "vs_stroke", 2),
    to_f32(&["fill"], "vs_fill", 1),
    // Domain transforms.
    to_vec2(&["rot2", "rotate2d"], "vs_rot2", 2),
    to_vec3(&["rot_x"], "vs_rot_x", 2),
    to_vec3(&["rot_y"], "vs_rot_y", 2),
    to_vec3(&["rot_z"], "vs_rot_z", 2),
    to_vec2(&["kaleido", "kaleidoscope2d"], "vs_kaleido", 2),
    to_vec3(&["fold_radial3", "kaleido3"], "vs_fold_radial3", 2),
    to_vec2(&["repeat2", "mod2"], "vs_repeat2", 2),
    to_vec3(&["repeat3", "mod3"], "vs_repeat3", 2),
    to_vec3(&["twist3", "twist"], "vs_twist3", 2),
    to_vec3(&["bend3", "bend"], "vs_bend3", 2),
    // SDF combinators.
    to_f32(&["smin", "smooth_min"], "vs_smin", 3),
    to_f32(&["smax", "smooth_max"], "vs_smax", 3),
    to_f32(&["ssub", "smooth_sub"], "vs_ssub", 3),
    to_f32(&["op_onion", "onion", "shell"], "vs_op_onion", 2),
    // 2D SDFs.
    to_f32(&["sd_circle", "circle"], "vs_sd_circle", 2),
    to_f32(&["sd_ring", "ring"], "vs_sd_ring", 3),
    to_f32(&["sd_box2", "rect"], "vs_sd_box2", 2),
    to_f32(&["sd_hex", "hexagon"], "vs_sd_hex", 2),
    to_f32(&["sd_polygon", "polygon"], "vs_sd_polygon", 3),
    to_f32(&["sd_star", "star"], "vs_sd_star", 4),
    to_f32(&["sd_segment", "segment", "line"], "vs_sd_segment2", 3),
    // 3D SDFs.
    to_f32(&["sd_sphere", "sphere"], "vs_sd_sphere", 2),
    to_f32(&["sd_box", "box3"], "vs_sd_box", 2),
    to_f32(&["sd_cube", "cube"], "vs_sd_cube", 2),
    to_f32(&["sd_torus", "torus"], "vs_sd_torus", 3),
    to_f32(&["sd_octahedron", "octahedron"], "vs_sd_octahedron", 2),
    to_f32(&["sd_hex_prism", "hex_prism"], "vs_sd_hex_prism", 2),
    to_f32(&["sd_cylinder", "cylinder"], "vs_sd_cylinder", 3),
    to_f32(&["sd_capsule", "capsule"], "vs_sd_capsule", 4),
    to_f32(&["sd_gyroid", "gyroid"], "vs_sd_gyroid", 3),
    to_f32(&["sd_mandelbulb", "mandelbulb"], "vs_sd_mandelbulb", 2),
    // Noise and procedural patterns.
    to_f32(&["hash21", "hash"], "vs_hash21", 1),
    to_f32(&["noise", "perlin"], "vs_noise", 1),
    to_f32(&["fbm"], "vs_fbm", 1),
    to_vec2(&["domain_warp", "warp_domain"], "vs_domain_warp", 3),
    to_vec2(&["voronoi"], "vs_voronoi", 2),
    to_f32(&["chladni"], "vs_chladni", 3),
    to_vec3(&["starfield", "stars"], "vs_starfield", 2),
    to_f32(&["neon_grid", "horizon_grid"], "vs_neon_grid", 2),
    // Live audio buffers.
    to_f32(&["spectrum", "fft"], "vs_spectrum", 1),
    to_f32(&["wave", "waveform", "scope"], "vs_wave", 1),
    to_f32(&["wave_l", "scope_l"], "vs_wave_l", 1),
    to_f32(&["wave_r", "scope_r"], "vs_wave_r", 1),
];

/// Looks up a plain builtin by any spelling.
pub(super) fn find_builtin(name: &str) -> Option<&'static BuiltinFn> {
    SHADER_BUILTINS
        .iter()
        .find(|builtin| builtin.names.contains(&name))
}

/// Constructs with bespoke lowering rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SpecialForm {
    /// `vec2(x)` / `vec2(x, y)`.
    Vec2,
    /// `vec3(x)` / `vec3(x, y, z)` / `vec3(v2, z)`; alias `rgb`.
    Vec3,
    /// `vec4(...)`; aliases `rgba`, `sdf_mat`.
    Vec4,
    /// `pow(x, y)` with a positive-base guard.
    Pow,
    /// `mod(x, y)`: floored modulo.
    Mod,
    /// `select(cond, if_true, if_false)`.
    Select,
    /// `fold(n, init, (i, acc) -> next)`: compile-time bounded loop.
    Fold,
    /// `curve_dist(p, x -> y)`: slope-corrected distance to the graph `y = f(x)`.
    CurveDist,
}

impl SpecialForm {
    /// All special forms.
    pub(super) const ALL: [Self; 8] = [
        Self::Vec2,
        Self::Vec3,
        Self::Vec4,
        Self::Pow,
        Self::Mod,
        Self::Select,
        Self::Fold,
        Self::CurveDist,
    ];

    /// Accepted spellings (canonical first).
    pub(super) const fn names(self) -> &'static [&'static str] {
        match self {
            Self::Vec2 => &["vec2"],
            Self::Vec3 => &["vec3", "rgb"],
            Self::Vec4 => &["vec4", "rgba", "sdf_mat"],
            Self::Pow => &["pow"],
            Self::Mod => &["mod", "fmod"],
            Self::Select => &["select"],
            Self::Fold => &["fold"],
            Self::CurveDist => &["curve_dist"],
        }
    }

    /// Looks up a special form by any spelling.
    pub(super) fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|form| form.names().contains(&name))
    }
}

/// Every built-in function spelling (plain builtins and special forms), for SPEC drift tests
/// and completions.
#[must_use]
pub fn shader_builtin_names() -> alloc::vec::Vec<&'static str> {
    SHADER_BUILTINS
        .iter()
        .flat_map(|builtin| builtin.names.iter().copied())
        .chain(
            SpecialForm::ALL
                .into_iter()
                .flat_map(|form| form.names().iter().copied()),
        )
        .collect()
}

//! Strongly-typed GPU visualization presets, modular overlay modes, color themes,
//! domain symmetry folding modes, and render configuration (`tona_video::presets`).

use crate::pipeline::VideoError;

/// Built-in visual scene presets for the GPU compute shader pipeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VideoPreset {
    /// 3D SDF raymarched centerpiece + synthwave sun + horizon grid + 64-bin waterfall + stereo scope.
    #[default]
    CyberpunkSpectrum,
    /// Precision studio spectrum analyzer, 256-row waterfall spectrogram, and stereo correlation HUD.
    StudioMeters,
    /// Full-canvas analog CRT vector phosphor X-Y Lissajous phase scope and dual-trace stereo waveform.
    LissajousOscilloscope,
    /// Infinite beat-synced hyperbolic hexagonal/octagonal neon warp tunnel with radial scope.
    NeonTunnel,
    /// Dihedral N-fold kaleidoscopic 3D Kleinian / Mandelbox crystal cathedral with cosine palettes.
    FractalMandala,
    /// Volumetric domain-warped FBM aurora borealis and 3D stem-reactive ferrofluid metaball cluster.
    PlasmaAurora,
    /// Polar 360-degree 64-bin circular harmonic equalizer, beat shockwaves, and polar waveform halo.
    RadialHarmonics,
    /// Physical standing-wave Chladni cymatics resonant plate with frequency-morphing nodal filaments.
    ChladniCymatics,
    /// Audio-sculpted 3D neon wireframe mountain canyon and reflective cyber-river with twin-ring sunset.
    SynthwaveCanyon,
    /// Bioluminescent 2nd-order Voronoi cellular membrane and refractive liquid caustics with stem nuclei.
    VoronoiCaustics,
    /// 3D strange attractor phase-space filaments and harmonic orbital shells rotating in perspective.
    QuantumAttractor,
    /// Relativistic Kerr black hole with gravitational Einstein lensing, Doppler accretion disk, and polar jets.
    BlackholeGravitational,
    /// Neo-Tokyo cyber-noir skyscraper skyline with audio-lit window grids and rain-slicked street mirror reflections.
    CyberCityRain,
    /// Raymarched bioluminescent amethyst and quartz crystal geode cavern over a subterranean mirror lake.
    CrystalCavern,
    /// Total solar eclipse with volumetric diamond-ring magnetic corona plumes and H-alpha prominence loops.
    SolarEclipse,
    /// Sacred golden-ratio phyllotaxis glass lotus mandala unfolding over a moonlit acoustic ripple pond.
    LotusZenGarden,
    /// Apple iTunes / Flight404 Magnetosphere-inspired deep-space cosmos with beat-breathing 3D silk ribbons, glowing celestial core, and orbiting starlight bokeh orbs.
    CelestialMagnetosphere,
    /// Ultra-clean minimalist precision spline curve and optional parallel ridgelines on a pitch-black studio canvas.
    MinimalSpline,
    /// User-coded `Tona` 2D/3D SDF GPU shader compiled dynamically to a GPU compute kernel.
    CustomShader,
}

impl VideoPreset {
    /// All built-in GPU visual presets in canonical palette ID order (`0..=17`).
    pub const ALL: [Self; 18] = [
        Self::CyberpunkSpectrum,
        Self::StudioMeters,
        Self::LissajousOscilloscope,
        Self::NeonTunnel,
        Self::FractalMandala,
        Self::PlasmaAurora,
        Self::RadialHarmonics,
        Self::ChladniCymatics,
        Self::SynthwaveCanyon,
        Self::VoronoiCaustics,
        Self::QuantumAttractor,
        Self::BlackholeGravitational,
        Self::CyberCityRain,
        Self::CrystalCavern,
        Self::SolarEclipse,
        Self::LotusZenGarden,
        Self::CelestialMagnetosphere,
        Self::MinimalSpline,
    ];

    /// Numeric preset identifier passed into `GpuVisualUniforms::palette_id`.
    #[must_use]
    pub const fn preset_id(self) -> u32 {
        match self {
            Self::CyberpunkSpectrum => 0,
            Self::StudioMeters => 1,
            Self::LissajousOscilloscope => 2,
            Self::NeonTunnel => 3,
            Self::FractalMandala => 4,
            Self::PlasmaAurora => 5,
            Self::RadialHarmonics => 6,
            Self::ChladniCymatics => 7,
            Self::SynthwaveCanyon => 8,
            Self::VoronoiCaustics => 9,
            Self::QuantumAttractor => 10,
            Self::BlackholeGravitational => 11,
            Self::CyberCityRain => 12,
            Self::CrystalCavern => 13,
            Self::SolarEclipse => 14,
            Self::LotusZenGarden => 15,
            Self::CelestialMagnetosphere => 16,
            Self::MinimalSpline => 17,
            Self::CustomShader => 18,
        }
    }

    /// Resolves a numeric palette/preset identifier (`0..=18`) into a [`VideoPreset`].
    #[must_use]
    pub const fn from_id(id: u32) -> Self {
        match id {
            1 => Self::StudioMeters,
            2 => Self::LissajousOscilloscope,
            3 => Self::NeonTunnel,
            4 => Self::FractalMandala,
            5 => Self::PlasmaAurora,
            6 => Self::RadialHarmonics,
            7 => Self::ChladniCymatics,
            8 => Self::SynthwaveCanyon,
            9 => Self::VoronoiCaustics,
            10 => Self::QuantumAttractor,
            11 => Self::BlackholeGravitational,
            12 => Self::CyberCityRain,
            13 => Self::CrystalCavern,
            14 => Self::SolarEclipse,
            15 => Self::LotusZenGarden,
            16 => Self::CelestialMagnetosphere,
            17 => Self::MinimalSpline,
            18 => Self::CustomShader,
            _ => Self::CyberpunkSpectrum,
        }
    }

    /// Canonical `snake_case` identifier for CLI flags and `Tona` `#preset` tags.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CyberpunkSpectrum => "cyberpunk_spectrum",
            Self::StudioMeters => "studio_meters",
            Self::LissajousOscilloscope => "lissajous_oscilloscope",
            Self::NeonTunnel => "neon_tunnel",
            Self::FractalMandala => "fractal_mandala",
            Self::PlasmaAurora => "plasma_aurora",
            Self::RadialHarmonics => "radial_harmonics",
            Self::ChladniCymatics => "chladni_cymatics",
            Self::SynthwaveCanyon => "synthwave_canyon",
            Self::VoronoiCaustics => "voronoi_caustics",
            Self::QuantumAttractor => "quantum_attractor",
            Self::BlackholeGravitational => "blackhole_gravitational",
            Self::CyberCityRain => "cyber_city_rain",
            Self::CrystalCavern => "crystal_cavern",
            Self::SolarEclipse => "solar_eclipse",
            Self::LotusZenGarden => "lotus_zen_garden",
            Self::CelestialMagnetosphere => "celestial_magnetosphere",
            Self::MinimalSpline => "minimal_spline",
            Self::CustomShader => "custom_shader",
        }
    }

    /// Human-readable display title for the visual preset.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::CyberpunkSpectrum => "Cyberpunk Spectrum & Outrun Core",
            Self::StudioMeters => "Mastering Studio Analyzer & Waterfall",
            Self::LissajousOscilloscope => "Vector CRT Lissajous & Dual Scope",
            Self::NeonTunnel => "Hyperbolic Neon Cyber-Warp Tunnel",
            Self::FractalMandala => "Kaleidoscopic Kleinian Fractal Cathedral",
            Self::PlasmaAurora => "Volumetric Aurora Nebula & Ferrofluid Core",
            Self::RadialHarmonics => "Polar 360° Harmonic Ring & Shockwaves",
            Self::ChladniCymatics => "Chladni Cymatics Standing-Wave Resonator",
            Self::SynthwaveCanyon => "Outrun Sunset & Reflective Cyber-Canyon",
            Self::VoronoiCaustics => "Bioluminescent Abyssal Reef & Caustics",
            Self::QuantumAttractor => "Celestial Astrolabe & Attractor Ribbon",
            Self::BlackholeGravitational => "Relativistic Black Hole & Deep Nebula",
            Self::CyberCityRain => "Neo-Tokyo Cyber-Noir Skyline & Rain Reflections",
            Self::CrystalCavern => "Raymarched Bioluminescent Amethyst Geode Cavern",
            Self::SolarEclipse => "Total Solar Eclipse & Diamond-Ring Corona",
            Self::LotusZenGarden => "Sacred Glass Lotus & Moonlit Ripple Pond",
            Self::CelestialMagnetosphere => "Celestial Magnetosphere & Beat-Synced Silk Ribbons",
            Self::MinimalSpline => "Minimalist Precision Spline Curve on Pitch Black",
            Self::CustomShader => "Custom Tona GPU Shader",
        }
    }

    /// Summary description of the preset's visual architecture and audio-reactive bindings.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::CyberpunkSpectrum => {
                "3D SDF morphing torus-octahedron core, synthwave sun, laser horizon grid, 64-bin spectrum, and stereo scope."
            }
            Self::StudioMeters => {
                "Calibrated dB/decade mastering graticule, 64-bin segmented LED spectrum analyzer, 256-row scrolling waterfall spectrogram, and stereo correlation meters."
            }
            Self::LissajousOscilloscope => {
                "Emerald-cyan CRT phosphor radar reticle, high-density X-Y Lissajous phase vectorscope ribbon, and dual-trace L/R stereo time-domain waveforms."
            }
            Self::NeonTunnel => {
                "Infinite raymarched twisting polygonal warp tunnel with kick-driven camera propulsion, stem-reactive neon ribs, and circular waveform halo."
            }
            Self::FractalMandala => {
                "Dihedral N-fold kaleidoscopic 3D Kleinian orbital-trap fractal modulated by spectral centroid, sub-bass pulse, and Inigo Quilez cosine color palettes."
            }
            Self::PlasmaAurora => {
                "4-octave domain-warped FBM aurora borealis curtains with a raymarched 6-sphere liquid-chrome ferrofluid metaball cluster driven by 8 audio stems."
            }
            Self::RadialHarmonics => {
                "Polar 64-bin radial equalizer rays around a pulsing solar core with transient-triggered concentric shockwaves and a circular stereo waveform ring."
            }
            Self::ChladniCymatics => {
                "Coupled 2D Chladni acoustic plate eigenmodes whose mode numbers morph smoothly with spectral centroid and harmonic overtones."
            }
            Self::SynthwaveCanyon => {
                "Slow-gliding 3D wireframe canyon valley with layered mountain silhouettes, a warm scanline Outrun sunset, and a mirror-reflective cyber-river."
            }
            Self::VoronoiCaustics => {
                "Multi-layered abyssal ocean caustics, 2nd-order Voronoi bioluminescent coral membranes, and drifting parallax plankton bokeh."
            }
            Self::QuantumAttractor => {
                "Continuous 3D Lorenz strange-attractor laser ribbon, engraved golden astrolabe rings, and harmonic probability shells."
            }
            Self::BlackholeGravitational => {
                "Relativistic Kerr black hole with Einstein-ring starfield lensing, multi-temperature Doppler accretion filaments, and deep-space nebula."
            }
            Self::CyberCityRain => {
                "Multi-parallax Neo-Tokyo night skyline with FFT-illuminated skyscraper window grids, neon signage, and rain-rippled asphalt mirror reflections."
            }
            Self::CrystalCavern => {
                "3D SDF raymarched hexagonal amethyst and quartz crystal clusters with internal subsurface caustic glow over a subterranean mirror lake."
            }
            Self::SolarEclipse => {
                "Total solar eclipse with earthshine lunar crater relief, Baily's beads diamond-ring flare, H-alpha prominence loops, and FFT-sculpted coronal streamers."
            }
            Self::LotusZenGarden => {
                "Golden-ratio phyllotaxis 3D translucent glass lotus petals with gold-filigree veins unfolding over a moonlit acoustic ripple pond."
            }
            Self::CelestialMagnetosphere => {
                "Clean iTunes Magnetosphere-inspired deep-space cosmos where stars, 3D orbital silk light ribbons, and glowing bokeh orbs gently breathe and dance to the beat."
            }
            Self::MinimalSpline => {
                "Ultra-clean anti-aliased harmonic spline curve, subtle zero-baseline graticule, and precision node anchors on a pure pitch-black studio canvas."
            }
            Self::CustomShader => {
                "User-coded Tona 2D/3D SDF GPU shader compiled dynamically to a GPU compute kernel with full stem, FFT, and morph integration."
            }
        }
    }

    /// Parses a preset name from CLI or `Tona` configuration.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError::InvalidConfig`] if `name` is not a recognized preset.
    pub fn from_name(name: &str) -> Result<Self, VideoError> {
        match name
            .trim()
            .trim_start_matches('#')
            .to_ascii_lowercase()
            .as_str()
        {
            "cyberpunk_spectrum" | "cyberpunk" | "raymarch" | "outrun" | "3d" | "sdf"
            | "default" | "0" => Ok(Self::CyberpunkSpectrum),
            "studio_meters" | "studio" | "meters" | "waterfall" | "spectrogram" | "spectrum"
            | "analyzer" | "1" => Ok(Self::StudioMeters),
            "lissajous_oscilloscope"
            | "lissajous"
            | "oscilloscope"
            | "scope"
            | "vector"
            | "xy"
            | "crt"
            | "2" => Ok(Self::LissajousOscilloscope),
            "neon_tunnel" | "tunnel" | "warp_tunnel" | "hyper_tunnel" | "cyber_tunnel" | "warp"
            | "3" => Ok(Self::NeonTunnel),
            "fractal_mandala" | "mandala" | "fractal" | "kaleidoscope" | "kleinian"
            | "mandelbulb" | "crystal" | "4" => Ok(Self::FractalMandala),
            "plasma_aurora" | "aurora" | "plasma" | "nebula" | "ferrofluid" | "metaballs" | "5" => {
                Ok(Self::PlasmaAurora)
            }
            "radial_harmonics" | "radial" | "polar" | "polar_harmonics" | "circular" | "rings"
            | "harmonic_ring" | "6" => Ok(Self::RadialHarmonics),
            "chladni_cymatics" | "cymatics" | "chladni" | "nodal" | "standing_wave"
            | "resonator" | "7" => Ok(Self::ChladniCymatics),
            "synthwave_canyon" | "canyon" | "synthwave" | "wireframe_canyon" | "mountains"
            | "terrain" | "grid_canyon" | "valley" | "8" => Ok(Self::SynthwaveCanyon),
            "voronoi_caustics" | "voronoi" | "caustics" | "cells" | "cellular" | "liquid"
            | "bioluminescent" | "reef" | "9" => Ok(Self::VoronoiCaustics),
            "quantum_attractor" | "attractor" | "quantum" | "lorenz" | "orbitals"
            | "strange_attractor" | "10" => Ok(Self::QuantumAttractor),
            "blackhole_gravitational"
            | "blackhole"
            | "black_hole"
            | "gravitational"
            | "singularity"
            | "accretion"
            | "gargantua"
            | "event_horizon"
            | "lensing"
            | "11" => Ok(Self::BlackholeGravitational),
            "cyber_city_rain" | "cyber_city" | "blade_runner" | "blade_runner_rain"
            | "neon_rain" | "neon_city" | "tokyo_rain" | "skyline" | "metropolis" | "city_rain"
            | "12" => Ok(Self::CyberCityRain),
            "crystal_cavern" | "geode_sanctuary" | "amethyst_cavern" | "amethyst"
            | "crystal_cave" | "crystals" | "geode" | "cavern" | "13" => Ok(Self::CrystalCavern),
            "solar_eclipse" | "celestial_eclipse" | "eclipse" | "diamond_ring" | "corona"
            | "solar_corona" | "totality" | "14" => Ok(Self::SolarEclipse),
            "lotus_zen_garden" | "harmonic_lotus" | "lotus" | "zen_garden" | "zen"
            | "sacred_lotus" | "water_lily" | "pond" | "phyllotaxis" | "15" => {
                Ok(Self::LotusZenGarden)
            }
            "celestial_magnetosphere"
            | "itunes_magnetosphere"
            | "magnetosphere"
            | "itunes"
            | "itunes_cosmos"
            | "apple_cosmos"
            | "apple"
            | "cosmos"
            | "space_ribbon"
            | "celestial"
            | "16" => Ok(Self::CelestialMagnetosphere),
            "minimal_spline" | "minimal_curve" | "minimal" | "spline" | "black_curve" | "curve"
            | "op1" | "braun" | "monochrome_curve" | "clean_curve" | "17" => {
                Ok(Self::MinimalSpline)
            }
            "custom" | "custom_shader" | "user" | "user_shader" | "shader" | "script" | "tona"
            | "18" => Ok(Self::CustomShader),
            other => Err(VideoError::InvalidConfig(format!(
                "unknown video preset '{other}' (expected 0..=18 or preset name)"
            ))),
        }
    }
}

/// Modular spectrum analyzer overlay mode (`shader_params[6]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VisualSpectrumMode {
    /// Scene-default spectrum behavior.
    #[default]
    Auto = 0,
    /// Disable the spectrum and waterfall overlay pass completely.
    Off = 1,
    /// Lower-third 64-bin glowing horizon equalizer bars with mini waterfall strip.
    HorizonBars = 2,
    /// Full-canvas mastering LED bar analyzer + 256-row scrolling waterfall spectrogram.
    StudioAnalyzer = 3,
    /// Compact top-docked 64-bin translucent telemetry HUD strip.
    TopHud = 4,
    /// Symmetrical center-line vertically mirrored 64-bin equalizer reflection.
    MirrorEq = 5,
    /// Smooth upward-rising spectral flame/aurora curtain along the lower horizon.
    BottomFlame = 6,
}

impl VisualSpectrumMode {
    /// All modular spectrum modes in canonical ID order (`0..=6`).
    pub const ALL: [Self; 7] = [
        Self::Auto,
        Self::Off,
        Self::HorizonBars,
        Self::StudioAnalyzer,
        Self::TopHud,
        Self::MirrorEq,
        Self::BottomFlame,
    ];

    /// Numeric mode ID stored in `shader_params[6]`.
    #[must_use]
    pub const fn id(self) -> u32 {
        self as u32
    }

    /// Canonical `snake_case` identifier for `Tona` `#spectrum` tags.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Off => "off",
            Self::HorizonBars => "horizon_bars",
            Self::StudioAnalyzer => "studio_analyzer",
            Self::TopHud => "top_hud",
            Self::MirrorEq => "mirror_eq",
            Self::BottomFlame => "bottom_flame",
        }
    }

    /// Parses a spectrum mode tag or string name.
    ///
    /// # Errors
    /// Returns [`VideoError::InvalidConfig`] if `name` is not a recognized spectrum mode.
    pub fn from_name(name: &str) -> Result<Self, VideoError> {
        match name
            .trim()
            .trim_start_matches('#')
            .to_ascii_lowercase()
            .as_str()
        {
            "auto" | "default" | "0" => Ok(Self::Auto),
            "off" | "none" | "hidden" | "false" | "1" => Ok(Self::Off),
            "horizon_bars" | "bars" | "horizon" | "outrun_bars" | "lower_third" | "2" => {
                Ok(Self::HorizonBars)
            }
            "studio_analyzer" | "studio" | "waterfall" | "analyzer" | "full" | "3" => {
                Ok(Self::StudioAnalyzer)
            }
            "top_hud" | "hud" | "top" | "top_strip" | "telemetry" | "4" => Ok(Self::TopHud),
            "mirror_eq" | "mirror" | "symmetric_eq" | "center_eq" | "symmetric" | "5" => {
                Ok(Self::MirrorEq)
            }
            "bottom_flame" | "flame" | "fire_eq" | "curtain" | "aurora_bars" | "6" => {
                Ok(Self::BottomFlame)
            }
            other => Err(VideoError::InvalidConfig(format!(
                "unknown spectrum_mode '{other}' (expected: auto, off, horizon_bars, studio_analyzer, top_hud, mirror_eq, bottom_flame)"
            ))),
        }
    }
}

/// Modular oscilloscope and X-Y Lissajous overlay mode (`shader_params[7]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VisualScopeMode {
    /// Scene-default oscilloscope behavior.
    #[default]
    Auto = 0,
    /// Disable the oscilloscope and Lissajous overlay pass completely.
    Off = 1,
    /// Upper-left time-domain stereo waveform + upper-right X-Y Lissajous phase HUD.
    SplitHud = 2,
    /// Full-canvas vector CRT X-Y Lissajous phase ribbon + lower dual-trace scope.
    FullLissajous = 3,
    /// Centered octagonal portal frame with stereo phase vectorscope inside.
    PortalOctagon = 4,
    /// 360-degree polar stereo waveform halo ring + subtle center Lissajous core.
    CircularHalo = 5,
    /// Full-width 3D perspective horizon stereo wave ribbon with harmonic glow.
    Ribbon3d = 6,
}

impl VisualScopeMode {
    /// All modular oscilloscope modes in canonical ID order (`0..=6`).
    pub const ALL: [Self; 7] = [
        Self::Auto,
        Self::Off,
        Self::SplitHud,
        Self::FullLissajous,
        Self::PortalOctagon,
        Self::CircularHalo,
        Self::Ribbon3d,
    ];

    /// Numeric mode ID stored in `shader_params[7]`.
    #[must_use]
    pub const fn id(self) -> u32 {
        self as u32
    }

    /// Canonical `snake_case` identifier for `Tona` `#scope` tags.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Off => "off",
            Self::SplitHud => "split_hud",
            Self::FullLissajous => "full_lissajous",
            Self::PortalOctagon => "portal_octagon",
            Self::CircularHalo => "circular_halo",
            Self::Ribbon3d => "ribbon_3d",
        }
    }

    /// Parses a scope mode tag or string name.
    ///
    /// # Errors
    /// Returns [`VideoError::InvalidConfig`] if `name` is not a recognized scope mode.
    pub fn from_name(name: &str) -> Result<Self, VideoError> {
        match name
            .trim()
            .trim_start_matches('#')
            .to_ascii_lowercase()
            .as_str()
        {
            "auto" | "default" | "0" => Ok(Self::Auto),
            "off" | "none" | "hidden" | "false" | "1" => Ok(Self::Off),
            "split_hud" | "split" | "hud" | "corner_hud" | "corners" | "2" => Ok(Self::SplitHud),
            "full_lissajous" | "lissajous" | "crt" | "xy" | "vector_crt" | "vector" | "3" => {
                Ok(Self::FullLissajous)
            }
            "portal_octagon" | "portal" | "octagon" | "tunnel_scope" | "center_portal" | "4" => {
                Ok(Self::PortalOctagon)
            }
            "circular_halo" | "halo" | "ring" | "orbital_ring" | "circular" | "polar" | "5" => {
                Ok(Self::CircularHalo)
            }
            "ribbon_3d" | "ribbon" | "wave_ribbon" | "horizon_wave" | "laser_wave" | "6" => {
                Ok(Self::Ribbon3d)
            }
            other => Err(VideoError::InvalidConfig(format!(
                "unknown scope_mode '{other}' (expected: auto, off, split_hud, full_lissajous, portal_octagon, circular_halo, ribbon_3d)"
            ))),
        }
    }
}

/// Modular color grading theme override (`shader_params[8]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VisualColorTheme {
    /// Scene-native color palette.
    #[default]
    Auto = 0,
    /// Outrun neon magenta, electric cyan, and deep violet.
    Cyberpunk = 1,
    /// Oscilloscope phosphor emerald green and mint cyan.
    EmeraldCrt = 2,
    /// Warm solar gold, amber, and deep crimson.
    SolarGold = 3,
    /// Cryogenic glacial blue, ice cyan, and diamond white.
    ArcticIce = 4,
    /// Deep ultraviolet indigo, electric purple, and neon pink.
    Ultraviolet = 5,
    /// High-contrast silver-platinum monochrome noir.
    Monochrome = 6,
    /// Thermal infrared crimson, scarlet, and magma orange.
    Infrared = 7,
}

impl VisualColorTheme {
    /// All modular color grading themes in canonical ID order (`0..=7`).
    pub const ALL: [Self; 8] = [
        Self::Auto,
        Self::Cyberpunk,
        Self::EmeraldCrt,
        Self::SolarGold,
        Self::ArcticIce,
        Self::Ultraviolet,
        Self::Monochrome,
        Self::Infrared,
    ];

    /// Numeric theme ID stored in `shader_params[8]`.
    #[must_use]
    pub const fn id(self) -> u32 {
        self as u32
    }

    /// Canonical `snake_case` identifier for `Tona` `#theme` tags.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Cyberpunk => "cyberpunk",
            Self::EmeraldCrt => "emerald_crt",
            Self::SolarGold => "solar_gold",
            Self::ArcticIce => "arctic_ice",
            Self::Ultraviolet => "ultraviolet",
            Self::Monochrome => "monochrome",
            Self::Infrared => "infrared",
        }
    }

    /// Parses a color theme tag or string name.
    ///
    /// # Errors
    /// Returns [`VideoError::InvalidConfig`] if `name` is not a recognized color theme.
    pub fn from_name(name: &str) -> Result<Self, VideoError> {
        match name
            .trim()
            .trim_start_matches('#')
            .to_ascii_lowercase()
            .as_str()
        {
            "auto" | "default" | "0" => Ok(Self::Auto),
            "cyberpunk" | "magenta_cyan" | "outrun" | "neon" | "synthwave" | "1" => {
                Ok(Self::Cyberpunk)
            }
            "emerald_crt" | "emerald" | "crt" | "matrix" | "phosphor" | "green" | "2" => {
                Ok(Self::EmeraldCrt)
            }
            "solar_gold" | "solar" | "gold" | "amber" | "sun" | "fire" | "3" => Ok(Self::SolarGold),
            "arctic_ice" | "arctic" | "ice" | "cryo" | "glacier" | "glacial" | "cyan" | "4" => {
                Ok(Self::ArcticIce)
            }
            "ultraviolet" | "uv" | "violet" | "vaporwave" | "purple" | "indigo" | "5" => {
                Ok(Self::Ultraviolet)
            }
            "monochrome" | "mono" | "noir" | "bw" | "silver" | "6" => Ok(Self::Monochrome),
            "infrared" | "thermal" | "crimson" | "blood_moon" | "magma" | "7" => Ok(Self::Infrared),
            other => Err(VideoError::InvalidConfig(format!(
                "unknown color_theme '{other}' (expected: auto, cyberpunk, emerald_crt, solar_gold, arctic_ice, ultraviolet, monochrome, infrared)"
            ))),
        }
    }
}

/// Domain symmetry folding mode (`shader_params[12]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VisualMirrorMode {
    /// Standard unfolded viewport coordinates.
    #[default]
    Off = 0,
    /// Bilateral left-right mirror symmetry (`|x|`).
    Horizontal = 1,
    /// Bilateral top-bottom horizon reflection (`|y|`).
    Vertical = 2,
    /// Four-quadrant mirror symmetry (`|x|, |y|`).
    Quad = 3,
    /// 8-fold polar kaleidoscopic mirror symmetry.
    Polar = 4,
}

impl VisualMirrorMode {
    /// All modular domain symmetry folding modes in canonical ID order (`0..=4`).
    pub const ALL: [Self; 5] = [
        Self::Off,
        Self::Horizontal,
        Self::Vertical,
        Self::Quad,
        Self::Polar,
    ];

    /// Numeric mirror mode ID stored in `shader_params[12]`.
    #[must_use]
    pub const fn id(self) -> u32 {
        self as u32
    }

    /// Canonical `snake_case` identifier for `Tona` `#mirror` tags.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Horizontal => "horizontal",
            Self::Vertical => "vertical",
            Self::Quad => "quad",
            Self::Polar => "polar",
        }
    }

    /// Parses a mirror mode tag or string name.
    ///
    /// # Errors
    /// Returns [`VideoError::InvalidConfig`] if `name` is not a recognized mirror mode.
    pub fn from_name(name: &str) -> Result<Self, VideoError> {
        match name
            .trim()
            .trim_start_matches('#')
            .to_ascii_lowercase()
            .as_str()
        {
            "off" | "none" | "default" | "false" | "0" => Ok(Self::Off),
            "horizontal" | "horiz" | "x" | "mirror_x" | "bilateral" | "1" => Ok(Self::Horizontal),
            "vertical" | "vert" | "y" | "mirror_y" | "horizon" | "horizon_reflect" | "2" => {
                Ok(Self::Vertical)
            }
            "quad" | "xy" | "four_way" | "quadrant" | "3" => Ok(Self::Quad),
            "polar" | "radial" | "octa" | "octagonal" | "mandala" | "4" => Ok(Self::Polar),
            other => Err(VideoError::InvalidConfig(format!(
                "unknown mirror_mode '{other}' (expected: off, horizontal, vertical, quad, polar)"
            ))),
        }
    }
}

/// Spatial and HDR scene transition morph style (`shader_params[19]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VisualTransitionMode {
    /// Automatically selects a musical morph style based on the scene pair.
    #[default]
    Auto = 0,
    /// 3D singularity iris portal with radial coordinate warp and glowing event-horizon rim.
    Portal = 1,
    /// Equal-power linear HDR radiance crossfade with early highlight bloom bleed.
    Crossfade = 2,
    /// Hyperbolic logarithmic spiral vortex twist and unwind.
    Vortex = 3,
    /// Expanding refractive acoustic shockwave ring with transient crest glow.
    Shockwave = 4,
    /// Spectral luminance and multi-octave FBM plasma phase-transition melt.
    LumaBurn = 5,
}

impl VisualTransitionMode {
    /// All scene transition morph modes in canonical ID order (`0..=5`).
    pub const ALL: [Self; 6] = [
        Self::Auto,
        Self::Portal,
        Self::Crossfade,
        Self::Vortex,
        Self::Shockwave,
        Self::LumaBurn,
    ];

    /// Numeric transition mode ID stored in `shader_params[19]`.
    #[must_use]
    pub const fn id(self) -> u32 {
        self as u32
    }

    /// Canonical `snake_case` identifier for `Tona` `#transition` tags.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Portal => "portal",
            Self::Crossfade => "crossfade",
            Self::Vortex => "vortex",
            Self::Shockwave => "shockwave",
            Self::LumaBurn => "luma_burn",
        }
    }

    /// Parses a transition mode tag or string name.
    ///
    /// # Errors
    /// Returns [`VideoError::InvalidConfig`] if `name` is not a recognized transition mode.
    pub fn from_name(name: &str) -> Result<Self, VideoError> {
        match name
            .trim()
            .trim_start_matches('#')
            .to_ascii_lowercase()
            .as_str()
        {
            "auto" | "default" | "0" => Ok(Self::Auto),
            "portal" | "iris" | "singularity" | "wormhole" | "1" => Ok(Self::Portal),
            "crossfade" | "dissolve" | "fade" | "blend" | "smooth" | "2" => Ok(Self::Crossfade),
            "vortex" | "spiral" | "swirl" | "twist" | "3" => Ok(Self::Vortex),
            "shockwave" | "ripple" | "wave" | "ring" | "4" => Ok(Self::Shockwave),
            "luma_burn" | "luma" | "burn" | "melt" | "aurora_melt" | "plasma_melt" | "5" => {
                Ok(Self::LumaBurn)
            }
            other => Err(VideoError::InvalidConfig(format!(
                "unknown transition_mode '{other}' (expected: auto, portal, crossfade, vortex, shockwave, luma_burn)"
            ))),
        }
    }
}

/// Configuration for [`crate::pipeline::GpuVideoRenderer`] and video container exporters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoRenderConfig {
    /// Frame width in pixels (must be an even integer >= 2).
    pub width: u32,
    /// Frame height in pixels (must be an even integer >= 2).
    pub height: u32,
    /// Target frame rate in frames per second (e.g. `60.0`, `30.0`, `24.0`).
    pub fps: f32,
    /// Active shader visualization preset.
    pub preset: VideoPreset,
}

impl Default for VideoRenderConfig {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            fps: 60.0,
            preset: VideoPreset::CyberpunkSpectrum,
        }
    }
}

impl VideoRenderConfig {
    /// Validates that dimensions are non-zero even numbers (required by `YUV420p`) and `fps > 0`.
    ///
    /// # Errors
    ///
    /// Returns [`VideoError::InvalidConfig`] if validation fails.
    pub fn validate(&self) -> Result<(), VideoError> {
        if self.width < 2 || self.height < 2 {
            return Err(VideoError::InvalidConfig(format!(
                "video dimensions {}x{} must be at least 2x2",
                self.width, self.height
            )));
        }
        if !self.width.is_multiple_of(2) || !self.height.is_multiple_of(2) {
            return Err(VideoError::InvalidConfig(format!(
                "video dimensions {}x{} must be even multiples of 2 for YUV420p encoding",
                self.width, self.height
            )));
        }
        if !self.fps.is_finite() || self.fps <= 0.0 || self.fps > 1000.0 {
            return Err(VideoError::InvalidConfig(format!(
                "video frame rate {} fps must be in (0.0, 1000.0]",
                self.fps
            )));
        }
        Ok(())
    }

    /// Parses a `"WIDTHxHEIGHT"` resolution string (such as `"1920x1080"` or `"320x180"`).
    ///
    /// # Errors
    ///
    /// Returns [`VideoError::InvalidConfig`] if the format is invalid.
    pub fn parse_resolution(spec: &str) -> Result<(u32, u32), VideoError> {
        let Some((w_str, h_str)) = spec.trim().split_once(['x', 'X']) else {
            return Err(VideoError::InvalidConfig(format!(
                "invalid resolution '{spec}' (expected WIDTHxHEIGHT, e.g. 1280x720)"
            )));
        };
        let width = w_str.parse::<u32>().map_err(|e| {
            VideoError::InvalidConfig(format!("invalid width '{w_str}' in '{spec}': {e}"))
        })?;
        let height = h_str.parse::<u32>().map_err(|e| {
            VideoError::InvalidConfig(format!("invalid height '{h_str}' in '{spec}': {e}"))
        })?;
        Ok((width, height))
    }
}

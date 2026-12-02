//! CLI mode definitions, argument parsing, and `AccessKit` tree dumping for `vut_showcase`.

use std::path::{Path, PathBuf};

use bevy::{a11y::AccessibilityNode, prelude::*};

use super::perf_videos::{PERF_VIDEO_FPS, PERF_VIDEO_FRAMES};

pub const VIDEO_FPS: u32 = 30;
pub const VIDEO_TOTAL_FRAMES: u32 = 150;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShowcaseMode {
    Gallery,
    Overlay2d,
    Overlay3d,
    Docking,
    MobilePortrait,
    MobileLandscape,
    MobileNative,
    MobileHybrid,
    GameHud,
    Markdown,
    Navigator,
    Contours,
    Svg,
    VideoKeyboard,
    VideoTouch3d,
    VideoAnimations,
    VideoDocking,
    VideoHud,
    VideoSpatial3d,
    VideoVectors,
    VideoNavigation,
    VideoResponsive,
}

impl ShowcaseMode {
    pub fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "gallery" => Ok(Self::Gallery),
            "overlay-2d" => Ok(Self::Overlay2d),
            "overlay-3d" => Ok(Self::Overlay3d),
            "docking" => Ok(Self::Docking),
            "mobile-portrait" => Ok(Self::MobilePortrait),
            "mobile-landscape" => Ok(Self::MobileLandscape),
            "mobile-native" => Ok(Self::MobileNative),
            "mobile-hybrid" => Ok(Self::MobileHybrid),
            "game-hud" => Ok(Self::GameHud),
            "markdown" => Ok(Self::Markdown),
            "navigator" => Ok(Self::Navigator),
            "contours" => Ok(Self::Contours),
            "svg" => Ok(Self::Svg),
            "video-keyboard" => Ok(Self::VideoKeyboard),
            "video-touch-3d" => Ok(Self::VideoTouch3d),
            "video-animations" => Ok(Self::VideoAnimations),
            "video-docking" => Ok(Self::VideoDocking),
            "video-hud" => Ok(Self::VideoHud),
            "video-spatial-3d" => Ok(Self::VideoSpatial3d),
            "video-vectors" => Ok(Self::VideoVectors),
            "video-navigation" => Ok(Self::VideoNavigation),
            "video-responsive" => Ok(Self::VideoResponsive),
            other => Err(format!("unknown --mode '{other}'")),
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Gallery => "gallery",
            Self::Overlay2d => "overlay-2d",
            Self::Overlay3d => "overlay-3d",
            Self::Docking => "docking",
            Self::MobilePortrait => "mobile-portrait",
            Self::MobileLandscape => "mobile-landscape",
            Self::MobileNative => "mobile-native",
            Self::MobileHybrid => "mobile-hybrid",
            Self::GameHud => "game-hud",
            Self::Markdown => "markdown",
            Self::Navigator => "navigator",
            Self::Contours => "contours",
            Self::Svg => "svg",
            Self::VideoKeyboard => "video-keyboard",
            Self::VideoTouch3d => "video-touch-3d",
            Self::VideoAnimations => "video-animations",
            Self::VideoDocking => "video-docking",
            Self::VideoHud => "video-hud",
            Self::VideoSpatial3d => "video-spatial-3d",
            Self::VideoVectors => "video-vectors",
            Self::VideoNavigation => "video-navigation",
            Self::VideoResponsive => "video-responsive",
        }
    }

    pub const fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Gallery
            | Self::MobileHybrid
            | Self::Markdown
            | Self::Navigator
            | Self::Contours
            | Self::Svg
            | Self::VideoVectors
            | Self::VideoNavigation
            | Self::VideoResponsive => (1440, 900),
            Self::Overlay2d
            | Self::Overlay3d
            | Self::Docking
            | Self::GameHud
            | Self::VideoKeyboard
            | Self::VideoTouch3d
            | Self::VideoAnimations
            | Self::VideoDocking
            | Self::VideoHud
            | Self::VideoSpatial3d => (1280, 720),
            Self::MobilePortrait | Self::MobileNative => (390, 844),
            Self::MobileLandscape => (844, 390),
        }
    }

    /// Native `HiDPI` device pixel ratio (`2.0` Retina on mobile, responsive, & game UI modes).
    pub const fn default_scale_factor(self) -> f32 {
        match self {
            Self::Gallery
            | Self::MobilePortrait
            | Self::MobileLandscape
            | Self::MobileNative
            | Self::MobileHybrid
            | Self::GameHud
            | Self::Overlay3d
            | Self::Markdown
            | Self::Contours
            | Self::Navigator
            | Self::Svg
            | Self::VideoHud
            | Self::VideoNavigation
            | Self::VideoResponsive => 2.0,
            _ => 1.0,
        }
    }

    pub const fn uses_3d(self) -> bool {
        matches!(
            self,
            Self::Overlay3d
                | Self::Docking
                | Self::GameHud
                | Self::Contours
                | Self::VideoTouch3d
                | Self::VideoDocking
                | Self::VideoHud
                | Self::VideoSpatial3d
        )
    }

    pub const fn fps(self) -> u32 {
        match self {
            Self::VideoKeyboard
            | Self::VideoTouch3d
            | Self::VideoAnimations
            | Self::VideoDocking
            | Self::VideoHud
            | Self::VideoSpatial3d
            | Self::VideoVectors
            | Self::VideoNavigation
            | Self::VideoResponsive => PERF_VIDEO_FPS,
            _ => VIDEO_FPS,
        }
    }

    pub const fn video_total_frames(self) -> u32 {
        match self {
            Self::VideoAnimations
            | Self::VideoDocking
            | Self::VideoHud
            | Self::VideoSpatial3d
            | Self::VideoNavigation
            | Self::VideoResponsive => PERF_VIDEO_FRAMES,
            Self::VideoVectors => 300,
            Self::VideoKeyboard | Self::VideoTouch3d => 240,
            _ => VIDEO_TOTAL_FRAMES,
        }
    }
}

pub struct CliArgs {
    pub mode: ShowcaseMode,
    pub out_dir: PathBuf,
    pub verify_golden: Option<PathBuf>,
    pub min_ssim: f64,
    pub max_delta: u8,
    pub bench_frames: Option<u32>,
    pub no_ui: bool,
}

pub fn parse_cli() -> Result<CliArgs, String> {
    let mut mode = ShowcaseMode::Gallery;
    let mut out_dir = PathBuf::from("vut_captures");
    let mut verify_golden = None;
    let mut min_ssim = 0.985_f64;
    let mut max_delta = 24_u8;
    let mut bench_frames = None;
    let mut no_ui = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--mode" => {
                let val = args.next().ok_or("--mode requires a value")?;
                mode = ShowcaseMode::from_str(&val)?;
            }
            "--out-dir" => {
                let val = args.next().ok_or("--out-dir requires a value")?;
                out_dir = PathBuf::from(val);
            }
            "--verify-golden" => {
                let val = args.next().ok_or("--verify-golden requires a directory")?;
                verify_golden = Some(PathBuf::from(val));
            }
            "--min-ssim" => {
                let val = args.next().ok_or("--min-ssim requires a value")?;
                min_ssim = val
                    .parse::<f64>()
                    .map_err(|e| format!("invalid --min-ssim '{val}': {e}"))?;
            }
            "--max-delta" => {
                let val = args.next().ok_or("--max-delta requires a value")?;
                max_delta = val
                    .parse::<u8>()
                    .map_err(|e| format!("invalid --max-delta '{val}': {e}"))?;
            }
            "--bench-frames" => {
                let val = args.next().ok_or("--bench-frames requires a value")?;
                let parsed = val
                    .parse::<u32>()
                    .map_err(|e| format!("invalid --bench-frames '{val}': {e}"))?;
                bench_frames = Some(parsed.max(1));
            }
            "--no-ui" => {
                no_ui = true;
            }
            other => return Err(format!("unknown argument '{other}'")),
        }
    }
    Ok(CliArgs {
        mode,
        out_dir,
        verify_golden,
        min_ssim,
        max_delta,
        bench_frames,
        no_ui,
    })
}

pub fn dump_a11y_tree(path: &Path, q: &Query<(Entity, &AccessibilityNode)>) -> Result<(), String> {
    let mut lines = Vec::new();
    lines.push(String::from("# VUT v2 Live AccessKit Tree Dump"));
    for (ent, acc) in q {
        let node = &acc.0;
        lines.push(format!(
            "entity={:?} role={:?} label={:?} value={:?} numeric={:?} toggled={:?} selected={:?} expanded={:?} live={:?}",
            ent,
            node.role(),
            node.label(),
            node.value(),
            node.numeric_value(),
            node.toggled(),
            node.is_selected(),
            node.is_expanded(),
            node.live()
        ));
    }
    lines.sort();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create a11y dump dir {}: {err}", parent.display()))?;
    }
    std::fs::write(path, lines.join("\n"))
        .map_err(|err| format!("failed to write a11y dump {}: {err}", path.display()))
}

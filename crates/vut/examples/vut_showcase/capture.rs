//! Headless GPU screenshot and H.264 video capture helpers for `vut_showcase`.

use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::Mutex,
};

use bevy::{
    prelude::*,
    render::{
        gpu_readback::{Readback, ReadbackComplete},
        render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages},
        renderer::RenderDevice,
    },
};

const FFMPEG_SYSTEM_PATH: &str = "/usr/bin/ffmpeg";
const FFMPEG_FALLBACK_NAME: &str = "ffmpeg";
const RGBA8_BPP: usize = 4;

fn resolve_ffmpeg() -> &'static str {
    if Path::new(FFMPEG_SYSTEM_PATH).is_file() {
        FFMPEG_SYSTEM_PATH
    } else {
        FFMPEG_FALLBACK_NAME
    }
}

/// Unpacks 256-byte row-aligned GPU RGBA8 readback into tightly packed rows.
pub fn unpack_rgba_rows<'a>(
    raw: &'a [u8],
    width: u32,
    height: u32,
    scratch: &'a mut Vec<u8>,
) -> Result<&'a [u8], String> {
    let w = width as usize;
    let h = height as usize;
    let row_bytes = w * RGBA8_BPP;
    let tight_len = row_bytes * h;
    let aligned_row = RenderDevice::align_copy_bytes_per_row(row_bytes);
    let aligned_len = aligned_row * h;

    if raw.len() == tight_len && aligned_row == row_bytes {
        return Ok(raw);
    }
    if raw.len() < aligned_len {
        return Err(format!(
            "readback len {} < expected {} ({width}x{height}, aligned_row={aligned_row})",
            raw.len(),
            aligned_len
        ));
    }
    scratch.clear();
    scratch.reserve(tight_len);
    for row in 0..h {
        let start = row * aligned_row;
        scratch.extend_from_slice(&raw[start..start + row_bytes]);
    }
    Ok(scratch.as_slice())
}

/// Saves a tightly packed RGBA8 buffer as a crisp PNG via `ffmpeg`.
pub fn save_rgba_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("create_dir_all failed: {e}"))?;
    }
    let size_arg = format!("{width}x{height}");
    let mut child = Command::new(resolve_ffmpeg())
        .args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-s",
            &size_arg,
            "-i",
            "-",
            "-frames:v",
            "1",
        ])
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("ffmpeg png spawn failed: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(rgba)
            .map_err(|e| format!("ffmpeg png write failed: {e}"))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("ffmpeg png wait failed: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "ffmpeg png failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(())
}

/// Streaming H.264 MP4 encoder fed directly from GPU `Readback::texture` callbacks.
#[derive(Debug)]
pub struct Mp4Pipe {
    stdin: Option<ChildStdin>,
    child: Option<Child>,
    pub frames: u32,
}

impl Mp4Pipe {
    pub fn spawn(path: &Path, width: u32, height: u32, fps: u32) -> Result<Self, String> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| format!("create_dir_all failed: {e}"))?;
        }
        let size_arg = format!("{width}x{height}");
        let fps_arg = fps.to_string();
        let mut child = Command::new(resolve_ffmpeg())
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "-s",
                &size_arg,
                "-r",
                &fps_arg,
                "-i",
                "-",
                "-c:v",
                "libx264",
                "-preset",
                "fast",
                "-tune",
                "animation",
                "-crf",
                "14",
                "-threads",
                "4",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
            ])
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("ffmpeg mp4 spawn failed: {e}"))?;
        let stdin = child.stdin.take();
        Ok(Self {
            stdin,
            child: Some(child),
            frames: 0,
        })
    }

    pub fn write_frame(&mut self, rgba: &[u8]) -> Result<(), String> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(String::from("mp4 stdin closed"));
        };
        stdin
            .write_all(rgba)
            .map_err(|e| format!("mp4 write failed: {e}"))?;
        self.frames += 1;
        Ok(())
    }

    pub fn finish(&mut self) -> Result<u32, String> {
        if let Some(mut stdin) = self.stdin.take() {
            if let Err(err) = stdin.flush() {
                eprintln!("mp4 stdin flush warning: {err}");
            }
            drop(stdin);
        }
        if let Some(child) = self.child.take() {
            let out = child
                .wait_with_output()
                .map_err(|e| format!("ffmpeg mp4 wait failed: {e}"))?;
            if !out.status.success() {
                return Err(format!(
                    "ffmpeg mp4 failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                ));
            }
        }
        Ok(self.frames)
    }
}

/// Creates a Vulkan-ready offscreen `Rgba8UnormSrgb` render target image.
pub fn create_offscreen_target(
    images: &mut Assets<Image>,
    width: u32,
    height: u32,
) -> Handle<Image> {
    let mut img = Image::new_fill(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[10, 12, 18, 255],
        TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    img.texture_descriptor.usage =
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC | TextureUsages::TEXTURE_BINDING;
    images.add(img)
}

/// Shared offscreen render-target resource.
#[derive(Resource, Debug)]
pub struct OffscreenTarget {
    pub image: Handle<Image>,
    pub width: u32,
    pub height: u32,
}

/// One pending screenshot request captured on the next GPU readback tick.
#[derive(Debug, Clone)]
pub struct PendingPng {
    pub path: PathBuf,
}

/// Capture state coordinating single PNG snapshots and streaming MP4 encoding.
#[derive(Resource, Debug)]
pub struct CaptureController {
    pub pending_png: Option<PendingPng>,
    pub saved_pngs: u32,
    pub total_readbacks: u32,
    pub mp4: Mutex<Option<Mp4Pipe>>,
    pub keyframe_dir: Option<PathBuf>,
    pub keyframe_indices: Vec<u32>,
    pub video_frames_written: u32,
    pub readback_spawned: bool,
    pub readback_entity: Option<Entity>,
    pub last_error: Option<String>,
    pub scratch: Mutex<Vec<u8>>,
}

impl Default for CaptureController {
    fn default() -> Self {
        Self {
            pending_png: None,
            saved_pngs: 0,
            total_readbacks: 0,
            mp4: Mutex::new(None),
            keyframe_dir: None,
            keyframe_indices: Vec::new(),
            video_frames_written: 0,
            readback_spawned: false,
            readback_entity: None,
            last_error: None,
            scratch: Mutex::new(Vec::new()),
        }
    }
}

/// Spawns continuous `Readback::texture` observer once the offscreen target exists.
pub fn ensure_readback_attached(
    mut commands: Commands,
    target: Option<Res<OffscreenTarget>>,
    mut ctrl: ResMut<CaptureController>,
) {
    if ctrl.readback_spawned {
        return;
    }
    let Some(t) = target else {
        return;
    };
    let ent = commands.spawn(Readback::texture(t.image.clone())).id();
    ctrl.readback_entity = Some(ent);
    ctrl.readback_spawned = true;
}

/// Handles every completed GPU texture readback frame.
pub fn on_readback_complete(
    trigger: On<ReadbackComplete>,
    target: Res<OffscreenTarget>,
    mut ctrl: ResMut<CaptureController>,
) {
    ctrl.total_readbacks = ctrl.total_readbacks.saturating_add(1);
    let raw = &trigger.event().data;
    let unpack_res: Result<Vec<u8>, String> = {
        let Ok(mut scratch) = ctrl.scratch.lock() else {
            return;
        };
        unpack_rgba_rows(raw, target.width, target.height, &mut scratch).map(<[u8]>::to_vec)
    };
    let packed_vec = match unpack_res {
        Ok(v) => v,
        Err(err) => {
            ctrl.last_error = Some(err);
            return;
        }
    };

    if let Some(req) = ctrl.pending_png.take() {
        match save_rgba_png(&req.path, target.width, target.height, &packed_vec) {
            Ok(()) => {
                ctrl.saved_pngs += 1;
            }
            Err(err) => {
                ctrl.last_error = Some(err);
            }
        }
    }

    let mp4_res: Option<Result<(), String>> = {
        let Ok(mut guard) = ctrl.mp4.lock() else {
            return;
        };
        guard.as_mut().map(|pipe| pipe.write_frame(&packed_vec))
    };
    let mut wrote_video = false;
    match mp4_res {
        Some(Ok(())) => wrote_video = true,
        Some(Err(err)) => ctrl.last_error = Some(err),
        None => {}
    }
    if wrote_video {
        let idx = ctrl.video_frames_written;
        ctrl.video_frames_written += 1;
        if let Some(ref dir) = ctrl.keyframe_dir
            && ctrl.keyframe_indices.contains(&idx)
        {
            let kf_path = dir.join(format!("frame_{idx:03}.png"));
            if let Err(err) = save_rgba_png(&kf_path, target.width, target.height, &packed_vec) {
                ctrl.last_error = Some(err);
            }
        }
    }
}

fn load_png_rgba8(path: &Path) -> Result<(u32, u32, Vec<u8>), String> {
    let bytes =
        std::fs::read(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let img = Image::from_buffer(
        &bytes,
        bevy::image::ImageType::Extension("png"),
        bevy::image::CompressedImageFormats::NONE,
        true,
        bevy::image::ImageSampler::Default,
        bevy::asset::RenderAssetUsages::MAIN_WORLD,
    )
    .map_err(|e| format!("failed to decode PNG {}: {e}", path.display()))?;
    let rgba = img
        .convert(TextureFormat::Rgba8UnormSrgb)
        .ok_or_else(|| format!("failed to convert {} to RGBA8", path.display()))?;
    let w = rgba.width();
    let h = rgba.height();
    let data = rgba
        .data
        .ok_or_else(|| format!("PNG {} had no pixel buffer", path.display()))?;
    Ok((w, h, data))
}

/// Compares all matching PNG captures in `out_dir` against `golden_dir` using 8x8 luminance SSIM.
pub fn verify_golden_dir(
    out_dir: &Path,
    golden_dir: &Path,
    min_ssim: f64,
    max_delta: u8,
) -> Result<(), String> {
    let entries = std::fs::read_dir(golden_dir)
        .map_err(|e| format!("failed to read golden dir {}: {e}", golden_dir.display()))?;
    let mut checked = 0usize;
    let mut failures = Vec::new();
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|e| format!("failed to read entry in {}: {e}", golden_dir.display()))?
            .path();
        if path.extension().and_then(|s| s.to_str()) == Some("png") {
            paths.push(path);
        }
    }
    paths.sort();

    for golden_path in paths {
        let Some(name) = golden_path.file_name() else {
            continue;
        };
        let actual_path = out_dir.join(name);
        if !actual_path.exists() {
            continue;
        }
        let (gw, gh, g_raw) = load_png_rgba8(&golden_path)?;
        let (aw, ah, a_raw) = load_png_rgba8(&actual_path)?;
        if (gw, gh) != (aw, ah) {
            failures.push(format!(
                "{}: dimension mismatch ({aw}x{ah}) vs ({gw}x{gh})",
                name.to_string_lossy()
            ));
            continue;
        }
        let Some(res) = vut_core::compute_rgba_ssim(gw as usize, gh as usize, &g_raw, &a_raw)
        else {
            failures.push(format!(
                "{}: SSIM computation failed",
                name.to_string_lossy()
            ));
            continue;
        };
        println!(
            "[SSIM] {}: ssim={:.5} rmse={:.3} max_delta={} blocks={}",
            name.to_string_lossy(),
            res.ssim,
            res.rmse,
            res.max_channel_delta,
            res.block_count
        );
        checked += 1;
        if !res.passes(min_ssim, max_delta) {
            failures.push(format!(
                "{}: ssim={:.5} (< {:.3}) or max_delta={} (> {})",
                name.to_string_lossy(),
                res.ssim,
                min_ssim,
                res.max_channel_delta,
                max_delta
            ));
        }
    }
    if checked == 0 {
        return Err(format!(
            "no matching PNG pairs found between {} and {}",
            out_dir.display(),
            golden_dir.display()
        ));
    }
    if !failures.is_empty() {
        return Err(format!("SSIM regression(s):\n  {}", failures.join("\n  ")));
    }
    println!("[SSIM] PASS: {checked} PNG capture(s) within tolerance.");
    Ok(())
}

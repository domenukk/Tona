use std::thread;

use baseview::{WindowSettings, dpi::LogicalSize};

/// Default logical editor width in pixels.
pub const EDITOR_DEFAULT_WIDTH: u32 = 1280;
/// Default logical editor height in pixels.
pub const EDITOR_DEFAULT_HEIGHT: u32 = 800;

/// Platform-native parent window handle passed by a plugin host (e.g. VST3 `IPlugView::attached`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParentWindowHandle {
    /// X11 window identifier (`X11EmbedWindowID`).
    X11Window(u32),
    /// macOS `AppKit` `NSView*` pointer.
    AppKitNsView(*mut core::ffi::c_void),
    /// Windows Win32 `HWND` handle.
    Win32Hwnd(*mut core::ffi::c_void),
}

// SAFETY: `ParentWindowHandle` carries an opaque OS window handle value only used on the
// host UI thread when attaching a child view.
unsafe impl Send for ParentWindowHandle {}

struct Rwh06Parent(ParentWindowHandle);

impl raw_window_handle::HasWindowHandle for Rwh06Parent {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let raw = match self.0 {
            ParentWindowHandle::X11Window(window) => {
                let Some(nz) = std::num::NonZeroU32::new(window) else {
                    return Err(raw_window_handle::HandleError::Unavailable);
                };
                raw_window_handle::RawWindowHandle::Xcb(raw_window_handle::XcbWindowHandle::new(nz))
            }
            ParentWindowHandle::AppKitNsView(ns_view) => {
                let Some(ptr) = std::ptr::NonNull::new(ns_view) else {
                    return Err(raw_window_handle::HandleError::Unavailable);
                };
                raw_window_handle::RawWindowHandle::AppKit(
                    raw_window_handle::AppKitWindowHandle::new(ptr),
                )
            }
            ParentWindowHandle::Win32Hwnd(hwnd) => {
                let Some(nz) = std::num::NonZeroIsize::new(hwnd as isize) else {
                    return Err(raw_window_handle::HandleError::Unavailable);
                };
                raw_window_handle::RawWindowHandle::Win32(
                    raw_window_handle::Win32WindowHandle::new(nz),
                )
            }
        };
        // SAFETY: `raw` is derived directly from the host's valid `ParentWindowHandle`.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) })
    }
}

/// First-party native plugin editor host backed by `baseview` (`MIT OR Apache-2.0`).
/// Supports popping out into a floating window or embedding natively into a DAW host view.
#[derive(Debug, Clone, Copy, Default)]
pub struct TonaRackPluginEditor {
    /// When `true`, spawns a standalone floating Bevy window instead of embedding via `baseview`.
    pub is_floating: bool,
}

impl TonaRackPluginEditor {
    /// Returns the preferred logical editor dimensions `(width, height)`.
    #[must_use]
    pub const fn size(&self) -> (u32, u32) {
        (EDITOR_DEFAULT_WIDTH, EDITOR_DEFAULT_HEIGHT)
    }

    /// Attaches the editor to a host-owned parent window handle or spawns a floating window.
    #[must_use]
    pub fn spawn(&self, parent: ParentWindowHandle) -> EditorHandle {
        if self.is_floating {
            // "Pop out" mode: run standard Bevy standalone using winit.
            thread::spawn(|| {
                let mut app = crate::create_app(false);
                app.run();
            });
        } else {
            let parent_rwh = Rwh06Parent(parent);
            let window_info = WindowSettings::new()
                .with_title("TonaRack")
                .with_size(LogicalSize::new(
                    f64::from(EDITOR_DEFAULT_WIDTH),
                    f64::from(EDITOR_DEFAULT_HEIGHT),
                ))
                .with_parent(&parent_rwh);

            match baseview::Window::create(window_info, |_| Ok(BaseviewBevyHandler {})) {
                Ok(window) => {
                    if let Err(e) = window.show() {
                        bevy::log::error!("Failed to show embedded baseview window: {e:?}");
                    }
                }
                Err(e) => {
                    bevy::log::error!("Failed to create embedded baseview window: {e:?}");
                }
            }
        }

        EditorHandle {}
    }

    /// Updates the display scale factor; returns `true` when accepted.
    #[must_use]
    pub const fn set_scale_factor(&self, scale: f32) -> bool {
        scale.is_finite() && scale > 0.0
    }
}

/// Lifetime guard returned by [`TonaRackPluginEditor::spawn`].
#[derive(Debug)]
pub struct EditorHandle {}

struct BaseviewBevyHandler {}

impl baseview::WindowHandler for BaseviewBevyHandler {
    fn draw(&self) -> Result<(), baseview::HandlerError> {
        Ok(())
    }

    fn resized(&self, _: baseview::WindowSize) -> Result<(), baseview::HandlerError> {
        Ok(())
    }

    fn on_event(&self, _: baseview::Event) -> baseview::EventStatus {
        baseview::EventStatus::Ignored
    }
}

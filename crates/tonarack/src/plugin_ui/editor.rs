use std::{sync::Arc, thread};

use baseview::{WindowSettings, dpi::LogicalSize};
use nih_plug::prelude::*;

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

/// A simple implementation of the `NIH_plug` Editor trait.
/// Supports popping out into a floating window, or embedding natively.
#[derive(Debug)]
pub struct TonaRackPluginEditor {
    pub is_floating: bool,
}

impl Editor for TonaRackPluginEditor {
    fn spawn(
        &self,
        parent: ParentWindowHandle,
        _: Arc<dyn GuiContext>,
    ) -> Box<dyn std::any::Any + Send> {
        let is_floating = self.is_floating;

        if is_floating {
            // "Pop out" mode: Run standard Bevy directly on a background thread.
            // Note: Since be run entirely standalone using winit, it bypasses parent window limitations.
            thread::spawn(|| {
                let mut app = crate::create_app(false); // UI enabled
                app.run();
            });
        } else {
            // Embedded mode: Spin up baseview on the parent window.
            let parent_rwh = Rwh06Parent(parent);
            let window_info = WindowSettings::new()
                .with_title("Tona")
                .with_size(LogicalSize::new(1280.0, 800.0))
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

        Box::new(EditorHandle {})
    }

    fn size(&self) -> (u32, u32) {
        (1280, 800)
    }

    fn set_scale_factor(&self, _: f32) -> bool {
        true
    }

    fn param_value_changed(&self, _: &str, _: f32) {}
    fn param_modulation_changed(&self, _: &str, _: f32) {}
    fn param_values_changed(&self) {}
}

#[derive(Debug)]
pub struct EditorHandle {}

struct BaseviewBevyHandler {}

impl baseview::WindowHandler for BaseviewBevyHandler {
    fn draw(&self) -> Result<(), baseview::HandlerError> {
        // Manually step the Bevy App here if we bound it!
        Ok(())
    }

    fn resized(&self, _: baseview::WindowSize) -> Result<(), baseview::HandlerError> {
        Ok(())
    }

    fn on_event(&self, _: baseview::Event) -> baseview::EventStatus {
        // Translate baseview::Event to Bevy Input events
        baseview::EventStatus::Ignored
    }
}

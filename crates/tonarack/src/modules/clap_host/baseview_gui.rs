use std::sync::mpsc;

use baseview::{Window, WindowHandler, WindowSettings, dpi::LogicalSize};
use raw_window_handle::HasWindowHandle;

struct PluginWindowHandler;

impl WindowHandler for PluginWindowHandler {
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

struct SendableHandle(raw_window_handle::RawWindowHandle);
// SAFETY: `SendableHandle` wraps a `RawWindowHandle` which is a plain data type
// (integer handle or pointer). It is only sent once from the baseview thread to
// the receiver and is not accessed concurrently.
unsafe impl Send for SendableHandle {}

/// # Panics
///
/// Panics if the window handle cannot be obtained from the baseview thread.
pub fn spawn_baseview_window() -> raw_window_handle::RawWindowHandle {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let options = WindowSettings::new()
            .with_title("Tona Plugin Editor")
            .with_size(LogicalSize::new(800.0, 600.0));
        match Window::create(options, move |window| {
            match window.window_handle() {
                Ok(wh) => {
                    if let Err(e) = tx.send(SendableHandle(wh.as_raw())) {
                        bevy::log::error!("Failed to send window handle: {e:?}");
                    }
                }
                Err(err) => {
                    bevy::log::error!("Failed to obtain baseview window handle: {err:?}");
                }
            }
            Ok(PluginWindowHandler)
        }) {
            Ok(window) => {
                if let Err(e) = window.run_until_closed() {
                    bevy::log::error!("baseview window loop exited with error: {e:?}");
                }
            }
            Err(e) => {
                bevy::log::error!("Failed to create baseview window: {e:?}");
            }
        }
    });
    match rx.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(handle) => handle.0,
        Err(e) => {
            bevy::log::error!(
                "Failed to receive window handle from baseview thread within 5s: {e:?}"
            );
            debug_assert!(false, "Timed out waiting for baseview window handle");
            panic!("Failed to receive window handle from baseview thread: {e:?}");
        }
    }
}

#[cfg(feature = "std")]
use std::sync::Arc;

#[cfg(feature = "std")]
use rhai::{AST, Dynamic, Engine, Scope};

/// Extensible Controller API for hardware surfaces (e.g. MCU, Push, Launchpad)
/// Replaces hardcoded logic with a scriptable Rhai environment.
#[cfg(feature = "std")]
pub struct ControllerEngine {
    engine: Engine,
    scope: Scope<'static>,
    ast: AST,
    // Provide a way to queue outbound actions (two-way display syncing)
    pub outbound_messages: rtrb::Consumer<HardwareEvent>,
}

#[cfg(feature = "std")]
impl std::fmt::Debug for ControllerEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControllerEngine")
            .field("outbound_messages", &self.outbound_messages)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub enum HardwareEvent {
    UpdateFader(usize, f32),
    UpdateDisplay(usize, String),
    UpdateGridColor {
        row: usize,
        col: usize,
        r: u8,
        g: u8,
        b: u8,
    },
}

#[cfg(feature = "std")]
impl ControllerEngine {
    /// Creates a new `ControllerEngine` from the given Rhai `script_content`.
    ///
    /// # Errors
    ///
    /// Returns an error if `script_content` fails to compile as a Rhai script.
    pub fn new(script_content: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let mut engine = Engine::new();
        let (producer, consumer) = rtrb::RingBuffer::new(1024);
        let outbound = Arc::new(std::sync::Mutex::new(producer));

        let out_clone = outbound.clone();
        engine.register_fn(
            "set_fader",
            move |channel: i64, value: rhai::FLOAT| match out_clone.lock() {
                Ok(mut prod) => {
                    if let Err(e) =
                        prod.push(HardwareEvent::UpdateFader(channel as usize, value as f32))
                    {
                        #[cfg(feature = "std")]
                        crate::logging::error!("ControllerEngine outbound queue full: {e:?}");
                    }
                }
                Err(e) => {
                    #[cfg(feature = "std")]
                    crate::logging::error!("ControllerEngine outbound mutex poisoned: {e:?}");
                }
            },
        );

        let out_clone = outbound.clone();
        engine.register_fn(
            "set_display_text",
            move |channel: i64, text: &str| match out_clone.lock() {
                Ok(mut prod) => {
                    if let Err(e) = prod.push(HardwareEvent::UpdateDisplay(
                        channel as usize,
                        text.to_string(),
                    )) {
                        #[cfg(feature = "std")]
                        crate::logging::error!("ControllerEngine outbound queue full: {e:?}");
                    }
                }
                Err(e) => {
                    #[cfg(feature = "std")]
                    crate::logging::error!("ControllerEngine outbound mutex poisoned: {e:?}");
                }
            },
        );

        let out_clone = outbound;
        engine.register_fn(
            "set_grid_color",
            move |row: i64, col: i64, r: i64, g: i64, b: i64| match out_clone.lock() {
                Ok(mut prod) => {
                    if let Err(e) = prod.push(HardwareEvent::UpdateGridColor {
                        row: row as usize,
                        col: col as usize,
                        r: r as u8,
                        g: g as u8,
                        b: b as u8,
                    }) {
                        #[cfg(feature = "std")]
                        crate::logging::error!("ControllerEngine outbound queue full: {e:?}");
                    }
                }
                Err(e) => {
                    #[cfg(feature = "std")]
                    crate::logging::error!("ControllerEngine outbound mutex poisoned: {e:?}");
                }
            },
        );

        let scope = Scope::new();
        let ast = engine.compile(script_content)?;

        Ok(Self {
            engine,
            scope,
            ast,
            outbound_messages: consumer,
        })
    }

    /// Feeds incoming raw MIDI from the hardware into the script
    pub fn handle_midi(&mut self, msg: &[u8]) {
        let arr: rhai::Array = msg.iter().map(|&b| Dynamic::from(i64::from(b))).collect();
        // Invoke the 'on_midi' function defined in the user script
        if let Err(e) = self
            .engine
            .call_fn::<()>(&mut self.scope, &self.ast, "on_midi", (arr,))
        {
            #[cfg(feature = "std")]
            crate::logging::error!("Rhai handle_midi error: {e:?}");
        }
    }

    /// Two-way sync: Push a track color or parameter value update to the script
    /// so it can translate it into specific `SysEx` or MIDI for the display.
    pub fn sync_track_state(
        &mut self,
        track_idx: i64,
        name: &str,
        color_hex: &str,
        param_val: f32,
    ) {
        if let Err(e) = self.engine.call_fn::<()>(
            &mut self.scope,
            &self.ast,
            "on_sync_track",
            (
                track_idx,
                name.to_string(),
                color_hex.to_string(),
                param_val as rhai::FLOAT,
            ),
        ) {
            #[cfg(feature = "std")]
            crate::logging::error!("Rhai sync_track_state error: {e:?}");
        }
    }

    /// Dynamic grid layout support: Notify script that clip launcher view changed.
    pub fn update_grid_view(&mut self, offset_x: i64, offset_y: i64, width: i64, height: i64) {
        if let Err(e) = self.engine.call_fn::<()>(
            &mut self.scope,
            &self.ast,
            "on_grid_view_changed",
            (offset_x, offset_y, width, height),
        ) {
            #[cfg(feature = "std")]
            crate::logging::error!("Rhai update_grid_view error: {e:?}");
        }
    }
}

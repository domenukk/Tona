use alloc::vec::Vec;

use nusb::{
    Endpoint, Interface, MaybeFuture,
    transfer::{Buffer, In, Interrupt, Out, TransferError},
};

/// USB HID DJ media deck vendor identifier (`0x08E4`).
const USB_DJ_DECK_VENDOR_ID: u16 = 0x08E4;
/// HID interrupt read endpoint.
const HID_READ_ENDPOINT: u8 = 0x81;
/// HID interrupt write endpoint.
const HID_WRITE_ENDPOINT: u8 = 0x01;
/// Maximum HID report size.
const HID_REPORT_SIZE: usize = 64;
/// Read timeout in milliseconds.
const READ_TIMEOUT_MS: u64 = 5;
/// Write timeout in milliseconds.
const WRITE_TIMEOUT_MS: u64 = 50;
/// Waveform chunk write timeout in milliseconds.
const WAVEFORM_WRITE_TIMEOUT_MS: u64 = 10;
/// Maximum waveform payload bytes per chunk.
const WAVEFORM_CHUNK_BYTES: usize = 60;
/// Maximum title length in bytes for display messages.
const MAX_TITLE_LEN: usize = 32;
/// Ring buffer capacity for inbound controller events.
const EVENT_RING_CAPACITY: usize = 1024;

// Inbound command IDs
const CMD_JOG_WHEEL: u8 = 0x01;
const CMD_BUTTON: u8 = 0x02;
const CMD_FADER: u8 = 0x03;
const CMD_TEMPO_SLIDER: u8 = 0x04;

// Outbound command IDs
const CMD_TRACK_TITLE: u8 = 0x12;
const CMD_WAVEFORM: u8 = 0x13;
const CMD_BPM_DISPLAY: u8 = 0x14;
const CMD_POSITION_DISPLAY: u8 = 0x15;

/// Pure-Rust USB HID DJ media deck transport backed by `nusb` (`Apache-2.0 OR MIT`).
pub struct CdjHidContext {
    _interface: Option<Interface>,
    write_endpoint: Option<Endpoint<Interrupt, Out>>,
    write_buffer: Option<Buffer>,
    event_consumer: Option<rtrb::Consumer<CdjEvent>>,
    poll_thread: Option<std::thread::JoinHandle<()>>,
    is_running: alloc::sync::Arc<core::sync::atomic::AtomicBool>,
}

impl core::fmt::Debug for CdjHidContext {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CdjHidContext")
            .field("handle_is_some", &self.write_endpoint.is_some())
            .finish_non_exhaustive()
    }
}

/// Events received from a USB HID DJ media deck.
#[derive(Debug, Clone, PartialEq)]
pub enum CdjEvent {
    /// Jog wheel rotation tick (positive = clockwise, negative = counter-clockwise).
    JogWheelTick(i16),
    /// Button press/release (`button_id`, pressed).
    Button(u8, bool),
    /// Channel fader position (0.0 = closed, 1.0 = fully open).
    FaderPosition(f32),
    /// Tempo slider position (-1.0 to +1.0 around center).
    TempoSlider(f32),
}

/// Parse a single HID report into a USB DJ deck event.
fn parse_hid_report(buf: &[u8], len: usize) -> Option<CdjEvent> {
    if len == 0 {
        return None;
    }
    let report = buf.get(..len)?;
    let cmd = report[0];
    match cmd {
        CMD_JOG_WHEEL if report.len() >= 3 => {
            let ticks = i16::from_be_bytes([report[1], report[2]]);
            Some(CdjEvent::JogWheelTick(ticks))
        }
        CMD_BUTTON if report.len() >= 3 => {
            let button_id = report[1];
            let pressed = report[2] > 0;
            Some(CdjEvent::Button(button_id, pressed))
        }
        CMD_FADER if report.len() >= 3 => {
            let raw = u16::from_be_bytes([report[1], report[2]]);
            let normalized = f32::from(raw) / f32::from(u16::MAX);
            Some(CdjEvent::FaderPosition(normalized))
        }
        CMD_TEMPO_SLIDER if report.len() >= 3 => {
            let raw = i16::from_be_bytes([report[1], report[2]]);
            let normalized = f32::from(raw) / f32::from(i16::MAX);
            Some(CdjEvent::TempoSlider(normalized.clamp(-1.0, 1.0)))
        }
        _ => None,
    }
}

/// Rounds the interrupt IN transfer length up to a multiple of the endpoint's max packet size,
/// as required by `nusb::transfer::Buffer`.
#[must_use]
const fn aligned_read_len(max_packet_size: usize) -> usize {
    let mps = if max_packet_size == 0 {
        1
    } else {
        max_packet_size
    };
    HID_REPORT_SIZE.div_ceil(mps) * mps
}

impl CdjHidContext {
    /// Opens the first connected USB HID DJ media deck and starts the poll thread.
    ///
    /// # Errors
    /// Returns an error if USB device enumeration fails.
    pub fn new() -> Result<Self, &'static str> {
        let devices = nusb::list_devices().wait().map_err(|err| {
            crate::logging::error!("Failed to enumerate USB devices: {err}");
            "Failed to create USB context"
        })?;

        let mut claimed_interface = None;
        let mut read_endpoint = None;
        let mut write_endpoint = None;

        for info in devices {
            if info.vendor_id() != USB_DJ_DECK_VENDOR_ID {
                continue;
            }
            let device = match info.open().wait() {
                Ok(dev) => dev,
                Err(err) => {
                    crate::logging::error!("Found USB DJ deck but failed to open it: {err}");
                    continue;
                }
            };
            if let Err(err) = device.set_configuration(1).wait() {
                crate::logging::error!("config: {err}");
            }
            let interface = match device.claim_interface(0).wait() {
                Ok(intf) => intf,
                Err(err) => {
                    crate::logging::error!("claim_interface: {err}");
                    continue;
                }
            };
            let in_ep = match interface.endpoint::<Interrupt, In>(HID_READ_ENDPOINT) {
                Ok(ep) => ep,
                Err(err) => {
                    crate::logging::error!("open HID IN endpoint: {err}");
                    continue;
                }
            };
            let out_ep = match interface.endpoint::<Interrupt, Out>(HID_WRITE_ENDPOINT) {
                Ok(ep) => ep,
                Err(err) => {
                    crate::logging::error!("open HID OUT endpoint: {err}");
                    continue;
                }
            };
            claimed_interface = Some(interface);
            read_endpoint = Some(in_ep);
            write_endpoint = Some(out_ep);
            break;
        }

        let is_running = alloc::sync::Arc::new(core::sync::atomic::AtomicBool::new(true));
        let (mut producer, consumer) = rtrb::RingBuffer::new(EVENT_RING_CAPACITY);

        let poll_thread = read_endpoint.map(|mut in_ep| {
            let is_running_clone = is_running.clone();
            std::thread::spawn(move || {
                let req_len = aligned_read_len(in_ep.max_packet_size());
                let mut buf = in_ep.allocate(req_len);
                let timeout = core::time::Duration::from_millis(READ_TIMEOUT_MS);
                while is_running_clone.load(core::sync::atomic::Ordering::Relaxed) {
                    let completion = in_ep.transfer_blocking(buf, timeout);
                    match completion.status {
                        Ok(()) => {
                            let len = completion.actual_len.min(completion.buffer.len());
                            if len > 0
                                && let Some(event) = parse_hid_report(&completion.buffer, len)
                                && let Err(ev) = producer.push(event)
                            {
                                crate::logging::error!(
                                    "USB DJ deck event ringbuffer full, dropping event: {ev:?}"
                                );
                            }
                        }
                        // A cancelled transfer on timeout simply means no HID report arrived this cycle.
                        Err(TransferError::Cancelled) => {}
                        Err(err) => {
                            crate::logging::error!("USB DJ deck HID read error: {err}");
                        }
                    }
                    buf = completion.buffer;
                }
            })
        });

        let write_buffer = write_endpoint
            .as_ref()
            .map(|ep| ep.allocate(HID_REPORT_SIZE));

        Ok(Self {
            _interface: claimed_interface,
            write_endpoint,
            write_buffer,
            event_consumer: Some(consumer),
            poll_thread,
            is_running,
        })
    }

    /// Send a track title string to the hardware deck display.
    pub fn send_track_title(&mut self, title: &str) {
        self.send_text_message(CMD_TRACK_TITLE, 0x01, title);
    }

    /// Send a BPM value to the hardware deck display.
    pub fn send_bpm_display(&mut self, bpm: f32) {
        let mut payload = [0u8; 3];
        payload[0] = CMD_BPM_DISPLAY;
        let bpm_x100 = (bpm * 100.0) as u16;
        payload[1..3].copy_from_slice(&bpm_x100.to_be_bytes());
        self.write_interrupt_report(&payload, WRITE_TIMEOUT_MS, "write BPM");
    }

    /// Send a position display update (current position in milliseconds).
    pub fn send_position_display(&mut self, position_ms: u32) {
        let mut payload = [0u8; 5];
        payload[0] = CMD_POSITION_DISPLAY;
        payload[1..5].copy_from_slice(&position_ms.to_be_bytes());
        self.write_interrupt_report(&payload, WRITE_TIMEOUT_MS, "write position");
    }

    /// Send waveform bitmap data to the hardware deck display (chunked transfer).
    pub fn send_waveform_bitmap(&mut self, bitmap: &[u8]) {
        for chunk in bitmap.chunks(WAVEFORM_CHUNK_BYTES) {
            let mut payload = [0u8; HID_REPORT_SIZE];
            payload[0] = CMD_WAVEFORM;
            payload[1..=chunk.len()].copy_from_slice(chunk);
            self.write_interrupt_report(
                &payload[..=chunk.len()],
                WAVEFORM_WRITE_TIMEOUT_MS,
                "Failed to write chunk",
            );
        }
    }

    /// Drains and returns all pending deck events received from the poll thread.
    ///
    /// # Errors
    /// Currently never returns an error; the `Result` is kept for API stability.
    pub fn poll_events(&mut self) -> Result<Vec<CdjEvent>, &'static str> {
        let mut events = Vec::new();
        if let Some(consumer) = &mut self.event_consumer {
            while let Ok(event) = consumer.pop() {
                events.push(event);
            }
        }
        Ok(events)
    }

    /// Send a text-based message with a command byte and sub-command.
    fn send_text_message(&mut self, cmd: u8, sub_cmd: u8, text: &str) {
        let mut payload = [0u8; HID_REPORT_SIZE];
        payload[0] = cmd;
        payload[1] = sub_cmd;
        let bytes = text.as_bytes();
        let len = bytes.len().min(MAX_TITLE_LEN);
        payload[2..2 + len].copy_from_slice(&bytes[..len]);
        payload[2 + len] = 0x00; // Null terminator
        self.write_interrupt_report(&payload[..3 + len], WRITE_TIMEOUT_MS, "write text");
    }

    fn write_interrupt_report(&mut self, payload: &[u8], timeout_ms: u64, context: &str) {
        let Some(out_ep) = &mut self.write_endpoint else {
            return;
        };
        let mut buf = match self.write_buffer.take() {
            Some(mut existing) if existing.capacity() >= payload.len() => {
                existing.clear();
                existing
            }
            Some(_) | None => out_ep.allocate(payload.len().max(HID_REPORT_SIZE)),
        };
        buf.extend_from_slice(payload);
        let completion =
            out_ep.transfer_blocking(buf, core::time::Duration::from_millis(timeout_ms));
        if let Err(err) = completion.status {
            crate::logging::error!("{context}: {err}");
        }
        let mut returned = completion.buffer;
        returned.clear();
        self.write_buffer = Some(returned);
    }
}

impl Drop for CdjHidContext {
    fn drop(&mut self) {
        self.is_running
            .store(false, core::sync::atomic::Ordering::Relaxed);
        if let Some(thread) = self.poll_thread.take()
            && let Err(e) = thread.join()
        {
            crate::logging::error!("USB DJ deck poll thread panicked: {e:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_aligned_read_len_rounds_up_to_packet_multiple() {
        assert_eq!(aligned_read_len(0), HID_REPORT_SIZE);
        assert_eq!(aligned_read_len(8), HID_REPORT_SIZE);
        assert_eq!(aligned_read_len(64), 64);
        assert_eq!(aligned_read_len(48), 96);
        assert_eq!(aligned_read_len(128), 128);
    }

    #[test]
    fn test_parse_jog_wheel_event() {
        let mut buf = [0u8; HID_REPORT_SIZE];
        buf[0] = CMD_JOG_WHEEL;
        buf[1..3].copy_from_slice(&100_i16.to_be_bytes());

        let event = parse_hid_report(&buf, 3);
        assert_eq!(event, Some(CdjEvent::JogWheelTick(100)));
    }

    #[test]
    fn test_parse_jog_wheel_negative() {
        let mut buf = [0u8; HID_REPORT_SIZE];
        buf[0] = CMD_JOG_WHEEL;
        buf[1..3].copy_from_slice(&(-50_i16).to_be_bytes());

        let event = parse_hid_report(&buf, 3);
        assert_eq!(event, Some(CdjEvent::JogWheelTick(-50)));
    }

    #[test]
    fn test_parse_button_pressed() {
        let mut buf = [0u8; HID_REPORT_SIZE];
        buf[0] = CMD_BUTTON;
        buf[1] = 5; // button ID
        buf[2] = 1; // pressed

        let event = parse_hid_report(&buf, 3);
        assert_eq!(event, Some(CdjEvent::Button(5, true)));
    }

    #[test]
    fn test_parse_button_released() {
        let mut buf = [0u8; HID_REPORT_SIZE];
        buf[0] = CMD_BUTTON;
        buf[1] = 5;
        buf[2] = 0; // released

        let event = parse_hid_report(&buf, 3);
        assert_eq!(event, Some(CdjEvent::Button(5, false)));
    }

    #[test]
    fn test_parse_fader_position() {
        let mut buf = [0u8; HID_REPORT_SIZE];
        buf[0] = CMD_FADER;
        buf[1..3].copy_from_slice(&(u16::MAX / 2).to_be_bytes());

        let event = parse_hid_report(&buf, 3);
        if let Some(CdjEvent::FaderPosition(pos)) = event {
            assert!(
                (pos - 0.5).abs() < 0.01,
                "Fader at half should be ~0.5, got {pos}"
            );
        } else {
            panic!("Expected FaderPosition event");
        }
    }

    #[test]
    fn test_parse_tempo_slider() {
        let mut buf = [0u8; HID_REPORT_SIZE];
        buf[0] = CMD_TEMPO_SLIDER;
        buf[1..3].copy_from_slice(&0_i16.to_be_bytes());

        let event = parse_hid_report(&buf, 3);
        assert_eq!(event, Some(CdjEvent::TempoSlider(0.0)));
    }

    #[test]
    fn test_parse_unknown_command() {
        let buf = [0xFF, 0, 0];
        let event = parse_hid_report(&buf, 3);
        assert!(event.is_none(), "Unknown command should return None");
    }

    #[test]
    fn test_parse_empty_report() {
        let event = parse_hid_report(&[], 0);
        assert!(event.is_none());
    }

    #[test]
    fn test_parse_short_report() {
        // Command requires 3 bytes but only 1 given
        let buf = [CMD_JOG_WHEEL];
        let event = parse_hid_report(&buf, 1);
        assert!(event.is_none(), "Too-short report should return None");
    }
}

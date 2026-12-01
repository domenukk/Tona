//! `OscNode` bridges OSC messages to engine parameters.

use alloc::{string::String, vec::Vec};

use super::{
    pattern::osc_pattern_match,
    transport::{OscReceiver, OscSender},
    types::{MAX_OSC_MAPPINGS, OscArg, OscMessage, OscPacket},
};

/// A single mapping from an OSC address pattern to an engine parameter.
#[derive(Debug, Clone)]
pub struct OscMapping {
    /// The OSC address pattern to match (e.g. `/synth/filter/cutoff`).
    pub osc_address: String,
    /// The engine parameter name to drive.
    pub param_name: String,
    /// Minimum output value (maps from OSC 0.0).
    pub range_min: f32,
    /// Maximum output value (maps from OSC 1.0).
    pub range_max: f32,
}

/// Bridges incoming OSC messages to engine parameter updates and can send
/// parameter values back out as OSC messages.
///
/// Holds a mapping table of OSC address patterns → parameter names, and a
/// ring of pending parameter updates produced by `OscNode::process_packet`.
#[derive(Debug)]
pub struct OscNode {
    receiver: OscReceiver,
    sender: Option<OscSender>,
    mappings: Vec<OscMapping>,
    /// Pending parameter updates: `(param_name, value)`.
    pending_updates: Vec<(String, f32)>,
}

impl OscNode {
    /// Create a new `OscNode` listening on `listen_addr`.
    ///
    /// Optionally provide a `send_addr` to echo parameter updates back as
    /// OSC messages.
    ///
    /// # Errors
    ///
    /// Returns an error if binding the receiver socket to `listen_addr` fails,
    /// or if creating the sender socket for `send_addr` fails.
    pub fn new(listen_addr: &str, send_addr: Option<&str>) -> Result<Self, std::io::Error> {
        let receiver = OscReceiver::new(listen_addr)?;
        let sender = match send_addr {
            Some(addr) => Some(OscSender::new(addr)?),
            None => None,
        };
        Ok(Self {
            receiver,
            sender,
            mappings: Vec::with_capacity(MAX_OSC_MAPPINGS),
            pending_updates: Vec::with_capacity(MAX_OSC_MAPPINGS),
        })
    }

    /// Add a mapping from an OSC address to a parameter name.
    pub fn add_mapping(&mut self, mapping: OscMapping) {
        if self.mappings.len() < MAX_OSC_MAPPINGS {
            self.mappings.push(mapping);
        } else {
            crate::logging::warn!(
                "OSC mapping table full ({} entries), ignoring new mapping for '{}'",
                MAX_OSC_MAPPINGS,
                mapping.osc_address
            );
        }
    }

    /// Remove all mappings whose OSC address matches `pattern`.
    pub fn remove_mapping(&mut self, pattern: &str) {
        self.mappings.retain(|m| m.osc_address != pattern);
    }

    /// Poll the receiver and process all available packets, populating
    /// [`pending_updates`](Self::drain_updates).
    pub fn poll(&mut self) {
        loop {
            match self.receiver.try_recv() {
                Ok(Some(packet)) => self.process_packet(&packet),
                Ok(None) => break,
                Err(e) => {
                    crate::logging::error!("OSC parse error during poll: {e}");
                    break;
                }
            }
        }
    }

    /// Drain all pending `(param_name, value)` updates produced by the last
    /// [`poll`](Self::poll) call.
    pub fn drain_updates(&mut self) -> alloc::vec::Drain<'_, (String, f32)> {
        self.pending_updates.drain(..)
    }

    /// Send a parameter value back as an OSC message.
    ///
    /// Looks up the first mapping whose `param_name` matches and sends an
    /// OSC message with a single float argument to the mapped address.
    pub fn send_param_update(&self, param_name: &str, value: f32) {
        let Some(sender) = &self.sender else {
            return;
        };
        for mapping in &self.mappings {
            if mapping.param_name == param_name {
                let msg = OscMessage {
                    address: mapping.osc_address.clone(),
                    args: alloc::vec![OscArg::Float(value)],
                };
                if let Err(e) = sender.send_message(&msg) {
                    crate::logging::error!("OSC send error for '{param_name}': {e}");
                }
                return;
            }
        }
    }

    /// Process a single OSC packet, generating parameter updates for every
    /// message whose address matches a mapping entry.
    fn process_packet(&mut self, packet: &OscPacket) {
        match packet {
            OscPacket::Message(msg) => self.process_message(msg),
            OscPacket::Bundle(bundle) => {
                for element in &bundle.elements {
                    self.process_packet(element);
                }
            }
        }
    }

    /// Extract a float value from the first argument of a message and apply
    /// any matching mappings.
    fn process_message(&mut self, msg: &OscMessage) {
        let raw_value = match msg.args.first() {
            Some(OscArg::Float(v)) => *v,
            Some(OscArg::Int(v)) => *v as f32,
            _ => return,
        };

        for mapping in &self.mappings {
            if osc_pattern_match(&mapping.osc_address, &msg.address)
                || osc_pattern_match(&msg.address, &mapping.osc_address)
            {
                let scaled =
                    mapping.range_min + raw_value * (mapping.range_max - mapping.range_min);
                self.pending_updates
                    .push((mapping.param_name.clone(), scaled));
            }
        }
    }
}

//! Pre-allocated overdub layer management, zero-RT-alloc PSRAM layer rotation,
//! and multi-step `UndoLayer` / `RedoLayer` commands for [`super::LiveLooperNode`].

use super::{
    EMBEDDED_UNDO_LAYERS, LiveLooperCommand, LiveLooperNode, MAX_LAYERS, MAX_OVERDUB_CHANNELS,
    MAX_OVERDUB_LAYERS, TRIGGER_THRESHOLD,
};

const UNDO_TOP_WRITTEN_BIT: u8 = 1 << 0;
const UNDO_REDO_ADVANCES_BIT: u8 = 1 << 1;
const UNDO_SEAM_WRAP_PENDING_BIT: u8 = 1 << 2;

impl LiveLooperNode {
    #[inline]
    #[must_use]
    pub(super) const fn max_active_overdub_slots(&self) -> usize {
        if self.embedded_slabs.is_some() {
            EMBEDDED_UNDO_LAYERS
        } else {
            MAX_OVERDUB_LAYERS
        }
    }

    #[inline]
    #[must_use]
    pub(super) const fn top_layer_written(&self) -> bool {
        (self.undo_layer_flags & UNDO_TOP_WRITTEN_BIT) != 0
    }

    #[inline]
    pub(super) const fn set_top_layer_written(&mut self, written: bool) {
        if written {
            self.undo_layer_flags |= UNDO_TOP_WRITTEN_BIT;
        } else {
            self.undo_layer_flags &= !UNDO_TOP_WRITTEN_BIT;
        }
    }

    #[inline]
    #[must_use]
    pub(super) const fn redo_advances_slot(&self) -> bool {
        (self.undo_layer_flags & UNDO_REDO_ADVANCES_BIT) != 0
    }

    #[inline]
    pub(super) const fn set_redo_advances_slot(&mut self, advances: bool) {
        if advances {
            self.undo_layer_flags |= UNDO_REDO_ADVANCES_BIT;
        } else {
            self.undo_layer_flags &= !UNDO_REDO_ADVANCES_BIT;
        }
    }

    #[inline]
    #[must_use]
    pub(super) const fn seam_wrap_pending(&self) -> bool {
        (self.undo_layer_flags & UNDO_SEAM_WRAP_PENDING_BIT) != 0
    }

    #[inline]
    pub(super) const fn set_seam_wrap_pending(&mut self, pending: bool) {
        if pending {
            self.undo_layer_flags |= UNDO_SEAM_WRAP_PENDING_BIT;
        } else {
            self.undo_layer_flags &= !UNDO_SEAM_WRAP_PENDING_BIT;
        }
    }

    pub(crate) fn advance_overdub_layer(&mut self) {
        self.set_top_layer_written(false);
        self.set_seam_wrap_pending(false);
        if let Some(ref mut slabs) = self.embedded_slabs {
            self.active_layers =
                slabs.advance_overdub_layer(self.loop_length * 2, &mut self.layer_mutes);
            self.oldest_layer_idx = 0;
            self.merging_oldest_layer = false;
            self.has_redo = false;
            self.layers_dirty = true;
            return;
        }
        let max_slots = self.max_active_overdub_slots();
        if self.active_layers < max_slots {
            self.active_layers += 1;
            self.merging_oldest_layer = false;
        } else {
            self.oldest_layer_idx = (self.oldest_layer_idx + 1) % MAX_LAYERS;
            let mut m = 1;
            while m + 1 < MAX_LAYERS {
                self.layer_mutes[m] = self.layer_mutes[m + 1];
                m += 1;
            }
            self.layer_mutes[MAX_LAYERS - 1] = false;
            self.merging_oldest_layer = true;
        }
        self.layers_dirty = true;
    }

    fn layer_slot_has_audio(&self, phys_idx: usize) -> bool {
        let limit = (self.loop_length * 2).min(self.layers[phys_idx].len());
        self.layers[phys_idx]
            .get(..limit)
            .is_some_and(|slice| slice.iter().any(|&v| v != 0.0))
    }

    fn apply_undo_layer(&mut self) {
        self.set_seam_wrap_pending(false);
        if let Some(ref mut slabs) = self.embedded_slabs {
            if let Some((active, prev_written, has_redo)) = slabs.undo_layer() {
                self.active_layers = active;
                self.set_top_layer_written(prev_written);
                self.has_redo = has_redo;
                self.layers_dirty = true;
            }
            return;
        }
        while self.active_layers > 1 {
            let phys_idx = (self.oldest_layer_idx + self.active_layers - 1) % MAX_LAYERS;
            if self.top_layer_written() || self.layer_slot_has_audio(phys_idx) {
                let copy_len = self.redo_buffer.len().min(self.layers[phys_idx].len());
                self.redo_buffer[..copy_len].copy_from_slice(&self.layers[phys_idx][..copy_len]);
                self.layers[phys_idx].fill(0.0);
                self.active_layers -= 1;
                let prev_phys = (self.oldest_layer_idx + self.active_layers - 1) % MAX_LAYERS;
                self.set_top_layer_written(self.layer_slot_has_audio(prev_phys));
                self.set_redo_advances_slot(true);
                self.has_redo = true;
                self.layers_dirty = true;
                return;
            }
            self.active_layers -= 1;
        }

        let phys0 = self.oldest_layer_idx % MAX_LAYERS;
        if self.top_layer_written() || self.layer_slot_has_audio(phys0) {
            let copy_len = self.redo_buffer.len().min(self.layers[phys0].len());
            self.redo_buffer[..copy_len].copy_from_slice(&self.layers[phys0][..copy_len]);
            self.layers[phys0].fill(0.0);
            self.set_top_layer_written(false);
            self.set_redo_advances_slot(false);
            self.has_redo = true;
            self.layers_dirty = true;
        }
    }

    fn apply_redo_layer(&mut self) {
        if let Some(ref mut slabs) = self.embedded_slabs {
            if !self.has_redo {
                return;
            }
            if let Some((active, more_redo)) = slabs.redo_layer() {
                self.active_layers = active;
                self.set_top_layer_written(true);
                self.has_redo = more_redo;
                self.layers_dirty = true;
            }
            return;
        }
        if !self.has_redo {
            return;
        }
        let max_slots = self.max_active_overdub_slots();
        if self.redo_advances_slot() {
            if self.active_layers < max_slots {
                let phys_idx = (self.oldest_layer_idx + self.active_layers) % MAX_LAYERS;
                let copy_len = self.layers[phys_idx].len().min(self.redo_buffer.len());
                self.layers[phys_idx][..copy_len].copy_from_slice(&self.redo_buffer[..copy_len]);
                self.active_layers += 1;
                self.set_top_layer_written(true);
                self.has_redo = false;
                self.layers_dirty = true;
            }
        } else {
            let phys0 = self.oldest_layer_idx % MAX_LAYERS;
            let copy_len = self.layers[phys0].len().min(self.redo_buffer.len());
            self.layers[phys0][..copy_len].copy_from_slice(&self.redo_buffer[..copy_len]);
            self.set_top_layer_written(true);
            self.has_redo = false;
            self.layers_dirty = true;
        }
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        if let crate::graph::GraphMessage::Custom(custom) = message
            && let Some(cmd) = custom.as_any().downcast_ref::<LiveLooperCommand>()
        {
            match cmd {
                LiveLooperCommand::ToggleLayerMute(idx) => {
                    if *idx < MAX_LAYERS {
                        self.layer_mutes[*idx] = !self.layer_mutes[*idx];
                        self.layers_dirty = true;
                    }
                }
                LiveLooperCommand::ClearLoop => {
                    if let Some(ref mut slabs) = self.embedded_slabs {
                        slabs.clear();
                    } else {
                        self.base_buffer.fill(0.0);
                        for l in &mut self.layers {
                            l.fill(0.0);
                        }
                        self.redo_buffer.fill(0.0);
                    }
                    self.has_redo = false;
                    self.undo_layer_flags = 0;
                    self.layer_mutes = [false; MAX_LAYERS];
                    self.oldest_layer_idx = 0;
                    self.active_layers = 1;
                    self.write_cursor = 0;
                    self.read_cursor = 0.0;
                    self.loop_length = 0;
                    self.is_playing = false;
                    self.is_recording = false;
                    self.last_record_trigger = 0.0;
                    self.last_play_trigger = 0.0;
                    self.merging_oldest_layer = false;
                    self.last_overdub_frame = usize::MAX;
                    self.last_overdub_input = [0.0; MAX_OVERDUB_CHANNELS];
                    self.has_last_overdub_input = false;
                    self.recorded_bpm = 0.0;
                    self.layers_dirty = true;
                }
                LiveLooperCommand::UndoLayer => self.apply_undo_layer(),
                LiveLooperCommand::RedoLayer => self.apply_redo_layer(),
                LiveLooperCommand::ToggleReverse => {
                    self.reverse = if self.reverse > TRIGGER_THRESHOLD {
                        0.0
                    } else {
                        1.0
                    };
                }
                LiveLooperCommand::ExportToSlot(slot) => self.queue_export(usize::from(*slot)),
                LiveLooperCommand::ExportToSlotWithBuffer { slot, buffer } => {
                    let displaced = self.queue_export_with_buffer(*slot, buffer);
                    drop(displaced);
                }
            }
        }
    }
}

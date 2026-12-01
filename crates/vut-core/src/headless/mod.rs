//! Headless `#![no_std]` + `alloc` Flexbox/Grid layout & renderer-agnostic draw-command list
//! backed by `taffy` (`feature = "layout"`), enabling embedded/MCU/software-framebuffer UIs.

use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};
use taffy::prelude::*;

use crate::color::RgbaColor;

/// Logical 2D rectangle emitted by the headless layout solver.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct UiRectF32 {
    /// X coordinate from top-left.
    pub x: f32,
    /// Y coordinate from top-left.
    pub y: f32,
    /// Width in logical px.
    pub width: f32,
    /// Height in logical px.
    pub height: f32,
}

/// Renderer-agnostic draw primitive emitted for `#![no_std]` framebuffers or custom GPU backends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum UiDrawCommand {
    /// Solid rounded rectangle.
    RoundedRect {
        /// Bounds in logical px.
        rect: UiRectF32,
        /// Corner radius in logical px.
        radius: f32,
        /// Fill color.
        fill: RgbaColor,
        /// Optional border stroke `(width, color)`.
        border: Option<(f32, RgbaColor)>,
    },
    /// Frosted/translucent glass rectangle (software renderers may fall back to `tint`).
    GlassRect {
        /// Bounds in logical px.
        rect: UiRectF32,
        /// Corner radius in logical px.
        radius: f32,
        /// Blur sigma in logical px.
        blur_px: f32,
        /// Tint overlay color.
        tint: RgbaColor,
    },
    /// Text draw span.
    Text {
        /// Bounds in logical px.
        rect: UiRectF32,
        /// UTF-8 string.
        content: String,
        /// Font size in logical px.
        size_px: f32,
        /// Ink color.
        color: RgbaColor,
    },
    /// Pushes a rectangular scissor clip.
    PushClip(UiRectF32),
    /// Pops the current scissor clip.
    PopClip,
}

/// Lightweight node payload stored alongside each Taffy layout node.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HeadlessLayoutNode {
    /// Optional fill color.
    pub fill: Option<RgbaColor>,
    /// Optional blur sigma (`> 0.0` emits `GlassRect`).
    pub blur_px: f32,
    /// Corner radius in logical px.
    pub radius: f32,
    /// Optional border `(width, color)`.
    pub border: Option<(f32, RgbaColor)>,
    /// Optional text `(content, size_px, color)`.
    pub text: Option<(String, f32, RgbaColor)>,
}

/// Complete `#![no_std]` Taffy UI tree producing flat [`UiDrawCommand`] buffers.
#[derive(Debug)]
pub struct HeadlessUiTree {
    tree: TaffyTree<HeadlessLayoutNode>,
}

impl Default for HeadlessUiTree {
    fn default() -> Self {
        Self::new()
    }
}

impl HeadlessUiTree {
    /// Creates an empty headless layout tree.
    #[must_use]
    pub fn new() -> Self {
        Self {
            tree: TaffyTree::new(),
        }
    }

    /// Adds a leaf node with `style` and visual payload.
    ///
    /// # Errors
    /// Propagates `taffy::TaffyError` if allocation fails.
    pub fn new_leaf(
        &mut self,
        style: Style,
        visual: HeadlessLayoutNode,
    ) -> Result<NodeId, taffy::TaffyError> {
        self.tree.new_leaf_with_context(style, visual)
    }

    /// Adds a container node wrapping `children`.
    ///
    /// # Errors
    /// Propagates `taffy::TaffyError` if any child ID is invalid.
    pub fn new_container(
        &mut self,
        style: Style,
        visual: HeadlessLayoutNode,
        children: &[NodeId],
    ) -> Result<NodeId, taffy::TaffyError> {
        let id = self.tree.new_with_children(style, children)?;
        self.tree.set_node_context(id, Some(visual))?;
        Ok(id)
    }

    /// Solves layout for `root` inside `(width, height)` and emits flat draw commands.
    ///
    /// # Errors
    /// Propagates `taffy::TaffyError` if `root` is invalid.
    pub fn compute_and_emit(
        &mut self,
        root: NodeId,
        width: f32,
        height: f32,
    ) -> Result<Vec<UiDrawCommand>, taffy::TaffyError> {
        self.tree.compute_layout(
            root,
            Size {
                width: AvailableSpace::Definite(width.max(1.0)),
                height: AvailableSpace::Definite(height.max(1.0)),
            },
        )?;
        let mut cmds = Vec::with_capacity(self.tree.total_node_count());
        self.emit_recursive(root, 0.0, 0.0, &mut cmds)?;
        Ok(cmds)
    }

    fn emit_recursive(
        &self,
        node: NodeId,
        ox: f32,
        oy: f32,
        out: &mut Vec<UiDrawCommand>,
    ) -> Result<(), taffy::TaffyError> {
        let lay = self.tree.layout(node)?;
        let rect = UiRectF32 {
            x: ox + lay.location.x,
            y: oy + lay.location.y,
            width: lay.size.width,
            height: lay.size.height,
        };
        if let Some(vis) = self.tree.get_node_context(node) {
            if let Some(fill) = vis.fill {
                if vis.blur_px > 0.0 {
                    out.push(UiDrawCommand::GlassRect {
                        rect,
                        radius: vis.radius,
                        blur_px: vis.blur_px,
                        tint: fill,
                    });
                } else {
                    out.push(UiDrawCommand::RoundedRect {
                        rect,
                        radius: vis.radius,
                        fill,
                        border: vis.border,
                    });
                }
            }
            if let Some((ref content, size_px, color)) = vis.text {
                out.push(UiDrawCommand::Text {
                    rect,
                    content: content.clone(),
                    size_px,
                    color,
                });
            }
        }
        let child_count = self.tree.child_count(node);
        for idx in 0..child_count {
            let child = self.tree.child_at_index(node, idx)?;
            self.emit_recursive(child, rect.x, rect.y, out)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_taffy_emits_glass_and_text_commands() {
        let mut ui = HeadlessUiTree::new();
        let label = ui
            .new_leaf(
                Style {
                    size: Size {
                        width: Dimension::length(120.0),
                        height: Dimension::length(24.0),
                    },
                    ..Style::DEFAULT
                },
                HeadlessLayoutNode {
                    text: Some((String::from("Hello"), 14.0, RgbaColor::WHITE)),
                    ..HeadlessLayoutNode::default()
                },
            )
            .expect("leaf");
        let root = ui
            .new_container(
                Style {
                    size: Size {
                        width: Dimension::length(320.0),
                        height: Dimension::length(240.0),
                    },
                    padding: Rect::length(12.0),
                    ..Style::DEFAULT
                },
                HeadlessLayoutNode {
                    fill: Some(RgbaColor::new(0.1, 0.12, 0.18, 0.72)),
                    blur_px: 18.0,
                    radius: 12.0,
                    ..HeadlessLayoutNode::default()
                },
                &[label],
            )
            .expect("root");
        let cmds = ui.compute_and_emit(root, 320.0, 240.0).expect("emit");
        assert_eq!(cmds.len(), 2);
        assert!(matches!(cmds[0], UiDrawCommand::GlassRect { .. }));
        assert!(matches!(cmds[1], UiDrawCommand::Text { .. }));
    }
}

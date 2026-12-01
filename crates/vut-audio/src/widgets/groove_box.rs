use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{
    builder::{Column, Label, Row},
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    widget::Widget,
    widgets::{encoder::Encoder, machined_button::MachinedButton, radio_group::RadioGroup},
};

/// State for the Groove Box widget.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct GrooveBoxState {
    pub active_steps: Vec<bool>,
}

impl Default for GrooveBoxState {
    fn default() -> Self {
        Self {
            active_steps: vec![false; 16],
        }
    }
}

/// A widget representing a groove box (step sequencer).
#[derive(Debug)]
pub struct GrooveBox {
    pub modifier: Modifier,
    pub rows: usize,
    pub cols: usize,
}

impl GrooveBox {
    /// Creates a new `GrooveBox` with specified rows and columns.
    #[must_use]
    pub const fn new(rows: usize, cols: usize) -> Self {
        Self {
            modifier: Modifier::new(),
            rows,
            cols,
        }
    }
}

impl HasModifier for GrooveBox {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for GrooveBox {
    fn spawn(self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) -> Entity {
        let col = Column::new();

        // Add a title
        let title = Label::new("Groove Box").margin(UiRect::all(Val::Px(5.0)));

        let swing_encoder = Encoder::new("Swing").min(0.0).max(1.0);
        let humanize_encoder = Encoder::new("Humanize").min(0.0).max(1.0);
        let grid_radio = RadioGroup::new("Grid", &["Std", "5-tup", "7-tup"]);
        let template_radio = RadioGroup::new("Template", &["Straight", "Warm 60", "Tight 16"]);
        let apply_btn = MachinedButton::new("Apply Quantize");

        let controls_row = Row::new()
            .children((
                swing_encoder,
                humanize_encoder,
                grid_radio,
                template_radio,
                apply_btn,
            ))
            .margin(UiRect::all(Val::Px(5.0)));

        let num_steps = self.rows * self.cols;
        let default_state = GrooveBoxState {
            active_steps: vec![false; num_steps],
        };

        // Create a grid of buttons
        let mut rows_vec = Vec::new();
        for r in 0..self.rows {
            let row = Row::new();
            let mut buttons = Vec::new();
            for c in 0..self.cols {
                let label = format!("{r}:{c}");
                let btn = MachinedButton::new(label).size(40.0, 40.0);
                buttons.push(btn);
            }
            rows_vec.push(row.children(buttons));
        }

        let grid_panel = vut::builder::Panel::new().children(rows_vec);
        let groove_box_widget = col.children((title, controls_row, grid_panel));

        let mut cmd = parent.spawn((Node::default(), default_state));
        self.modifier.apply(&mut cmd);

        cmd.with_children(|p| {
            groove_box_widget.spawn(p, env);
        });

        cmd.id()
    }
}

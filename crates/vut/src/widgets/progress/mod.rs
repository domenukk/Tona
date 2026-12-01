use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};

use crate::{
    environment::VutEnvironment,
    signals::OnChange,
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
};

/// State component tracking the current progress value.
#[derive(Component, Debug)]
pub struct ProgressBarState {
    /// Current progress value, clamped between 0.0 and 1.0.
    pub value: f32,
}

/// Marker component for the inner fill element of the progress bar.
#[derive(Component, Debug)]
pub struct ProgressBarFill;

/// A horizontal progress bar with configurable fill.
///
/// Displays a track (background) with a filled portion representing progress
/// from 0.0 (empty) to 1.0 (full). Optionally binds to a `Signal<f32>` for
/// reactive updates from the application backend.
///
/// # Example
///
/// ```
/// use vut::{theme::ThemedColor, widgets::progress::ProgressBar};
///
/// let bar = ProgressBar::new(0.75)
///     .fill_color(ThemedColor::BackgroundPrimary)
///     .bar_height(10.0);
/// ```
#[derive(Debug)]
pub struct ProgressBar {
    /// The modifier controlling size, padding, margin, and other layout properties.
    pub modifier: Modifier,
    /// Initial progress value between 0.0 and 1.0.
    pub value: f32,
    /// Optional `Signal<f32>` entity to bind for reactive value updates.
    pub bind: Option<Entity>,
    /// Color of the filled portion. Defaults to `BackgroundPrimary`.
    pub fill_color: ThemedColor,
    /// Color of the track background. Defaults to `BackgroundSurfaceContainerHigh`.
    pub track_color: ThemedColor,
    /// Height of the progress bar in pixels.
    pub bar_height: f32,
    /// Border radius of the progress bar in pixels.
    pub border_radius: f32,
}

impl ProgressBar {
    /// Creates a new `ProgressBar` with the given initial value (0.0–1.0).
    #[must_use]
    pub const fn new(value: f32) -> Self {
        Self {
            modifier: Modifier::new(),
            value: value.clamp(0.0, 1.0),
            bind: None,
            fill_color: ThemedColor::BackgroundPrimary,
            track_color: ThemedColor::BackgroundSurfaceContainerHigh,
            bar_height: 8.0,
            border_radius: 4.0,
        }
    }

    /// Binds this progress bar to a `Signal<f32>` entity for reactive updates.
    #[must_use]
    pub const fn bind(mut self, signal_entity: Entity) -> Self {
        self.bind = Some(signal_entity);
        self
    }

    /// Sets the fill color of the progress bar.
    #[must_use]
    pub const fn fill_color(mut self, color: ThemedColor) -> Self {
        self.fill_color = color;
        self
    }

    /// Sets the track (background) color.
    #[must_use]
    pub const fn track_color(mut self, color: ThemedColor) -> Self {
        self.track_color = color;
        self
    }

    /// Sets the height of the progress bar in pixels.
    #[must_use]
    pub const fn bar_height(mut self, height: f32) -> Self {
        self.bar_height = height;
        self
    }

    /// Sets the border radius of the progress bar in pixels.
    #[must_use]
    pub const fn border_radius(mut self, radius: f32) -> Self {
        self.border_radius = radius;
        self
    }
}

impl HasModifier for ProgressBar {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for ProgressBar {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let initial_pct = self.value.clamp(0.0, 1.0) * 100.0;
        let bind_signal = self.bind;
        let radius = self.border_radius;

        let mut cmd = parent.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(self.bar_height),
                overflow: Overflow::clip(),
                border_radius: BorderRadius::all(Val::Px(radius)),
                ..default()
            },
            BackgroundColor(ThemeTokens::default().resolve(&self.track_color)),
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::ProgressBar)
                .label("Progress")
                .range(0.0, 1.0, self.value.clamp(0.0, 1.0))
                .value(format!("{initial_pct:.0}%")),
            self.track_color,
            ProgressBarState {
                value: self.value.clamp(0.0, 1.0),
            },
        ));

        self.modifier.apply(&mut cmd);

        let widget_entity = cmd.id();

        // Spawn the fill bar
        cmd.with_children(|track| {
            track.spawn((
                Node {
                    width: Val::Percent(initial_pct),
                    height: Val::Percent(100.0),
                    border_radius: BorderRadius::all(Val::Px(radius)),
                    ..default()
                },
                BackgroundColor(ThemeTokens::default().resolve(&self.fill_color)),
                self.fill_color,
                ProgressBarFill,
            ));
        });

        // Observe bound Signal changes
        if let Some(sig) = bind_signal {
            crate::signals::SignalCommandsExt::observe_signal_scoped(
                &mut cmd.commands(),
                sig,
                widget_entity,
                move |trigger: On<'_, '_, OnChange<f32>>,
                      mut query: Query<'_, '_, (&mut ProgressBarState, &Children)>,
                      mut fills: Query<'_, '_, &mut Node, With<ProgressBarFill>>| {
                    if let Ok((mut state, children)) = query.get_mut(widget_entity) {
                        let new_val = trigger.new_value.clamp(0.0, 1.0);
                        state.value = new_val;

                        let percent = new_val * 100.0;
                        for child in children {
                            if let Ok(mut fill_node) = fills.get_mut(*child) {
                                fill_node.width = Val::Percent(percent);
                            }
                        }
                    }
                },
            );
        }

        widget_entity
    }
}

/// Synchronizes [`ProgressBarFill`] widths and `AccessKit` numeric readouts whenever
/// [`ProgressBarState`] changes via direct ECS mutation.
pub fn sync_progress_bars(
    mut bars: Query<
        '_,
        '_,
        (
            &ProgressBarState,
            &Children,
            Option<&mut crate::accessibility::A11yNode>,
        ),
        Changed<ProgressBarState>,
    >,
    mut fills: Query<'_, '_, &mut Node, With<ProgressBarFill>>,
) {
    for (state, children, a11y_opt) in &mut bars {
        let clamped = state.value.clamp(0.0, 1.0);
        let pct = clamped * 100.0;
        let desired = Val::Percent(pct);
        for child in children {
            if let Ok(mut fill_node) = fills.get_mut(*child)
                && fill_node.as_ref().width != desired
            {
                fill_node.width = desired;
            }
        }
        if let Some(mut a11y) = a11y_opt {
            a11y.value_now = Some(clamped);
            a11y.value = Some(format!("{pct:.0}%"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_state_mutation_updates_fill_width_and_a11y() {
        let mut app = App::new();
        app.add_systems(Update, sync_progress_bars);

        let bar_ent = {
            let env = VutEnvironment::default();
            let mut spawned = Entity::PLACEHOLDER;
            app.world_mut()
                .commands()
                .spawn(Node::default())
                .with_children(|p| {
                    spawned = ProgressBar::new(0.25).spawn(p, &env);
                });
            app.world_mut().flush();
            spawned
        };

        app.update();
        if let Some(mut st) = app.world_mut().get_mut::<ProgressBarState>(bar_ent) {
            st.value = 0.80;
        }
        app.update();

        let fill_width = {
            let children = app.world().get::<Children>(bar_ent);
            let mut found = None;
            if let Some(kids) = children {
                for child in kids {
                    if app.world().get::<ProgressBarFill>(*child).is_some()
                        && let Some(node) = app.world().get::<Node>(*child)
                    {
                        found = Some(node.width);
                    }
                }
            }
            found
        };
        assert_eq!(fill_width, Some(Val::Percent(80.0)));

        let a11y = app.world().get::<crate::accessibility::A11yNode>(bar_ent);
        assert_eq!(a11y.and_then(|n| n.value_now), Some(0.80));
        assert_eq!(a11y.and_then(|n| n.value.as_deref()), Some("80%"));
    }
}

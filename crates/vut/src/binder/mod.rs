//! Zero-entity, zero-allocation reactive bindings (`Bind::res_fmt`, `Bind::res_f32`,
//! `Bind::show_when_res`, `BindWidget`, and [`WidgetBindExt`]).
//!
//! Reactive ECS resource lenses attach directly onto the target widget entity (zero wrapper
//! entities), evaluate strictly when `Res<R>` changes (or on frame 0 before `UiSystems::Layout`),
//! and format text into stack-allocated [`InlineStr<64>`] buffers with zero heap churn.

use alloc::sync::Arc;
use core::{any::TypeId, marker::PhantomData};

use bevy::{
    ecs::{change_detection::Tick, hierarchy::ChildSpawnerCommands},
    platform::collections::HashMap,
    prelude::*,
};
use vut_core::InlineStr;

use crate::{
    conditionals::ConditionalVisibility,
    environment::VutEnvironment,
    signals::{OnChange, SignalId},
    widget::Widget,
    widgets::{
        hud::{ArcGaugeState, ResourceBarState},
        progress::ProgressBarState,
        slider::SliderState,
    },
};

trait ResourceLensSlot: Send + Sync {
    fn sync(&mut self, world: &mut World);
}

struct TypedResourceLensSlot<R: Resource> {
    last_seen_tick: Tick,
    fmt_work: Vec<(Entity, ResFmtCallback<R>)>,
    f32_work: Vec<(Entity, ResF32Callback<R>)>,
    show_work: Vec<(Entity, ResShowCallback<R>)>,
    fmt_updates: Vec<(Entity, InlineStr<64>)>,
    f32_updates: Vec<(Entity, f32)>,
    show_updates: Vec<(Entity, bool)>,
}

impl<R: Resource> TypedResourceLensSlot<R> {
    const fn new() -> Self {
        Self {
            last_seen_tick: Tick::new(0),
            fmt_work: Vec::new(),
            f32_work: Vec::new(),
            show_work: Vec::new(),
            fmt_updates: Vec::new(),
            f32_updates: Vec::new(),
            show_updates: Vec::new(),
        }
    }
}

/// Registry of active ECS resource-lens runners executed automatically before `UiSystems::Layout`.
///
/// Each registered resource type owns persistent scratch buffers so 60 Hz HUD lens updates run with
/// zero per-frame heap allocations.
#[derive(Resource, Default)]
pub struct VutResourceLensRegistry {
    slots: Vec<Box<dyn ResourceLensSlot>>,
    index: HashMap<TypeId, usize>,
}

impl core::fmt::Debug for VutResourceLensRegistry {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("VutResourceLensRegistry")
            .field("registered_resources", &self.slots.len())
            .finish_non_exhaustive()
    }
}

impl VutResourceLensRegistry {
    /// Returns `true` when no resource lenses have been registered yet.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Idempotently registers the change-gated sync slot for resource type `R`.
    pub fn ensure_registered<R: Resource>(&mut self) {
        let tid = TypeId::of::<R>();
        if self.index.contains_key(&tid) {
            return;
        }
        let slot = self.slots.len();
        self.slots.push(Box::new(TypedResourceLensSlot::<R>::new()));
        self.index.insert(tid, slot);
    }
}

/// Plugin registering frame-0 pre-layout ECS resource-lens synchronization.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutBinderPlugin;

impl Plugin for VutBinderPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VutResourceLensRegistry>().add_systems(
            PostUpdate,
            run_resource_lenses_system
                .run_if(|reg: Res<'_, VutResourceLensRegistry>| !reg.is_empty())
                .before(bevy::ui::UiSystems::Layout),
        );
    }
}

fn ensure_lens_registered_cmd<R: Resource>(commands: &mut Commands<'_, '_>) {
    commands.queue(|world: &mut World| {
        if !world.contains_resource::<VutResourceLensRegistry>() {
            world.init_resource::<VutResourceLensRegistry>();
        }
        world
            .resource_mut::<VutResourceLensRegistry>()
            .ensure_registered::<R>();
    });
}

type ResFmtCallback<R> = Arc<dyn Fn(&R, &mut InlineStr<64>) + Send + Sync + 'static>;
type ResF32Callback<R> = Arc<dyn Fn(&R) -> f32 + Send + Sync + 'static>;
type ResShowCallback<R> = Arc<dyn Fn(&R) -> bool + Send + Sync + 'static>;

/// Zero-allocation stack-formatted text lens reading `Res<R>` into [`InlineStr<64>`].
#[derive(Component)]
pub struct ResFmtLens<R: Resource> {
    formatter: ResFmtCallback<R>,
    initialized: bool,
    _marker: PhantomData<fn() -> R>,
}

impl<R: Resource> core::fmt::Debug for ResFmtLens<R> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ResFmtLens")
            .field("initialized", &self.initialized)
            .finish_non_exhaustive()
    }
}

/// Zero-allocation scalar `f32` lens syncing `Res<R>` into `ArcGaugeState`, `ResourceBarState`,
/// `ProgressBarState`, or `SliderState`.
#[derive(Component)]
pub struct ResF32Lens<R: Resource> {
    extractor: ResF32Callback<R>,
    initialized: bool,
    _marker: PhantomData<fn() -> R>,
}

impl<R: Resource> core::fmt::Debug for ResF32Lens<R> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ResF32Lens")
            .field("initialized", &self.initialized)
            .finish_non_exhaustive()
    }
}

/// Zero-wrapper frame-0 pre-layout visibility lens reading `Res<R>` directly onto `Node::display`.
#[derive(Component)]
pub struct ResShowWhenLens<R: Resource> {
    predicate: ResShowCallback<R>,
    initialized: bool,
    _marker: PhantomData<fn() -> R>,
}

impl<R: Resource> core::fmt::Debug for ResShowWhenLens<R> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ResShowWhenLens")
            .field("initialized", &self.initialized)
            .finish_non_exhaustive()
    }
}

impl<R: Resource> ResourceLensSlot for TypedResourceLensSlot<R> {
    fn sync(&mut self, world: &mut World) {
        let Some(res_ref) = world.get_resource_ref::<R>() else {
            return;
        };
        let changed_tick = res_ref.last_changed();
        let res_changed = changed_tick != self.last_seen_tick;

        self.fmt_work.clear();
        self.f32_work.clear();
        self.show_work.clear();
        self.fmt_updates.clear();
        self.f32_updates.clear();
        self.show_updates.clear();

        // Fast path: collect only lenses that need running (all when resource changed, else uninitialized).
        {
            let mut q = world.query::<(Entity, &mut ResFmtLens<R>)>();
            for (ent, mut lens) in q.iter_mut(world) {
                if res_changed || !lens.initialized {
                    lens.initialized = true;
                    self.fmt_work.push((ent, Arc::clone(&lens.formatter)));
                }
            }
        }

        {
            let mut q = world.query::<(Entity, &mut ResF32Lens<R>)>();
            for (ent, mut lens) in q.iter_mut(world) {
                if res_changed || !lens.initialized {
                    lens.initialized = true;
                    self.f32_work.push((ent, Arc::clone(&lens.extractor)));
                }
            }
        }

        {
            let mut q = world.query::<(Entity, &mut ResShowWhenLens<R>)>();
            for (ent, mut lens) in q.iter_mut(world) {
                if res_changed || !lens.initialized {
                    lens.initialized = true;
                    self.show_work.push((ent, Arc::clone(&lens.predicate)));
                }
            }
        }

        if self.fmt_work.is_empty() && self.f32_work.is_empty() && self.show_work.is_empty() {
            self.last_seen_tick = changed_tick;
            return;
        }

        // Evaluate all lenses against `&R` into reusable scratch buffers before mutating entities.
        if let Some(res) = world.get_resource::<R>() {
            for (ent, func) in self.fmt_work.drain(..) {
                let mut buf = InlineStr::<64>::new();
                func(res, &mut buf);
                self.fmt_updates.push((ent, buf));
            }
            for (ent, func) in self.f32_work.drain(..) {
                self.f32_updates.push((ent, func(res)));
            }
            for (ent, func) in self.show_work.drain(..) {
                self.show_updates.push((ent, func(res)));
            }
        }

        let mut any_visual_diff = false;
        for (ent, buf) in self.fmt_updates.drain(..) {
            if let Some(mut text) = world.get_mut::<Text>(ent)
                && text.as_ref().0.as_str() != buf.as_str()
            {
                text.0.clear();
                text.0.push_str(buf.as_str());
                any_visual_diff = true;
            }
        }

        for (ent, val) in self.f32_updates.drain(..) {
            if !val.is_finite() {
                continue;
            }
            if let Some(mut gauge) = world.get_mut::<ArcGaugeState>(ent) {
                let clamped = val.clamp(0.0, gauge.as_ref().max);
                if (gauge.as_ref().value - clamped).abs() > f32::EPSILON {
                    gauge.value = clamped;
                    any_visual_diff = true;
                }
            } else if let Some(mut bar) = world.get_mut::<ResourceBarState>(ent) {
                let max_v = bar.as_ref().max_value.max(1e-4);
                let target_frac = (val / max_v).clamp(0.0, 1.0);
                if (bar.as_ref().trail.current - target_frac).abs() > f32::EPSILON {
                    bar.set_value(val);
                    any_visual_diff = true;
                }
            } else if let Some(mut prog) = world.get_mut::<ProgressBarState>(ent) {
                let clamped = val.clamp(0.0, 1.0);
                if (prog.as_ref().value - clamped).abs() > f32::EPSILON {
                    prog.value = clamped;
                    any_visual_diff = true;
                }
            } else if let Some(mut slider) = world.get_mut::<SliderState>(ent) {
                let clamped = val.clamp(slider.as_ref().min, slider.as_ref().max);
                if (slider.as_ref().current - clamped).abs() > f32::EPSILON {
                    slider.current = clamped;
                    any_visual_diff = true;
                }
            }
        }

        for (ent, visible) in self.show_updates.drain(..) {
            let target_display = if visible {
                Display::Flex
            } else {
                Display::None
            };
            if let Some(mut node) = world.get_mut::<Node>(ent)
                && node.as_ref().display != target_display
            {
                node.display = target_display;
                any_visual_diff = true;
            }
        }

        if any_visual_diff {
            notify_visual_diff(world);
        }

        self.last_seen_tick = changed_tick;
    }
}

#[inline]
#[cfg(feature = "throttler")]
fn notify_visual_diff(world: &mut World) {
    crate::throttler::wake_world_for_data(world);
}

#[inline]
#[cfg(not(feature = "throttler"))]
const fn notify_visual_diff(_world: &mut World) {}

fn run_resource_lenses_system(world: &mut World) {
    let Some(mut reg) = world.remove_resource::<VutResourceLensRegistry>() else {
        return;
    };
    for slot in &mut reg.slots {
        slot.sync(world);
    }
    world.insert_resource(reg);
}

/// Declarative lens constructors (`Bind::res_fmt`, `Bind::res_f32`, `Bind::show_when_res`) usable
/// directly in `vut!` widget chains.
#[derive(Debug, Clone, Copy)]
pub struct Bind;

impl Bind {
    /// Creates a zero-allocation stack-formatted [`ResFmtLens<R>`] component writing into [`InlineStr<64>`].
    #[must_use]
    pub fn res_fmt<R, F>(formatter: F) -> ResFmtLens<R>
    where
        R: Resource,
        F: Fn(&R, &mut InlineStr<64>) + Send + Sync + 'static,
    {
        ResFmtLens {
            formatter: Arc::new(formatter),
            initialized: false,
            _marker: PhantomData,
        }
    }

    /// Creates a zero-allocation scalar [`ResF32Lens<R>`] component driving `ArcGauge`, `ResourceBar`,
    /// `ProgressBar`, or `Slider` state.
    #[must_use]
    pub fn res_f32<R, F>(extractor: F) -> ResF32Lens<R>
    where
        R: Resource,
        F: Fn(&R) -> f32 + Send + Sync + 'static,
    {
        ResF32Lens {
            extractor: Arc::new(extractor),
            initialized: false,
            _marker: PhantomData,
        }
    }

    /// Creates a zero-wrapper frame-0 [`ResShowWhenLens<R>`] controlling `Node::display`.
    #[must_use]
    pub fn show_when_res<R, F>(predicate: F) -> ResShowWhenLens<R>
    where
        R: Resource,
        F: Fn(&R) -> bool + Send + Sync + 'static,
    {
        ResShowWhenLens {
            predicate: Arc::new(predicate),
            initialized: false,
            _marker: PhantomData,
        }
    }
}

/// Wrapper widget attaching a zero-allocation [`ResFmtLens<R>`] onto `W`.
pub struct ResFmtWidget<W, R: Resource> {
    widget: W,
    lens: ResFmtLens<R>,
}

impl<W: core::fmt::Debug, R: Resource> core::fmt::Debug for ResFmtWidget<W, R> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ResFmtWidget")
            .field("widget", &self.widget)
            .finish_non_exhaustive()
    }
}

impl<W: Widget, R: Resource> Widget for ResFmtWidget<W, R> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let e = self.widget.spawn(parent, env);
        parent.commands().entity(e).insert(self.lens);
        ensure_lens_registered_cmd::<R>(&mut parent.commands());
        e
    }
}

/// Wrapper widget attaching a scalar [`ResF32Lens<R>`] onto `W`.
pub struct ResF32Widget<W, R: Resource> {
    widget: W,
    lens: ResF32Lens<R>,
}

impl<W: core::fmt::Debug, R: Resource> core::fmt::Debug for ResF32Widget<W, R> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ResF32Widget")
            .field("widget", &self.widget)
            .finish_non_exhaustive()
    }
}

impl<W: Widget, R: Resource> Widget for ResF32Widget<W, R> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let e = self.widget.spawn(parent, env);
        parent.commands().entity(e).insert(self.lens);
        ensure_lens_registered_cmd::<R>(&mut parent.commands());
        e
    }
}

/// Wrapper widget attaching a frame-0 [`ResShowWhenLens<R>`] directly onto `W` (zero wrapper entity).
pub struct ResShowWhenWidget<W, R: Resource> {
    widget: W,
    lens: ResShowWhenLens<R>,
}

impl<W: core::fmt::Debug, R: Resource> core::fmt::Debug for ResShowWhenWidget<W, R> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ResShowWhenWidget")
            .field("widget", &self.widget)
            .finish_non_exhaustive()
    }
}

impl<W: Widget, R: Resource> Widget for ResShowWhenWidget<W, R> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let e = self.widget.spawn(parent, env);
        parent.commands().entity(e).insert(self.lens);
        ensure_lens_registered_cmd::<R>(&mut parent.commands());
        e
    }
}

/// Wrapper widget attaching a zero-wrapper frame-0 signal visibility toggle directly onto `W`.
#[derive(Debug)]
pub struct SignalShowWhenWidget<W> {
    widget: W,
    condition: Entity,
}

impl<W: Widget> Widget for SignalShowWhenWidget<W> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let e = self.widget.spawn(parent, env);
        let condition = self.condition;
        parent.commands().entity(e).insert(ConditionalVisibility {
            condition_entity: condition,
        });
        crate::signals::SignalCommandsExt::observe_signal_scoped(
            &mut parent.commands(),
            condition,
            e,
            move |trigger: On<'_, '_, OnChange<bool>>, mut query: Query<'_, '_, &mut Node>| {
                if let Ok(mut node) = query.get_mut(e) {
                    let target = if trigger.new_value {
                        Display::Flex
                    } else {
                        Display::None
                    };
                    if node.as_ref().display != target {
                        node.display = target;
                    }
                }
            },
        );
        e
    }
}

/// A wrapper widget that binds a signal to a component of the wrapped widget.
pub struct BindWidget<W, T, C, F> {
    widget: W,
    signal: Entity,
    updater: Arc<F>,
    phantom: PhantomData<(T, C)>,
}

impl<W: core::fmt::Debug, T, C, F> core::fmt::Debug for BindWidget<W, T, C, F> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("BindWidget")
            .field("widget", &self.widget)
            .field("signal", &self.signal)
            .field("updater", &"<function>")
            .finish()
    }
}

impl<W, T, C, F> BindWidget<W, T, C, F> {
    /// Creates a new signal binding wrapper.
    pub fn new(widget: W, signal: impl Into<Entity>, updater: F) -> Self {
        Self {
            widget,
            signal: signal.into(),
            updater: Arc::new(updater),
            phantom: PhantomData,
        }
    }
}

impl<W, T, C, F> Widget for BindWidget<W, T, C, F>
where
    W: Widget,
    T: Clone + Send + Sync + 'static,
    C: Component<Mutability = bevy::ecs::component::Mutable>,
    F: Fn(&mut C, &T) + Send + Sync + 'static,
{
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let e = self.widget.spawn(parent, env);
        let updater = self.updater;

        crate::signals::SignalCommandsExt::observe_signal_scoped(
            &mut parent.commands(),
            self.signal,
            e,
            move |trigger: On<'_, '_, OnChange<T>>, mut query: Query<'_, '_, &mut C>| {
                if let Ok(mut comp) = query.get_mut(e) {
                    updater(&mut comp, &trigger.new_value);
                }
            },
        );
        e
    }
}

/// Extension trait adding typed signal bindings and zero-alloc ECS resource lenses to all widgets.
pub trait WidgetBindExt: Widget + Sized {
    /// Binds a signal (`Entity` or [`SignalId<T>`]) to a component `C` of this widget.
    fn bind<T, C, F>(self, signal: impl Into<Entity>, updater: F) -> BindWidget<Self, T, C, F>
    where
        T: Clone + Send + Sync + 'static,
        C: Component<Mutability = bevy::ecs::component::Mutable>,
        F: Fn(&mut C, &T) + Send + Sync + 'static,
    {
        BindWidget::<Self, T, C, F>::new(self, signal, updater)
    }

    /// Strongly-typed signal binding enforcing `SignalId<T>` matches `T` at compile time.
    fn bind_typed<T, C, F>(self, signal: SignalId<T>, updater: F) -> BindWidget<Self, T, C, F>
    where
        T: Clone + Send + Sync + 'static,
        C: Component<Mutability = bevy::ecs::component::Mutable>,
        F: Fn(&mut C, &T) + Send + Sync + 'static,
    {
        BindWidget::<Self, T, C, F>::new(self, signal, updater)
    }

    /// Formats `Res<R>` directly into this widget's `Text` via stack-allocated [`InlineStr<64>`].
    fn text_from_res<R, F>(self, formatter: F) -> ResFmtWidget<Self, R>
    where
        R: Resource,
        F: Fn(&R, &mut InlineStr<64>) + Send + Sync + 'static,
    {
        ResFmtWidget {
            widget: self,
            lens: Bind::res_fmt(formatter),
        }
    }

    /// Binds a scalar `f32` extracted from `Res<R>` into `ArcGauge`, `ResourceBar`, `ProgressBar`, or `Slider`.
    fn value_from<R, F>(self, extractor: F) -> ResF32Widget<Self, R>
    where
        R: Resource,
        F: Fn(&R) -> f32 + Send + Sync + 'static,
    {
        ResF32Widget {
            widget: self,
            lens: Bind::res_f32(extractor),
        }
    }

    /// Toggles this widget's `Node::display` from `Res<R>` before `UiSystems::Layout` on frame 0
    /// (zero extra wrapper entities, zero 1-frame flash).
    fn show_when_res<R, F>(self, predicate: F) -> ResShowWhenWidget<Self, R>
    where
        R: Resource,
        F: Fn(&R) -> bool + Send + Sync + 'static,
    {
        ResShowWhenWidget {
            widget: self,
            lens: Bind::show_when_res(predicate),
        }
    }

    /// Toggles this widget's `Node::display` from a `Signal<bool>` (`Entity` or `SignalId<bool>`)
    /// directly on the target entity before `UiSystems::Layout` on frame 0 (zero wrapper entities).
    fn show_when(self, condition: impl Into<Entity>) -> SignalShowWhenWidget<Self> {
        SignalShowWhenWidget {
            widget: self,
            condition: condition.into(),
        }
    }
}

impl<W: Widget> WidgetBindExt for W {}

#[cfg(test)]
mod tests {
    use core::fmt::Write as _;

    use super::*;
    use crate::{builder::Label, widgets::hud::ArcGauge};

    #[derive(Resource)]
    struct HudTelemetry {
        speed_kmh: u32,
        health: f32,
        wanted: bool,
    }

    #[test]
    fn resource_lenses_update_text_gauge_and_visibility_on_frame_zero_with_zero_wrappers() {
        let mut app = App::new();
        app.insert_resource(HudTelemetry {
            speed_kmh: 88,
            health: 75.0,
            wanted: false,
        })
        .add_plugins((
            VutBinderPlugin,
            crate::theme::VutThemePlugin,
            crate::surfaces::VutContourPlugin,
            crate::widgets::hud::VutHudWidgetsPlugin,
        ));

        let env = VutEnvironment::new();
        let root = app.world_mut().spawn(Node::default()).id();
        let mut speed_ent = Entity::PLACEHOLDER;
        let mut gauge_ent = Entity::PLACEHOLDER;
        let mut wanted_ent = Entity::PLACEHOLDER;

        app.world_mut().commands().entity(root).with_children(|p| {
            speed_ent = Label::new("0 KM/H")
                .text_from_res::<HudTelemetry, _>(|s, out| {
                    let res = write!(out, "{} KM/H", s.speed_kmh);
                    debug_assert!(res.is_ok());
                })
                .spawn(p, &env);
            gauge_ent = ArcGauge::new(0.0, 100.0)
                .smooth(false)
                .value_from::<HudTelemetry, _>(|s| s.health)
                .spawn(p, &env);
            wanted_ent = Label::new("WANTED")
                .show_when_res::<HudTelemetry, _>(|s| s.wanted)
                .spawn(p, &env);
        });

        // Frame 0: updates before UiSystems::Layout with zero 1-frame flash!
        app.update();
        assert_eq!(
            app.world().get::<Text>(speed_ent).expect("speed").0,
            "88 KM/H"
        );
        assert!(
            (app.world()
                .get::<ArcGaugeState>(gauge_ent)
                .expect("gauge")
                .value
                - 75.0)
                .abs()
                < 1e-4
        );
        assert_eq!(
            app.world().get::<Node>(wanted_ent).expect("wanted").display,
            Display::None
        );

        // Mutate resource -> all 3 lenses react cleanly.
        {
            let mut res = app.world_mut().resource_mut::<HudTelemetry>();
            res.speed_kmh = 142;
            res.health = 40.0;
            res.wanted = true;
        }
        app.update();
        assert_eq!(
            app.world().get::<Text>(speed_ent).expect("speed").0,
            "142 KM/H"
        );
        assert!(
            (app.world()
                .get::<ArcGaugeState>(gauge_ent)
                .expect("gauge")
                .value
                - 40.0)
                .abs()
                < 1e-4
        );
        assert_eq!(
            app.world().get::<Node>(wanted_ent).expect("wanted").display,
            Display::Flex
        );
    }
}

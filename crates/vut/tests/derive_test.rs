extern crate alloc;

use alloc::borrow::Cow;
use core::fmt::Write;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{
    Bind, BodyText, Column, Heading, InlineStr, Label, ListTile, RadialItem, RadialPage,
    ResFmtLens, SignalWorldExt, Tabs, UiButton, VutEnvironment, VutWidget, Widget, WidgetEventExt,
    WidgetTuple,
    style::HasModifier,
    testing::VutTestHarness,
    vut,
    widgets::{badge::Badge, chip::Chip},
};

#[derive(VutWidget)]
struct MyWidget {
    #[vut(default)]
    value: i32,
    #[vut(persist)]
    name: Option<String>,
    modifier: vut::style::Modifier,
}

#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
enum DemoAction {
    Save,
    TabSelected(usize),
    GainChanged(i32),
}

#[derive(Resource, Debug)]
struct DemoMetrics {
    score: u32,
}

#[derive(VutWidget)]
struct SlottedCard<M, H: WidgetTuple = (), C: WidgetTuple = ()> {
    title: Cow<'static, str>,
    #[vut(slot)]
    header: H,
    #[vut(children)]
    children: C,
    #[vut(emit)]
    on_activate: Option<M>,
    #[vut(lens)]
    metric_lens: Option<ResFmtLens<DemoMetrics>>,
    modifier: vut::style::Modifier,
}

impl<M, H, C> Widget for SlottedCard<M, H, C>
where
    M: Message + Clone + Send + Sync + 'static,
    H: WidgetTuple,
    C: WidgetTuple,
{
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((Node::default(), Name::new(self.title.into_owned())));
        self.modifier.apply(&mut cmd);
        if let Some(lens) = self.metric_lens {
            cmd.insert(lens);
        }
        let root = cmd.id();
        cmd.with_children(|p| {
            self.header.spawn_all(p, env);
            self.children.spawn_all(p, env);
        });
        assert!(self.on_activate.is_some());
        root
    }
}

#[test]
fn test_derive_widget() {
    let mut widget = MyWidget::new();
    assert_eq!(widget.value, 0);
    assert_eq!(widget.name, None);

    let modifier = widget.modifier_mut();
    assert!(modifier.bg_color().is_none());

    let widget = widget.value(42).name("test");
    assert_eq!(widget.value, 42);
    assert_eq!(widget.name, Some("test".to_owned()));
}

#[test]
fn test_derive_widget_v3_slots_children_emit_and_lens() {
    let lens = Bind::res_fmt(|m: &DemoMetrics, out: &mut InlineStr<64>| {
        if let Err(err) = write!(out, "Score {}", m.score) {
            panic!("failed to format score: {err}");
        }
    });
    let card: SlottedCard<DemoAction, _, _> = vut! {
        SlottedCard("Telemetry") {
            @header(Heading::title("Header")),
            on_activate: DemoAction::Save,
            metric_lens: lens,
            pad: 8.0,
        } [
            BodyText::muted("Row A"),
            BodyText::caption("Row B"),
        ]
    };

    assert!(matches!(card.title, Cow::Borrowed("Telemetry")));
    assert_eq!(card.on_activate, Some(DemoAction::Save));
    assert!(card.metric_lens.is_some());

    let mut harness = VutTestHarness::new();
    let entity = harness.spawn(card);
    harness.tick(1);
    let children = harness
        .app
        .world()
        .get::<Children>(entity)
        .expect("slotted card should spawn header + body children");
    assert_eq!(children.len(), 3);
}

#[test]
fn test_static_text_props_borrow_without_heap_alloc() {
    assert!(matches!(Label::new("Static").text, Cow::Borrowed("Static")));
    assert!(matches!(
        Heading::title("Title").text,
        Cow::Borrowed("Title")
    ));
    assert!(matches!(
        BodyText::muted("Copy").text,
        Cow::Borrowed("Copy")
    ));
    assert!(matches!(UiButton::solid("Go").label, Cow::Borrowed("Go")));
    assert!(matches!(
        Badge::new(Label::new("x"), "9").label,
        Cow::Borrowed("9")
    ));
    assert!(matches!(Chip::new("Tag").label, Cow::Borrowed("Tag")));
    let tabs = Tabs::new(&["One", "Two"]);
    assert!(tabs.labels.iter().all(|l| matches!(l, Cow::Borrowed(_))));
    let tile = ListTile::new("id_1", "Row").subtitle("Sub");
    assert!(matches!(tile.id, Cow::Borrowed("id_1")));
    assert!(matches!(tile.title, Cow::Borrowed("Row")));
    assert!(matches!(tile.subtitle, Some(Cow::Borrowed("Sub"))));
    let item = RadialItem::new("w1", "SMG").meta("30/120").detail("Auto");
    assert!(matches!(item.id, Cow::Borrowed("w1")));
    assert!(matches!(item.label, Cow::Borrowed("SMG")));
    assert!(matches!(item.meta, Cow::Borrowed("30/120")));
    assert!(matches!(item.detail, Cow::Borrowed("Auto")));
    let page = RadialPage::new("WEAPONS", vec![item]);
    assert!(matches!(page.title, Cow::Borrowed("WEAPONS")));
}

#[test]
fn test_vut_macro_inline_let_and_heterogeneous_if_else() {
    let mut harness = VutTestHarness::new();

    for (online, optional_tag) in [(true, Some("VIP")), (false, None)] {
        let root = harness.spawn(vut! {
            Column [
                let title = if online { "ONLINE" } else { "OFFLINE" };
                Heading::title(title),
                if online {
                    UiButton::solid("Launch"),
                    BodyText::caption("Ready"),
                } else {
                    BodyText::muted("Reconnect required"),
                },
                if let Some(tag) = optional_tag {
                    Chip::new(tag),
                }
                Label::new("Footer"),
            ]
        });
        harness.tick(1);
        let count = harness
            .app
            .world()
            .get::<Children>(root)
            .expect("children")
            .len();
        if online {
            // Heading + UiButton + BodyText + Chip + Label = 5
            assert_eq!(count, 5);
        } else {
            // Heading + BodyText + Label = 3
            assert_eq!(count, 3);
        }
    }

    // Root-level heterogeneous if/else inside vut!
    let left_ent = harness.spawn(vut! {
        let pick_button = true;
        if pick_button {
            UiButton::solid("Yes")
        } else {
            BodyText::muted("No")
        }
    });
    harness.tick(1);
    assert!(harness.has::<vut::UiButtonState>(left_ent));
}

#[test]
fn test_typed_event_emit_and_signal_change_messages() {
    let mut harness = VutTestHarness::new_full();
    harness.app.add_message::<DemoAction>();

    let tab_sig = harness.app.world_mut().spawn_signal(0_usize);
    let gain_sig = harness.app.world_mut().spawn_signal(10_i32);

    let save_btn = harness.spawn(UiButton::solid("Save").emit(DemoAction::Save));
    let disabled_btn = harness.spawn(
        UiButton::solid("Locked")
            .disabled(true)
            .emit(DemoAction::Save),
    );
    let _tabs = harness.spawn(
        Tabs::new(&["A", "B"])
            .bind(tab_sig.into())
            .on_select_msg(tab_sig, |&idx| DemoAction::TabSelected(idx)),
    );
    let _gain_lbl =
        harness.spawn(Label::new("Gain").on_change_msg(gain_sig, |&g| DemoAction::GainChanged(g)));
    harness.tick(1);

    // Primary click emits DemoAction::Save.
    harness.simulate_click(save_btn);
    // Secondary click must NOT emit.
    harness.simulate_right_click(save_btn);
    // Disabled button must NOT emit.
    harness.simulate_click(disabled_btn);
    // Keyboard/gamepad FocusActivate emits DemoAction::Save.
    harness
        .app
        .world_mut()
        .entity_mut(save_btn)
        .trigger(|target| vut::FocusActivate { target });
    harness.app.world_mut().flush();

    // Signal mutations emit typed messages via on_select_msg / on_change_msg.
    harness.app.world_mut().set_signal_typed(tab_sig, 1_usize);
    harness.app.world_mut().set_signal_typed(gain_sig, 42_i32);
    harness.app.world_mut().flush();

    let emitted: Vec<DemoAction> = harness
        .app
        .world_mut()
        .resource_mut::<Messages<DemoAction>>()
        .drain()
        .collect();
    assert_eq!(
        emitted,
        vec![
            DemoAction::Save,
            DemoAction::Save,
            DemoAction::TabSelected(1),
            DemoAction::GainChanged(42),
        ]
    );
}

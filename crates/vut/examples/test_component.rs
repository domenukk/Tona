use bevy::prelude::*;
use vut::{
    builder::Label,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    vut,
    widget::{Widget, WidgetTuple},
};

#[derive(Debug)]
struct MyCard<C: WidgetTuple = ()> {
    modifier: Modifier,
    children: C,
}

impl MyCard<()> {
    const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
            children: (),
        }
    }
}

impl<C: WidgetTuple> MyCard<C> {
    fn children<C2: WidgetTuple>(self, children: C2) -> MyCard<C2> {
        MyCard {
            modifier: self.modifier,
            children,
        }
    }
}

impl<C: WidgetTuple> HasModifier for MyCard<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl<C: WidgetTuple> Widget for MyCard<C> {
    fn spawn(
        self,
        parent: &mut bevy::ecs::hierarchy::ChildSpawnerCommands,
        env: &VutEnvironment,
    ) -> Entity {
        let mut cmd = parent.spawn(Node::default());
        self.modifier.apply(&mut cmd);

        cmd.with_children(|p| {
            Label::new("Card Header").spawn(p, env);
            self.children.spawn_all(p, env);
        });

        cmd.id()
    }
}

fn main() {
    // Just verify it compiles and we can use it in vut!
    vut! {
        MyCard [
            Label("Hello"),
            Label("World")
        ]
    };
}

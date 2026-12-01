use bevy::{
    ecs::world::CommandQueue,
    prelude::{Children, *},
};
use vut::{ConditionalBranch, IfElse, Widget, builder::Panel};

fn setup_test_app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app
}

#[test]
fn test_conditional_toggling() {
    let mut app = setup_test_app();
    let condition_entity = app.world_mut().spawn(vut::signals::Signal::new(false)).id();
    let root_entity = app
        .world_mut()
        .spawn((Node::default(), Name::new("Root")))
        .id();

    let ifelse = IfElse::new(condition_entity, Panel::new(), Panel::new());
    let env = vut::environment::VutEnvironment::default();

    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, app.world());
    commands.entity(root_entity).with_children(|p| {
        ifelse.spawn(p, &env);
    });
    queue.apply(app.world_mut());
    app.world_mut().flush();

    // Now trigger the event manually
    app.world_mut()
        .entity_mut(condition_entity)
        .trigger(|e| vut::signals::OnChange {
            target: e,
            new_value: true,
        });

    let container_entity = app.world().get::<Children>(root_entity).unwrap()[0];
    let cond_branch = app
        .world()
        .get::<ConditionalBranch>(container_entity)
        .unwrap();
    let true_node_entity = cond_branch.true_child;
    let false_node_entity = cond_branch.false_child.unwrap();

    let node_true = app.world().get::<Node>(true_node_entity).unwrap().display;
    let node_false = app.world().get::<Node>(false_node_entity).unwrap().display;
    assert_eq!(node_true, Display::Flex, "true edge should be visible");
    assert_eq!(node_false, Display::None, "false edge should be hidden");
}

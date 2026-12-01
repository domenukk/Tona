use vut::environment::VutEnvironment;

#[test]
fn test_environment_set_get() {
    let env = VutEnvironment::new().set(42_u32);
    let val = env.get::<u32>();
    assert_eq!(val, Some(&42));
}

#[test]
fn test_environment_multiple_types() {
    let env = VutEnvironment::new()
        .set(42_u32)
        .set(std::f64::consts::PI)
        .set("hello".to_string());

    assert_eq!(env.get::<u32>(), Some(&42));
    assert_eq!(env.get::<f64>(), Some(&std::f64::consts::PI));
    assert_eq!(env.get::<String>(), Some(&"hello".to_string()));
}

#[test]
fn test_environment_cascading() {
    // Parent env cascades to child (cloning preserves parent values)
    let parent_env = VutEnvironment::new().set(42_u32);
    let child_env = parent_env.clone().set(100_i32);

    // Child should inherit parent's u32
    assert_eq!(child_env.get::<u32>(), Some(&42));
    // Child should have its own i32
    assert_eq!(child_env.get::<i32>(), Some(&100));
    // Parent shouldn't be affected
    assert!(parent_env.get::<i32>().is_none());
}

#[test]
fn test_environment_override() {
    let parent_env = VutEnvironment::new().set(42_u32);
    let child_env = parent_env.clone().set(100_u32);

    // Child overrides parent's u32
    assert_eq!(child_env.get::<u32>(), Some(&100));
    // Parent is unaffected
    assert_eq!(parent_env.get::<u32>(), Some(&42));
}

#[test]
fn test_environment_missing_type() {
    let env = VutEnvironment::new().set(42_u32);

    // Querying a type that was never set should return None
    assert!(env.get::<f64>().is_none());
    assert!(env.get::<String>().is_none());
    assert!(env.get::<bool>().is_none());
}

#[test]
fn test_environment_default_empty() {
    let env = VutEnvironment::default();
    assert!(env.get::<u32>().is_none());
    assert!(env.get::<String>().is_none());
}

#[test]
fn test_environment_new_equals_default() {
    // VutEnvironment::new() should be equivalent to default
    let env1 = VutEnvironment::new();
    let env2 = VutEnvironment::default();

    assert!(env1.get::<u32>().is_none());
    assert!(env2.get::<u32>().is_none());
}

#[test]
fn test_environment_debug_impl() {
    let env = VutEnvironment::new().set(42_u32);
    let debug_str = format!("{env:?}");
    assert!(
        debug_str.contains("VutEnvironment"),
        "Debug should contain type name"
    );
    assert!(debug_str.contains('1'), "Debug should show item count");
}

// Test that VutEnvironment works as a cascading context with Widget::env()
#[test]
fn test_environment_with_widget_ext() {
    use bevy::prelude::*;
    use vut::{Widget, builder::Label, widget::WidgetExt};

    let mut app = App::new();
    app.add_plugins(MinimalPlugins);

    // Create a label with an injected env value
    let widget = Label::new("test").env(42_u32);

    let root = app
        .world_mut()
        .spawn((Node::default(), Name::new("Root")))
        .id();

    let env = VutEnvironment::default();
    let mut entity = Entity::PLACEHOLDER;

    app.world_mut().commands().entity(root).with_children(|p| {
        entity = widget.spawn(p, &env);
    });

    app.world_mut().flush();

    // Verify widget spawned (env injection doesn't add components, but doesn't break spawn)
    let text = app.world().get::<Text>(entity).unwrap();
    assert_eq!(text.0, "test");
}

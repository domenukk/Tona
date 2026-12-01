#![cfg(test)]
use tonband::{
    graph::NodeId,
    track::{Track, TrackInputRouting, TrackOutputRouting},
};

#[test]
fn test_track_new() {
    let track = Track::new(1, "Test Track");
    assert_eq!(track.id, 1);
    assert_eq!(track.name, "Test Track");
    assert!(track.input_routing.is_none());
    assert_eq!(track.fx_chain.len(), 0);
    assert_eq!(track.sends.len(), 0);
    assert!(track.output_routing.is_none());
    assert!((track.volume - 1.0).abs() < f32::EPSILON);
    assert!((track.pan - 0.0).abs() < f32::EPSILON);
    assert!(!track.mute);
    assert!(!track.solo);
    assert!(track.comping_state.is_none());
}

#[test]
fn test_track_builder_methods() {
    let node_id = NodeId::new();
    let track = Track::new(1, "Test Track")
        .with_input(TrackInputRouting::Generator(node_id))
        .with_output(TrackOutputRouting::MasterBus)
        .with_fx(node_id);

    assert_eq!(
        track.input_routing,
        Some(TrackInputRouting::Generator(node_id))
    );
    assert_eq!(track.output_routing, Some(TrackOutputRouting::MasterBus));
    assert_eq!(track.fx_chain.len(), 1);
    assert_eq!(track.fx_chain[0], node_id);
}

#[test]
fn test_track_mutation_methods() {
    let node_id1 = NodeId::new();
    let node_id2 = NodeId::new();
    let mut track = Track::new(1, "Test Track");

    track.add_fx(node_id1);
    assert_eq!(track.fx_chain.len(), 1);
    assert_eq!(track.fx_chain[0], node_id1);

    track.add_send(node_id2, "in", 0.5, true, false, None);
    assert_eq!(track.sends.len(), 1);
    assert_eq!(track.sends[0].target_node, node_id2);
    assert_eq!(track.sends[0].target_port, "in");
    assert!((track.sends[0].amount - 0.5).abs() < f32::EPSILON);
    assert!(track.sends[0].post_fx);
    assert!(!track.sends[0].post_fader);
    assert_eq!(track.sends[0].gain_node_id, None);
}

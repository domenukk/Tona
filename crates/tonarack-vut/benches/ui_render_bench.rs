use audio_engine::status::StatusUpdate;
use bevy::prelude::*;
use criterion::{Criterion, criterion_group, criterion_main};
use tonarack::{
    audio::{backend::StatusUpdateEvent, graph::NodeId},
    core::state::TonaRackState,
};
use tonarack_vut::ui::{
    sync::sync_session_launcher_from_state,
    widgets::mixer::{
        CorrelationSignalForNode, MeterSignalForNode, NeedsCorrelationNodeIdAssignment,
        NeedsSpectrumNodeIdAssignment, SpectrumSignalForNode, TrackArmSignal, TrackMuteSignal,
        TrackPanSignal, TrackSoloSignal, TrackVolumeSignal, assign_node_id_to_signals,
        sync_track_signals_from_state, update_analysis_signals, update_meter_signals,
    },
};
use uuid::Uuid;
use vut::signals::Signal;
use vut_audio::widgets::{
    advanced_meter::MeterData, correlation_meter::CorrelationData,
    session_launcher::SessionLauncherState, spectrum_analyzer::SpectrumData,
};

const TRACK_COUNT: usize = 16;
const MESSAGE_COUNT: usize = 10;

fn setup_app() -> App {
    let mut app = App::new();
    app.add_message::<StatusUpdateEvent>();
    app.insert_resource(TonaRackState::new_default());

    for i in 0..TRACK_COUNT {
        let node_id = NodeId(Uuid::from_u128(u128::try_from(i).unwrap()));

        app.world_mut().spawn((
            Signal::new(MeterData::default()),
            MeterSignalForNode(node_id),
        ));

        app.world_mut().spawn((
            Signal::new(SpectrumData::default()),
            SpectrumSignalForNode(node_id),
        ));

        app.world_mut().spawn((
            Signal::new(CorrelationData::default()),
            CorrelationSignalForNode(node_id),
        ));

        app.world_mut()
            .spawn((Signal::new(false), TrackMuteSignal(i)));
        app.world_mut()
            .spawn((Signal::new(false), TrackSoloSignal(i)));
        app.world_mut()
            .spawn((Signal::new(0.8f32), TrackVolumeSignal(i)));
        app.world_mut()
            .spawn((Signal::new(0.0f32), TrackPanSignal(i)));
        app.world_mut()
            .spawn((Signal::new(false), TrackArmSignal(i)));
    }

    app.world_mut().spawn(SessionLauncherState::default());

    let parent = app.world_mut().spawn(NodeId(Uuid::from_u128(100))).id();
    app.world_mut()
        .spawn((ChildOf(parent), NeedsSpectrumNodeIdAssignment));
    app.world_mut()
        .spawn((ChildOf(parent), NeedsCorrelationNodeIdAssignment));

    app
}

fn bench_update_meter_signals(c: &mut Criterion) {
    let mut app = setup_app();
    let mut writer_system = IntoSystem::into_system(
        move |mut writer: bevy::ecs::message::MessageWriter<StatusUpdateEvent>| {
            for i in 0..MESSAGE_COUNT {
                let node_id = NodeId(Uuid::from_u128(u128::try_from(i).unwrap()));
                writer.write(StatusUpdateEvent(StatusUpdate::Lufs {
                    node_id: audio_engine::graph::NodeId(node_id.0),
                    integrated: -14.0,
                    momentary: -10.0,
                    short_term: -12.0,
                }));
                writer.write(StatusUpdateEvent(StatusUpdate::TruePeak(
                    audio_engine::graph::NodeId(node_id.0),
                    -3.0,
                )));
            }
        },
    );
    writer_system.initialize(app.world_mut());

    let mut update_system = IntoSystem::into_system(update_meter_signals);
    update_system.initialize(app.world_mut());

    c.bench_function("update_meter_signals", |b| {
        b.iter(|| {
            writer_system.run((), app.world_mut()).unwrap();
            writer_system.apply_deferred(app.world_mut());

            update_system.run((), app.world_mut()).unwrap();
            update_system.apply_deferred(app.world_mut());
        });
    });
}

fn bench_update_analysis_signals(c: &mut Criterion) {
    let mut app = setup_app();
    let mut writer_system = IntoSystem::into_system(
        move |mut writer: bevy::ecs::message::MessageWriter<StatusUpdateEvent>| {
            for i in 0..MESSAGE_COUNT {
                let node_id = NodeId(Uuid::from_u128(u128::try_from(i).unwrap()));
                writer.write(StatusUpdateEvent(StatusUpdate::Correlation(
                    audio_engine::graph::NodeId(node_id.0),
                    0.5,
                )));
            }
        },
    );
    writer_system.initialize(app.world_mut());

    let mut update_system = IntoSystem::into_system(update_analysis_signals);
    update_system.initialize(app.world_mut());

    c.bench_function("update_analysis_signals", |b| {
        b.iter(|| {
            writer_system.run((), app.world_mut()).unwrap();
            writer_system.apply_deferred(app.world_mut());

            update_system.run((), app.world_mut()).unwrap();
            update_system.apply_deferred(app.world_mut());
        });
    });
}

fn bench_assign_node_id(c: &mut Criterion) {
    let mut app = setup_app();
    let mut update_system = IntoSystem::into_system(assign_node_id_to_signals);
    update_system.initialize(app.world_mut());

    c.bench_function("assign_node_id_to_signals", |b| {
        b.iter(|| {
            update_system.run((), app.world_mut()).unwrap();
            update_system.apply_deferred(app.world_mut());
        });
    });
}

fn bench_sync_track_signals(c: &mut Criterion) {
    let mut app = setup_app();
    let mut update_system = IntoSystem::into_system(sync_track_signals_from_state);
    update_system.initialize(app.world_mut());

    c.bench_function("sync_track_signals_from_state", |b| {
        b.iter(|| {
            update_system.run((), app.world_mut()).unwrap();
            update_system.apply_deferred(app.world_mut());
        });
    });
}

fn bench_sync_session_launcher(c: &mut Criterion) {
    let mut app = setup_app();
    let mut update_system = IntoSystem::into_system(sync_session_launcher_from_state);
    update_system.initialize(app.world_mut());

    c.bench_function("sync_session_launcher_from_state", |b| {
        b.iter(|| {
            update_system.run((), app.world_mut()).unwrap();
            update_system.apply_deferred(app.world_mut());
        });
    });
}

criterion_group!(
    benches,
    bench_update_meter_signals,
    bench_update_analysis_signals,
    bench_assign_node_id,
    bench_sync_track_signals,
    bench_sync_session_launcher
);
criterion_main!(benches);

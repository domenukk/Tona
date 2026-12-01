import '../protocol/studio_protocol.g.dart';

export '../../features/arranger/in_place_arrangement_mixer.dart'
    show HardwareOutputBus, ArrangementTrackStrip;
export '../../features/arranger/sample_timeline_painters.dart'
    show MacroRackRoutingMode;
export '../../features/sync/live_sync_transport_panel.dart'
    show SyncParticipationMode;

typedef IntentDispatcher =
    bool Function(StudioIntent intent, {ClientSeq? clientSeq});

typedef StudioEventDispatcher =
    void Function(Map<String, dynamic> eventPayload);

typedef CommandDispatcher = void Function(Map<String, dynamic> request);

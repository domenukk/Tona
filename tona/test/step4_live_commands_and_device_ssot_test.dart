import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/tona_native_executor.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/live_arranger/live_command_bar.dart';

import 'headless_message_pipe_transport.dart';
import 'test_font_loader.dart';

/// Deterministic synchronous native bridge spy that captures surgical bridge commands
/// without requiring an external HTTP server or mutating `.tona` source behind Dart's back.
final class _RecordingNativeBridge implements TonaRustBridge {
  _RecordingNativeBridge({this.responder})
    : _fallback = TonaRustBridge.open(
        explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
        serverBaseUrl: 'http://127.0.0.1:1',
      );

  final TonaRustBridge _fallback;
  final Map<String, Object?>? Function(Map<String, dynamic> request)? responder;
  final List<Map<String, Object?>> capturedCommands = <Map<String, Object?>>[];
  final List<StudioIntent> postedIntents = <StudioIntent>[];

  @override
  TonaNativeExecutor get nativeExecutor => _fallback.nativeExecutor;

  @override
  String? get activeSessionHash => _fallback.activeSessionHash;

  @override
  set activeSessionHash(String? value) => _fallback.activeSessionHash = value;

  @override
  void Function(Map<String, dynamic> response)? onMessage;

  @override
  Stream<ServerEnvelope> get serverEvents => _fallback.serverEvents;

  @override
  bool postIntent(
    StudioIntent intent, {
    ClientSeq clientSeq = const ClientSeq(0),
  }) {
    postedIntents.add(intent);
    return true;
  }

  @override
  bool postCommand(
    StudioCommand command, {
    ClientSeq clientSeq = const ClientSeq(0),
    Rev baseRev = const Rev(0),
  }) => true;

  @override
  bool get hasExplicitStorageDir => false;

  @override
  bool get hasExplicitServerBaseUrl => true;

  @override
  bool get hasExplicitWsBaseUrl => false;

  @override
  String get storageDirPath => _fallback.storageDirPath;

  @override
  String get serverBaseUrl => _fallback.serverBaseUrl;

  @override
  String get wsBaseUrl => _fallback.wsBaseUrl;

  @override
  String get authToken => _fallback.authToken;

  @override
  void applyCustomServerUrls({
    String? customHttpUrl,
    String? customWsUrl,
    String? authToken,
    bool forceOverrideExplicit = false,
  }) {}

  @override
  bool get isNativeFfiBound => true;

  @override
  Map<String, dynamic> executeNativeCommandSync(Map<String, dynamic> request) {
    capturedCommands.add(Map<String, Object?>.from(request));
    final custom = responder?.call(request);
    if (custom != null) {
      return Map<String, dynamic>.from(custom);
    }
    return <String, dynamic>{'status': 'ok'};
  }

  @override
  Map<String, dynamic> sendCommand(Map<String, dynamic> payload) =>
      executeNativeCommandSync(payload);

  @override
  Map<String, dynamic> dispatchStudioEvent(Map<String, dynamic> eventPayload) {
    final wrapped =
        eventPayload['cmd'] == 'dispatch_studio_event'
            ? eventPayload
            : <String, dynamic>{
              'cmd': 'dispatch_studio_event',
              'event': eventPayload,
            };
    return executeNativeCommandSync(wrapped);
  }

  @override
  Future<List<ModuleCatalogEntry>> getModuleCatalog() async =>
      const <ModuleCatalogEntry>[];

  @override
  Future<Map<String, dynamic>> executeCommand(
    Map<String, dynamic> request,
  ) async => executeNativeCommandSync(request);

  @override
  void dispose() => _fallback.dispose();
}

Map<String, Object?> _buildSeededLensResponse(String code) => <String, Object?>{
  'status': 'document_updated',
  'code': code,
  'revision': 2,
  'lens': <String, Object?>{
    'bpm': 124.0,
    'root': 'C3',
    'scale': 'minor',
    'scale_pitches': const <Object>[],
    'chromatic_pitches': const <Object>[],
    'semantic_tokens': const <Object>[],
    'diagnostics': const <Object>[],
    'in_code_values': const <Object>[],
    'melodic_sequences': const <Object>[],
    'drum_patterns': const <Object>[],
    'sections': <Map<String, Object?>>[
      <String, Object?>{
        'section_index': 0,
        'name': '#intro',
        'start_beat': 0.0,
        'duration_beats': 16.0,
        'active_instruments': const <String>['lead', 'kick'],
        'statement_span': const <String, int>{
          'start_byte': 0,
          'end_byte': 10,
          'line': 1,
          'column': 1,
        },
        'duration_span': const <String, int>{
          'start_byte': 0,
          'end_byte': 5,
          'line': 1,
          'column': 1,
        },
      },
      <String, Object?>{
        'section_index': 1,
        'name': '#drop',
        'start_beat': 16.0,
        'duration_beats': 16.0,
        'active_instruments': const <String>['lead', 'kick'],
        'statement_span': const <String, int>{
          'start_byte': 11,
          'end_byte': 20,
          'line': 5,
          'column': 1,
        },
        'duration_span': const <String, int>{
          'start_byte': 11,
          'end_byte': 16,
          'line': 5,
          'column': 1,
        },
      },
    ],
    'instruments': <Map<String, Object?>>[
      <String, Object?>{
        'instrument_id': 'lead',
        'module_type': 'PolySynth',
        'declaration_span': const <String, int>{
          'start_byte': 0,
          'end_byte': 32,
          'line': 3,
          'column': 1,
        },
        'effects': <Map<String, Object?>>[
          <String, Object?>{
            'effect_id': 'reverb',
            'module_type': 'Reverb',
            'call_span': const <String, int>{
              'start_byte': 33,
              'end_byte': 56,
              'line': 3,
              'column': 34,
            },
          },
        ],
      },
      <String, Object?>{
        'instrument_id': 'kick',
        'module_type': 'Drum',
        'declaration_span': const <String, int>{
          'start_byte': 57,
          'end_byte': 75,
          'line': 4,
          'column': 1,
        },
        'effects': const <Object>[],
      },
    ],
    'device_chains': <Map<String, Object?>>[
      <String, Object?>{
        'track_name': 'lead',
        'base_constructor': 'PolySynth(waveform: #saw, cutoff: 1400hz)',
        'base_span': const <String, int>{
          'start_byte': 7,
          'end_byte': 48,
          'line': 3,
          'column': 8,
        },
        'declaration_span': const <String, int>{
          'start_byte': 0,
          'end_byte': 68,
          'line': 3,
          'column': 1,
        },
        'is_multiline': false,
        'devices': <Map<String, Object?>>[
          <String, Object?>{
            'method_name': 'reverb',
            'args_text': 'mix: 0.25',
            'call_span': const <String, int>{
              'start_byte': 48,
              'end_byte': 68,
              'line': 3,
              'column': 49,
            },
          },
        ],
      },
    ],
  },
};

const String _kStep4FixtureScript = '''
bpm: 124
lead = PolySynth(waveform: #saw, cutoff: 1400hz).reverb(mix: 0.25)
kick = Drum(#kick)

#intro 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    lead [C4:4 E4:4 G4:4 B4:4]
}

#drop 4bars {
    kick [X _ X _  X _ X _  X _ X _  X _ X _]
    lead [G4:4 B4:4 D5:4 C5:4]
}

song {
    1: #intro
    5: #drop
}
''';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  setUpAll(() async {
    await loadRealTestFonts();
  });

  group(
    'Step-4 Deep-Audit Fixes — SPEC.md §16.2 Live Commands & §17.1/§18/§19.1 Device SSOT',
    () {
      testWidgets(
        '1. SPEC.md §16.2: `back` returns tracks to arrangement at current playhead without rewinding to 0.0 (even with Now active)',
        (WidgetTester tester) async {
          final bridge = _RecordingNativeBridge(
            responder: (Map<String, dynamic> req) {
              if (req['cmd'] == 'load_script') {
                return _buildSeededLensResponse(
                  req['code'] as String? ?? _kStep4FixtureScript,
                );
              }
              return null;
            },
          );
          addTearDown(bridge.dispose);
          final controller = TonaStudioController(
            bridge: bridge,
            initialScript: _kStep4FixtureScript,
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          controller.loadScript(_kStep4FixtureScript, quantized: false);

          controller.launchScene(1, now: true);
          controller.seekToBeat(12.0);
          expect(controller.hasSessionOverrides, isTrue);
          expect(controller.transport.playheadBeat, closeTo(12.0, 1e-6));

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: Padding(
                  padding: const EdgeInsets.all(12.0),
                  child: LiveCommandBar(controller: controller),
                ),
              ),
            ),
          );
          await tester.pump();

          // Enable `Now` modifier on LiveCommandBar to prove `back` never emits malformed `back now`
          // and never rewinds playhead to 0.0!
          await tester.tap(find.byKey(const Key('live_command_now_toggle')));
          await tester.pump();

          await tester.enterText(
            find.byKey(const Key('live_command_input')),
            'back',
          );
          await tester.testTextInput.receiveAction(TextInputAction.done);
          await tester.pump();

          expect(find.text('Executed: back'), findsOneWidget);
          expect(
            controller.hasSessionOverrides,
            isFalse,
            reason: '`back` must return live tracks to the song arrangement',
          );
          expect(
            controller.transport.playheadBeat,
            closeTo(12.0, 1e-6),
            reason:
                '`back` must preserve the current playhead beat instead of rewinding to 0.0',
          );
        },
      );

      testWidgets(
        '2. SPEC.md §16.2: `loop 2..4`, `loop #drop`, and `loop off` override live transport loop with zero .tona mutations',
        (WidgetTester tester) async {
          final bridge = _RecordingNativeBridge(
            responder: (Map<String, dynamic> req) {
              if (req['cmd'] == 'load_script') {
                return _buildSeededLensResponse(
                  req['code'] as String? ?? _kStep4FixtureScript,
                );
              }
              return null;
            },
          );
          addTearDown(bridge.dispose);
          final controller = TonaStudioController(
            bridge: bridge,
            initialScript: _kStep4FixtureScript,
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          controller.loadScript(_kStep4FixtureScript, quantized: false);
          final beforeSource = controller.sourceCode;
          bridge.capturedCommands.clear();

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: Padding(
                  padding: const EdgeInsets.all(12.0),
                  child: LiveCommandBar(controller: controller),
                ),
              ),
            ),
          );
          await tester.pump();

          // 2a: `loop 2..4` -> 1-based bar 2 (`4.0` beats) to bar 4 (`12.0` beats), live-only!
          await tester.enterText(
            find.byKey(const Key('live_command_input')),
            'loop 2..4',
          );
          await tester.testTextInput.receiveAction(TextInputAction.done);
          await tester.pump();

          expect(controller.transport.loopEnabled, isTrue);
          expect(controller.transport.loopStartBeat, closeTo(4.0, 1e-6));
          expect(controller.transport.loopEndBeat, closeTo(12.0, 1e-6));
          expect(controller.sourceCode, equals(beforeSource));

          // 2b: `loop #drop` -> section `#drop` (`16.0..32.0` beats), live-only!
          await tester.enterText(
            find.byKey(const Key('live_command_input')),
            'loop #drop',
          );
          await tester.testTextInput.receiveAction(TextInputAction.done);
          await tester.pump();

          expect(controller.transport.loopEnabled, isTrue);
          expect(controller.transport.loopStartBeat, closeTo(16.0, 1e-6));
          expect(controller.transport.loopEndBeat, closeTo(32.0, 1e-6));
          expect(controller.sourceCode, equals(beforeSource));

          // 2c: `loop off` -> disables live loop without mutating `.tona`!
          await tester.enterText(
            find.byKey(const Key('live_command_input')),
            'loop off',
          );
          await tester.testTextInput.receiveAction(TextInputAction.done);
          await tester.pump();

          expect(controller.transport.loopEnabled, isFalse);
          expect(controller.sourceCode, equals(beforeSource));

          final mutatingCmds =
              bridge.capturedCommands.where((Map<String, Object?> cmd) {
                final c = cmd['cmd'];
                if (c == 'load_script' ||
                    c == 'apply_surgical_edit' ||
                    c == 'apply_workspace_surgical_edit') {
                  return true;
                }
                if (c == 'dispatch_studio_event' && cmd['event'] is Map) {
                  final ev = cmd['event'] as Map<Object?, Object?>;
                  final kind = ev['event_kind']?.toString() ?? '';
                  return kind == 'set_loop_region' || kind == 'toggle_loop';
                }
                return false;
              }).toList();
          expect(
            mutatingCmds,
            isEmpty,
            reason:
                'Live `loop` commands must never edit `.tona` or dispatch file-mutating loop events',
          );
        },
      );

      test(
        '3. SPEC.md §16.2: `go 17.3` parses 1-based bar.beat (66.0 beats, never decimal 65.2) and honors mid-song meter map',
        () {
          const oddMeterScript = '''
bpm: 124
kick = Drum(#kick)

#intro 2bars {
    kick [X _ _ _  X _ _ _]
}

#waltz 2bars {
    kick [X _ _  X _ _]
}

song {
    1: #intro
    3: meter 3/4
    3: #waltz
}
''';
          final bridge = _RecordingNativeBridge(
            responder: (Map<String, dynamic> req) {
              if (req['cmd'] == 'load_script') {
                return _buildSeededLensResponse(
                  req['code'] as String? ?? oddMeterScript,
                );
              }
              return null;
            },
          );
          addTearDown(bridge.dispose);
          final controller = TonaStudioController(
            bridge: bridge,
            initialScript: _kStep4FixtureScript,
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);

          // 3a: Standard 4/4 — `go 17.3` = (17 - 1) * 4 + (3 - 1) = 66.0 beats (NOT (17.3 - 1) * 4 = 65.2!)
          controller.loadScript(_kStep4FixtureScript, quantized: false);
          bridge.capturedCommands.clear();
          controller.postIntent(
            const StudioIntentExecuteLiveCommand(command: 'go 17.3'),
          );
          expect(controller.transport.playheadBeat, closeTo(66.0, 1e-6));
          final seekCmds44 =
              bridge.capturedCommands
                  .where(
                    (Map<String, Object?> c) =>
                        c['cmd'] == 'seek_to_beat' ||
                        c['cmd'] == 'seek_to_beat_warm',
                  )
                  .toList();
          expect(
            seekCmds44,
            hasLength(1),
            reason:
                '`go 17.3` must issue a single authoritative seek with zero double-seek',
          );
          expect(
            (seekCmds44.single['beat'] as num).toDouble(),
            closeTo(66.0, 1e-6),
          );

          // 3b: Mid-song meter change (`1: 4/4`, `3: meter 3/4`):
          // Bars 1..2 = 2 * 4 = 8.0 beats; Bar 3 = 3.0 beats -> Bar 4 Beat 2 (`4.2`) = 8.0 + 3.0 + 1.0 = 12.0 beats!
          controller.loadScript(oddMeterScript, quantized: false);
          controller.postIntent(
            const StudioIntentExecuteLiveCommand(command: 'go 4.2'),
          );
          expect(controller.transport.playheadBeat, closeTo(12.0, 1e-6));
        },
      );

      test(
        '4. SPEC.md §17.1/§18/§19.1: `applyDevicePreset`, `slotIndex == 0` `StudioIntentToggleDeviceBypass`, and `applySidechainRouting` route via Rust SSOT on Native & Web with zero Dart `.tona` string surgery',
        () async {
          final bridge = _RecordingNativeBridge(
            responder: (Map<String, dynamic> req) {
              if (req['cmd'] == 'load_script') {
                return _buildSeededLensResponse(
                  req['code'] as String? ?? _kStep4FixtureScript,
                );
              }
              return null;
            },
          );
          addTearDown(bridge.dispose);
          final controller = TonaStudioController(
            bridge: bridge,
            initialScript: _kStep4FixtureScript,
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          controller.loadScript(_kStep4FixtureScript, quantized: false);
          bridge.capturedCommands.clear();

          // 4a: Native `applyDevicePreset` dispatches `apply_device_preset` surgical command (zero `load_script`)
          final presetApplied = controller.applyDevicePreset(
            trackId: const TrackId(1),
            deviceId: const DeviceId(1),
            slotIndex: 0,
            deviceType: 'PolySynth',
            presetArgs: 'cutoff: 2400hz, res: 0.4',
          );
          expect(presetApplied, isTrue);
          final presetCmds =
              bridge.capturedCommands
                  .where(
                    (Map<String, Object?> c) =>
                        c['cmd'] == 'apply_device_preset',
                  )
                  .toList();
          expect(presetCmds, hasLength(1));
          expect(presetCmds.single['track_name'], equals('lead'));
          expect(presetCmds.single['slot_index'], equals(0));
          expect(presetCmds.single['device_type'], equals('PolySynth'));
          expect(
            presetCmds.single['preset_args'],
            equals('cutoff: 2400hz, res: 0.4'),
          );

          // 4b: Native `StudioIntentToggleDeviceBypass` supports `slotIndex == 0` generator bypass + FX bypass
          final leadDevices =
              controller.store.devicesSlice!.trackDevices
                  .firstWhere(
                    (TrackDevicesEntry t) => t.trackId == const TrackId(1),
                  )
                  .devices;
          final slot0Dev = leadDevices.firstWhere(
            (DeviceEntry d) => d.slotIndex == 0,
          );
          final slot1Dev = leadDevices.firstWhere(
            (DeviceEntry d) => d.slotIndex == 1,
          );

          bridge.capturedCommands.clear();
          controller.applyStudioIntentLocally(
            StudioIntentToggleDeviceBypass(
              trackId: const TrackId(1),
              deviceId: slot0Dev.id,
            ),
          );
          final slot0BypassCmds =
              bridge.capturedCommands
                  .where(
                    (Map<String, Object?> c) =>
                        c['cmd'] == 'toggle_device_bypass',
                  )
                  .toList();
          expect(slot0BypassCmds, hasLength(1));
          expect(slot0BypassCmds.single['track_name'], equals('lead'));
          expect(slot0BypassCmds.single['slot_index'], equals(0));
          expect(slot0BypassCmds.single['bypassed'], isTrue);
          final updatedSlot0 = controller.store.devicesSlice!.trackDevices
              .firstWhere(
                (TrackDevicesEntry t) => t.trackId == const TrackId(1),
              )
              .devices
              .firstWhere((DeviceEntry d) => d.id == slot0Dev.id);
          expect(updatedSlot0.bypassed, isTrue);

          bridge.capturedCommands.clear();
          controller.applyStudioIntentLocally(
            StudioIntentToggleDeviceBypass(
              trackId: const TrackId(1),
              deviceId: slot1Dev.id,
            ),
          );
          final slot1BypassCmds =
              bridge.capturedCommands
                  .where(
                    (Map<String, Object?> c) =>
                        c['cmd'] == 'toggle_device_bypass',
                  )
                  .toList();
          expect(slot1BypassCmds, hasLength(1));
          expect(slot1BypassCmds.single['slot_index'], equals(1));
          expect(slot1BypassCmds.single['effect_id'], equals('reverb'));
          expect(slot1BypassCmds.single['bypassed'], isTrue);

          // 4c: `applySidechainRouting` dispatches `set_sidechain_source` studio event with zero `load_script`
          bridge.capturedCommands.clear();
          controller.applySidechainRouting(
            targetTrack: 'lead',
            sourceTrack: 'kick',
            targetDevice: 'compressor',
          );
          final scCmds =
              bridge.capturedCommands.where((Map<String, Object?> c) {
                if (c['cmd'] != 'dispatch_studio_event' || c['event'] is! Map) {
                  return false;
                }
                final ev = c['event'] as Map<Object?, Object?>;
                return ev['event_kind'] == 'set_sidechain_source';
              }).toList();
          expect(scCmds, hasLength(1));
          final scEvent = scCmds.single['event']! as Map<Object?, Object?>;
          expect(scEvent['target_track'], equals('lead'));
          expect(scEvent['source_track'], equals('kick'));
          expect(scEvent['target_device'], equals('compressor'));

          expect(
            bridge.capturedCommands.where(
              (Map<String, Object?> c) => c['cmd'] == 'load_script',
            ),
            isEmpty,
            reason:
                'Device preset, bypass, and sidechain mutations must never emit unformatted Dart `load_script` string rewrites',
          );

          // 4d: Web `StudioBridgeWeb` transport path dispatches `apply_device_preset` bridge_command & `toggle_device_bypass` intent
          final webMessages = <Map<String, Object?>>[];
          late final HeadlessMessagePipeTransport pipe;
          pipe = HeadlessMessagePipeTransport(
            onPostMessage: (Object msg) {
              final Map<String, Object?> decoded =
                  msg is String
                      ? (jsonDecode(msg) as Map<Object?, Object?>)
                          .cast<String, Object?>()
                      : (msg as Map<Object?, Object?>).cast<String, Object?>();
              webMessages.add(decoded);
              if (decoded['type'] == 'bridge_command' &&
                  decoded['request'] is Map) {
                final req =
                    (decoded['request'] as Map<Object?, Object?>)
                        .cast<String, dynamic>();
                if (req['cmd'] == 'load_script') {
                  pipe.emitFromWorker(<String, Object?>{
                    'type': 'bridge_response',
                    'requestId': decoded['requestId'],
                    'response': _buildSeededLensResponse(
                      req['code'] as String? ?? _kStep4FixtureScript,
                    ),
                  });
                }
              }
            },
          );
          final unboundBridge = TonaRustBridge.open(
            explicitLibraryPath: '/nonexistent/libtonalang_missing.so',
            serverBaseUrl: 'http://127.0.0.1:1',
          );
          addTearDown(unboundBridge.dispose);
          final webController = TonaStudioController(
            bridge: unboundBridge,
            webBridge: StudioBridgeWeb(transport: pipe),
            initialScript: _kStep4FixtureScript,
            initialIsPlaying: false,
          );
          addTearDown(webController.dispose);
          webController.loadScript(_kStep4FixtureScript, quantized: false);
          await Future<void>.delayed(Duration.zero);
          await Future<void>.delayed(Duration.zero);
          webMessages.clear();

          expect(
            webController.applyDevicePreset(
              trackId: const TrackId(1),
              deviceId: const DeviceId(1),
              slotIndex: 0,
              deviceType: 'ElectricPiano',
              presetArgs: 'tine: 0.72, bark: 0.35',
            ),
            isTrue,
          );
          final webSlot0 = webController.store.devicesSlice!.trackDevices
              .firstWhere(
                (TrackDevicesEntry t) => t.trackId == const TrackId(1),
              )
              .devices
              .firstWhere((DeviceEntry d) => d.slotIndex == 0);
          webController.applyStudioIntentLocally(
            StudioIntentToggleDeviceBypass(
              trackId: const TrackId(1),
              deviceId: webSlot0.id,
            ),
          );

          expect(
            webMessages.any(
              (Map<String, Object?> m) =>
                  m['type'] == 'bridge_command' &&
                  (m['request'] as Map<Object?, Object?>?)?['cmd'] ==
                      'apply_device_preset',
            ),
            isTrue,
          );
          expect(
            webMessages.any(
              (Map<String, Object?> m) =>
                  m['type'] == 'client_envelope' &&
                  jsonEncode(m).contains('toggle_device_bypass'),
            ),
            isTrue,
          );
        },
      );
    },
  );
}

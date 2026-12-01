import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_native_executor.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/models/studio_collab_models.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';
import 'package:tona/src/core/view_models/arranger_selection_view_model.dart';
import 'package:tona/src/core/view_models/collab_view_model.dart';
import 'package:tona/src/core/view_models/preferences_view_model.dart';
import 'package:tona/src/features/preferences/studio_export_file_saver.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/visualizers_and_collab/ai_diff_card.dart';

class _CapturingWebAudioDriver extends WebAudioDriver
    implements WebAudioDriverNodeParameterSink {
  final List<(String nodeName, String paramName, double value)> paramCalls =
      <(String, String, double)>[];
  final List<(bool enabled, double frequencyHz, double levelDb)> testToneCalls =
      <(bool, double, double)>[];
  final List<(bool armed, String trackId, String? deviceId)> armInputCalls =
      <(bool, String, String?)>[];
  final List<(String trackId, double startBeat)> startRecordingCalls =
      <(String, double)>[];
  final List<(String trackId, double endBeat)> stopRecordingCalls =
      <(String, double)>[];
  final List<(String sampleName, int wavByteLen, int pcmLen)>
  customSampleCalls = <(String, int, int)>[];
  final List<double> masterVolumeDbCalls = <double>[];

  @override
  void init() {}

  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {}

  @override
  void playDrum(String drumType, {double velocity = 0.85}) {}

  @override
  void setPlaying(bool playing, double bpm) {}

  @override
  void setBpm(double bpm) {}

  @override
  void setFilterCutoff(double hz) {}

  @override
  void setResonance(double q) {}

  @override
  void setMasterVolumeDb(double db) {
    masterVolumeDbCalls.add(db);
  }

  @override
  void setNodeParameter(String nodeName, String paramName, double value) {
    paramCalls.add((nodeName, paramName, value));
  }

  @override
  void setCalibrationTestTone(
    bool enabled, {
    double frequencyHz = 440.0,
    double levelDb = -12.0,
  }) {
    testToneCalls.add((enabled, frequencyHz, levelDb));
  }

  @override
  void armAudioInput(
    bool armed, {
    String trackId = 'master',
    String? deviceId,
  }) {
    armInputCalls.add((armed, trackId, deviceId));
  }

  @override
  void startInputRecording(String trackId, double startBeat) {
    startRecordingCalls.add((trackId, startBeat));
  }

  @override
  void stopInputRecording({String trackId = 'master', double endBeat = 0.0}) {
    stopRecordingCalls.add((trackId, endBeat));
  }

  @override
  void registerCustomSample(
    String sampleName,
    Uint8List wavBytes, {
    Float32List? interleavedPcm,
    int sampleRate = 44100,
    int channels = 1,
  }) {
    customSampleCalls.add((
      sampleName,
      wavBytes.length,
      interleavedPcm?.length ?? 0,
    ));
  }
}

class _CapturingTonaRustBridge implements TonaRustBridge {
  _CapturingTonaRustBridge(this._inner);

  final TonaRustBridge _inner;
  final List<(StudioCommand command, ClientSeq clientSeq, Rev baseRev)>
  postedCommands = <(StudioCommand, ClientSeq, Rev)>[];

  @override
  TonaNativeExecutor get nativeExecutor => _inner.nativeExecutor;

  @override
  String? get activeSessionHash => _inner.activeSessionHash;

  @override
  set activeSessionHash(String? value) => _inner.activeSessionHash = value;

  @override
  void Function(Map<String, dynamic> response)? get onMessage =>
      _inner.onMessage;

  @override
  set onMessage(void Function(Map<String, dynamic> response)? cb) =>
      _inner.onMessage = cb;

  @override
  Stream<ServerEnvelope> get serverEvents => _inner.serverEvents;

  @override
  bool postIntent(
    StudioIntent intent, {
    ClientSeq clientSeq = const ClientSeq(0),
  }) => _inner.postIntent(intent, clientSeq: clientSeq);

  @override
  bool postCommand(
    StudioCommand command, {
    ClientSeq clientSeq = const ClientSeq(0),
    Rev baseRev = const Rev(0),
  }) {
    postedCommands.add((command, clientSeq, baseRev));
    return _inner.postCommand(command, clientSeq: clientSeq, baseRev: baseRev);
  }

  @override
  bool get hasExplicitStorageDir => _inner.hasExplicitStorageDir;

  @override
  bool get hasExplicitServerBaseUrl => _inner.hasExplicitServerBaseUrl;

  @override
  bool get hasExplicitWsBaseUrl => _inner.hasExplicitWsBaseUrl;

  @override
  String get storageDirPath => _inner.storageDirPath;

  @override
  String get serverBaseUrl => _inner.serverBaseUrl;

  @override
  String get wsBaseUrl => _inner.wsBaseUrl;

  @override
  String get authToken => _inner.authToken;

  @override
  void applyCustomServerUrls({
    String? customHttpUrl,
    String? customWsUrl,
    String? authToken,
    bool forceOverrideExplicit = false,
  }) => _inner.applyCustomServerUrls(
    customHttpUrl: customHttpUrl,
    customWsUrl: customWsUrl,
    authToken: authToken,
    forceOverrideExplicit: forceOverrideExplicit,
  );

  @override
  bool get isNativeFfiBound => _inner.isNativeFfiBound;

  @override
  Map<String, dynamic> executeNativeCommandSync(Map<String, dynamic> request) =>
      _inner.executeNativeCommandSync(request);

  @override
  Map<String, dynamic> sendCommand(Map<String, dynamic> payload) =>
      _inner.sendCommand(payload);

  @override
  Map<String, dynamic> dispatchStudioEvent(Map<String, dynamic> eventPayload) =>
      _inner.dispatchStudioEvent(eventPayload);

  @override
  Future<List<ModuleCatalogEntry>> getModuleCatalog() =>
      _inner.getModuleCatalog();

  @override
  Future<Map<String, dynamic>> executeCommand(Map<String, dynamic> request) =>
      _inner.executeCommand(request);

  @override
  void dispose() => _inner.dispose();
}

class _DelayedMemoryPreferencesStorage implements PreferencesStorageAdapter {
  final Map<String, String> _store = <String, String>{};

  @override
  Future<String?> read(String scopeKey) async => _store[scopeKey];

  @override
  Future<void> write(String scopeKey, String content) async {
    await Future<void>.delayed(const Duration(milliseconds: 10));
    _store[scopeKey] = content;
  }

  @override
  Future<void> delete(String scopeKey) async {
    _store.remove(scopeKey);
  }
}

Uint8List _buildMinimalMonoWav16({
  int sampleRate = 44100,
  int numFrames = 2205,
}) {
  final dataBytes = numFrames * 2;
  final totalBytes = 44 + dataBytes;
  final bd = ByteData(totalBytes);
  // "RIFF"
  bd.setUint8(0, 0x52);
  bd.setUint8(1, 0x49);
  bd.setUint8(2, 0x46);
  bd.setUint8(3, 0x46);
  bd.setUint32(4, totalBytes - 8, Endian.little);
  // "WAVE"
  bd.setUint8(8, 0x57);
  bd.setUint8(9, 0x41);
  bd.setUint8(10, 0x56);
  bd.setUint8(11, 0x45);
  // "fmt "
  bd.setUint8(12, 0x66);
  bd.setUint8(13, 0x6D);
  bd.setUint8(14, 0x74);
  bd.setUint8(15, 0x20);
  bd.setUint32(16, 16, Endian.little);
  bd.setUint16(20, 1, Endian.little); // PCM
  bd.setUint16(22, 1, Endian.little); // 1 channel
  bd.setUint32(24, sampleRate, Endian.little);
  bd.setUint32(28, sampleRate * 2, Endian.little);
  bd.setUint16(32, 2, Endian.little);
  bd.setUint16(34, 16, Endian.little);
  // "data"
  bd.setUint8(36, 0x64);
  bd.setUint8(37, 0x61);
  bd.setUint8(38, 0x74);
  bd.setUint8(39, 0x61);
  bd.setUint32(40, dataBytes, Endian.little);
  for (int i = 0; i < numFrames; i++) {
    final sample = (i % 32 < 16) ? 12000 : -12000;
    bd.setInt16(44 + i * 2, sample, Endian.little);
  }
  return bd.buffer.asUint8List();
}

const String _kM25StarterScript = '''
bpm: 128
root: C3
scale: #minor

lead = PolySynth(waveform: #saw, cutoff: 1200hz, res: 0.35, drive: 0.25)
    .reverb(mix: 0.30, decay: 2.0s)
bass = PolySynth(waveform: #square, cutoff: 320hz, res: 0.20)

#intro 4bars {
    lead [C4 E4 G4 B4]
    bass [C2 _ G1 _]
}

#drop 4bars {
    lead [E4 G4 B4 D5]
    bass [E2 G1 B1 D2]
}

song {
    1 #intro  dur: 4bars
    5 #drop   dur: 4bars
    lead.gain  1: 0.80  5: 0.90
}
''';

Directory _createTargetScratchDir(String label) {
  final root = Directory('../target/m25_4_dart_test_scratch');
  if (!root.existsSync()) {
    root.createSync(recursive: true);
  }
  final dir = Directory(
    '${root.path}/${label}_${DateTime.now().microsecondsSinceEpoch}',
  )..createSync(recursive: true);
  return dir;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  tearDownAll(() {
    final root = Directory('../target/m25_4_dart_test_scratch');
    if (root.existsSync()) {
      root.deleteSync(recursive: true);
    }
  });

  group(
    'M25.4: Controller Intents, Automation Target Mapping, Save/Sample/Audio Wiring, & Session/Agent Staging',
    () {
      test(
        '1. All 11 previously black-holed clip & mixer StudioIntents mutate controller state and .tona source via postIntent / selection actions',
        () {
          final storageDir = _createTargetScratchDir('intents_11');
          final audio = _CapturingWebAudioDriver();
          final bridge = TonaRustBridge.open(storageDirPath: storageDir.path);
          final controller = TonaStudioController(
            bridge: bridge,
            webAudioDriver: audio,
            initialScript: _kM25StarterScript,
            initialIsPlaying: false,
          );
          addTearDown(() {
            controller.dispose();
            if (storageDir.existsSync()) {
              storageDir.deleteSync(recursive: true);
            }
          });

          controller.loadScript(_kM25StarterScript, quantized: false);

          // 1-5: Mixer StudioIntents (Volume dB, Pan, Mute, Solo, Arm)
          controller.postIntent(
            const StudioIntentSetTrackVolumeDb(
              trackId: TrackId(1),
              volume: Db(-6.5),
            ),
          );
          expect(
            controller.arrangementTrackStrips.first.volumeDb,
            closeTo(-6.5, 0.05),
          );
          expect(controller.sourceCode, contains('mix {'));
          expect(controller.sourceCode, contains('-6.5'));

          controller.postIntent(
            const StudioIntentSetTrackPan(trackId: TrackId(1), pan: Pan(0.35)),
          );
          expect(
            controller.arrangementTrackStrips.first.pan,
            closeTo(0.35, 0.02),
          );
          expect(controller.sourceCode, contains('0.35'));

          controller.postIntent(
            const StudioIntentToggleTrackMute(trackId: TrackId(1)),
          );
          expect(controller.arrangementTrackStrips.first.isMuted, isTrue);
          expect(controller.sourceCode, contains('mute'));

          controller.postIntent(
            const StudioIntentToggleTrackMute(trackId: TrackId(1)),
          );
          expect(controller.arrangementTrackStrips.first.isMuted, isFalse);

          controller.postIntent(
            const StudioIntentToggleTrackSolo(trackId: TrackId(2)),
          );
          expect(controller.arrangementTrackStrips[1].isSoloed, isTrue);
          expect(controller.store.tracksMixerSlice!.tracks[1].soloed, isTrue);

          controller.postIntent(
            const StudioIntentToggleTrackArm(trackId: TrackId(1)),
          );
          expect(controller.arrangementTrackStrips.first.isArmed, isTrue);
          expect(controller.store.tracksMixerSlice!.tracks.first.armed, isTrue);
          expect(audio.armInputCalls, isNotEmpty);
          expect(audio.armInputCalls.last.$1, isTrue);
          expect(audio.armInputCalls.last.$2, equals('lead'));

          // 6-11: Clip StudioIntents (Split, Duplicate, Move, TrimStart, TrimEnd, SlipContent)
          final selection = ArrangerSelectionViewModel(
            store: controller.store,
            dispatchIntent: controller.postIntent,
            dispatchStudioEvent: controller.dispatchStudioEvent,
            dispatchCommand: (_) {},
          );
          addTearDown(selection.dispose);

          final initialLeadClips =
              controller.store.arrangementSlice!.clips
                  .where((c) => c.trackId == const TrackId(1))
                  .toList();
          expect(initialLeadClips, isNotEmpty);

          // Split via selection.splitSelectedClips -> StudioIntentSplitClip
          selection.selectClip(initialLeadClips.first.id);
          final didSplit = selection.splitSelectedClips(
            splitAt: const Beat(8.0),
          );
          expect(didSplit, isTrue);
          final afterSplitClips =
              controller.store.arrangementSlice!.clips
                  .where((c) => c.trackId == const TrackId(1))
                  .toList();
          expect(afterSplitClips.length, greaterThan(initialLeadClips.length));

          // Duplicate via selection.duplicateSelectedClips -> StudioIntentDuplicateClip
          final countBeforeDup = afterSplitClips.length;
          selection.selectClip(afterSplitClips.first.id);
          final didDup = selection.duplicateSelectedClips(
            targetStart: const Beat(36.0),
          );
          expect(didDup, isTrue);
          final afterDupClips =
              controller.store.arrangementSlice!.clips
                  .where((c) => c.trackId == const TrackId(1))
                  .toList();
          expect(afterDupClips.length, greaterThan(countBeforeDup));

          // Move via postIntent(StudioIntentMoveClip)
          final targetMoveClip = afterDupClips.last;
          controller.postIntent(
            StudioIntentMoveClip(
              trackId: const TrackId(1),
              clipId: targetMoveClip.id,
              newStart: const Beat(44.0),
            ),
          );
          final movedClip =
              controller.store.arrangementSlice!.clips
                  .where((c) => c.trackId == const TrackId(1))
                  .last;
          expect(movedClip.start.value, closeTo(44.0, 1e-3));

          // TrimStart via postIntent(StudioIntentTrimClipStart)
          final durBeforeTrimStart = movedClip.duration.value;
          controller.postIntent(
            StudioIntentTrimClipStart(
              trackId: const TrackId(1),
              clipId: movedClip.id,
              newStart: const Beat(46.0),
            ),
          );
          final afterTrimStart =
              controller.store.arrangementSlice!.clips
                  .where((c) => c.trackId == const TrackId(1))
                  .last;
          expect(afterTrimStart.start.value, closeTo(46.0, 1e-3));
          expect(
            afterTrimStart.duration.value,
            closeTo(durBeforeTrimStart - 2.0, 1e-3),
          );

          // TrimEnd via postIntent(StudioIntentTrimClipEnd)
          controller.postIntent(
            StudioIntentTrimClipEnd(
              trackId: const TrackId(1),
              clipId: afterTrimStart.id,
              newEnd: const Beat(52.0),
            ),
          );
          final afterTrimEnd =
              controller.store.arrangementSlice!.clips
                  .where((c) => c.trackId == const TrackId(1))
                  .last;
          expect(afterTrimEnd.duration.value, closeTo(6.0, 1e-3));

          // SlipClipContent via postIntent(StudioIntentSlipClipContent)
          controller.postIntent(
            StudioIntentSlipClipContent(
              trackId: const TrackId(1),
              clipId: afterTrimEnd.id,
              offset: const Beat(3.5),
            ),
          );
          final afterSlip =
              controller.store.arrangementSlice!.clips
                  .where((c) => c.trackId == const TrackId(1))
                  .last;
          expect(afterSlip.slipOffset.value, closeTo(3.5, 1e-3));
        },
      );

      test(
        '2. Automation lane target mapping resolves Cutoff, Resonance, Pan, Drive, Reverb Mix, and Master Tempo without overwriting <track>.gain, and launchClipSlot restores WebAudio unmute & section-beat match',
        () {
          final storageDir = _createTargetScratchDir('automation_targets');
          final audio = _CapturingWebAudioDriver();
          final bridge = TonaRustBridge.open(storageDirPath: storageDir.path);
          final controller = TonaStudioController(
            bridge: bridge,
            webAudioDriver: audio,
            initialScript: _kM25StarterScript,
            initialIsPlaying: false,
          );
          addTearDown(() {
            controller.dispose();
            if (storageDir.existsSync()) {
              storageDir.deleteSync(recursive: true);
            }
          });

          controller.loadScript(_kM25StarterScript, quantized: false);
          expect(controller.sourceCode, contains('lead.gain'));

          // Cutoff (lane 0 -> 'lead.cutoff')
          controller.postIntent(
            const StudioIntentUpsertAutomationPoint(
              trackId: TrackId(1),
              laneId: 0,
              position: Beat(4.0),
              value: 0.75,
            ),
          );
          // Resonance (lane 1 -> 'lead.res')
          controller.postIntent(
            const StudioIntentUpsertAutomationPoint(
              trackId: TrackId(1),
              laneId: 1,
              position: Beat(8.0),
              value: 0.60,
            ),
          );
          // Pan (lane 3 -> 'lead.pan')
          controller.postIntent(
            const StudioIntentUpsertAutomationPoint(
              trackId: TrackId(1),
              laneId: 3,
              position: Beat(12.0),
              value: 0.25,
            ),
          );
          // Master Tempo (lane 6 -> 'bpm')
          controller.postIntent(
            const StudioIntentUpsertAutomationPoint(
              trackId: TrackId(1),
              laneId: 6,
              position: Beat(8.0),
              value: 140.0,
            ),
          );

          final autoEvents =
              controller.studioEventLog
                  .where((e) => e['event_kind'] == 'upsert_automation_point')
                  .toList();
          expect(
            autoEvents.map((e) => e['target']).toList(),
            equals(<String>['lead.cutoff', 'lead.res', 'lead.pan', 'bpm']),
          );
          expect(controller.sourceCode, contains('lead.cutoff'));
          expect(controller.sourceCode, contains('lead.res'));
          expect(controller.sourceCode, contains('lead.pan'));
          expect(controller.sourceCode, contains('bpm'));
          // Pre-existing lead.gain automation lane must remain intact and never be overwritten!
          expect(controller.sourceCode, contains('lead.gain'));
          expect(controller.sourceCode, contains('0.8'));

          // MoveAutomationPoint and SetAutomationCurve also preserve canonical target
          controller.postIntent(
            const StudioIntentMoveAutomationPoint(
              trackId: TrackId(1),
              laneId: 0,
              pointIndex: 0,
              newPosition: Beat(4.0),
              newValue: 0.85,
            ),
          );
          controller.postIntent(
            const StudioIntentSetAutomationCurve(
              trackId: TrackId(1),
              laneId: 1,
              segmentIndex: 0,
              curveType: '#exp',
              tension: 0.3,
            ),
          );
          final trailingTargets =
              controller.studioEventLog
                  .where((e) => e['event_kind'] == 'upsert_automation_point')
                  .skip(4)
                  .map((e) => e['target'])
                  .toList();
          expect(trailingTargets, equals(<String>['lead.cutoff']));
          expect(
            controller.studioEventLog.any(
              (e) => e['event_kind'] == 'set_automation_curve',
            ),
            isTrue,
          );

          // Live Scene Launcher: stop track -> muted=1.0; relaunch slot 1 (#drop at beat 16) -> muted=0.0 & matches #drop clip even when track has 1 clip at beat 16!
          controller.arranger.clearPendingClipUndo();
          controller.arranger.restoreClipsSnapshot(
            <String, List<ArrangementClipBlock>>{
              'bass': <ArrangementClipBlock>[
                const ArrangementClipBlock(
                  clipId: 'bass_drop_only',
                  trackId: 'bass',
                  label: 'bass_drop',
                  startBeat: 16.0,
                  lengthBeats: 16.0,
                  durationBeats: 16.0,
                ),
              ],
            },
          );
          controller.postIntent(
            const StudioIntentStopClipTrack(trackId: TrackId(2)),
          );
          expect(
            audio.paramCalls
                .where((c) => c.$1 == 'bass' && c.$2 == 'muted')
                .last
                .$3,
            equals(1.0),
          );

          // Relaunch slotIndex=1 (#drop starts at beat 16.0 -> matches bass_drop_only by section beat span even though clips.length == 1!)
          controller.postIntent(
            const StudioIntentLaunchClipSlot(trackId: TrackId(2), slotIndex: 1),
          );
          expect(
            audio.paramCalls
                .where((c) => c.$1 == 'bass' && c.$2 == 'muted')
                .last
                .$3,
            equals(0.0),
          );
          expect(controller.arranger.activeClipId, equals('bass_drop_only'));
        },
      );

      test(
        '3. Durable saveProject(), !kIsWeb uploadAndLoadSampleFile, test-tone/take-recording/configureAudioEngine, zoomController sync, canonical [x(3, 8)], & lane formatScript()',
        () async {
          final storageDir = _createTargetScratchDir('save_sample_zoom_fmt');
          final audio = _CapturingWebAudioDriver();
          final bridge = _CapturingTonaRustBridge(
            TonaRustBridge.open(storageDirPath: storageDir.path),
          );
          final controller = TonaStudioController(
            bridge: bridge,
            webAudioDriver: audio,
            initialScript: _kM25StarterScript,
            initialIsPlaying: false,
          );
          addTearDown(() {
            StudioExportFileSaver.clearHistoryForTesting();
            controller.dispose();
            if (storageDir.existsSync()) {
              storageDir.deleteSync(recursive: true);
            }
          });

          // Mark dirty/offlinePending then verify saveProject() persists and restores clean SaveStateSavedLocal
          controller.updateSaveState(
            const SaveState.offlinePending(rev: 2, outboxCount: 3),
          );
          expect(controller.saveState, isA<SaveStateOfflinePending>());
          await controller.saveProject('Manual Cmd+S Save');
          expect(controller.saveState, isA<SaveStateSavedLocal>());
          expect(
            controller.collab.jjSnapshots.any(
              (s) => s.description == 'Manual Cmd+S Save',
            ),
            isTrue,
          );

          // Native !kIsWeb uploadAndLoadSampleFile completes via filePickerOverrideForTesting without hanging
          final wavBytes = _buildMinimalMonoWav16();
          StudioExportFileSaver.filePickerOverrideForTesting = (
            String accept,
          ) async {
            return PickedStudioFile(name: 'custom_kick.wav', bytes: wavBytes);
          };
          final importedName = await controller
              .uploadAndLoadSampleFile(spawnIfNone: true)
              .timeout(const Duration(seconds: 5));
          expect(importedName, equals('custom_kick.wav'));
          expect(audio.customSampleCalls, isNotEmpty);
          expect(audio.customSampleCalls.last.$1, equals('custom_kick.wav'));
          expect(audio.customSampleCalls.last.$2, equals(wavBytes.length));
          expect(audio.customSampleCalls.last.$3, greaterThan(0));

          // Calibration test tone, synchronous pre-await configureAudioEngine, StudioCommandUpdatePreferences forwarding, & post-dispose safety
          controller.preferencesViewModel.playCalibrationTestTone(
            frequencyHz: 880.0,
            levelDb: -9.0,
          );
          expect(audio.testToneCalls.last, equals((true, 880.0, -9.0)));
          controller.preferencesViewModel.stopCalibrationTestTone();
          expect(audio.testToneCalls.last.$1, isFalse);

          final prePrefsCmdCount =
              bridge.postedCommands
                  .where((c) => c.$1 is StudioCommandUpdatePreferences)
                  .length;
          final preAudioCfgEventCount =
              controller.studioEventLog
                  .where((e) => e['event_kind'] == 'configure_audio_device')
                  .length;
          final audioCfgFuture = controller.preferencesViewModel
              .configureAudioEngine(
                outputDeviceId: 'usb_dac_out',
                inputDeviceId: 'usb_mic_in',
                sampleRate: 96000,
                bufferSize: 256,
                masterMonitorTrimDb: -4.5,
                enabledOutputChannels: const <bool>[true, true, false, false],
                exclusiveMode: false,
              );
          // Must take effect SYNCHRONOUSLY before awaiting audioCfgFuture (covering all unawaited UI callers!)
          expect(
            controller.studioEventLog
                .where((e) => e['event_kind'] == 'configure_audio_device')
                .length,
            equals(preAudioCfgEventCount + 1),
          );
          final audioCfgEvent =
              controller.studioEventLog
                  .where((e) => e['event_kind'] == 'configure_audio_device')
                  .last;
          expect(audioCfgEvent['output_device_id'], equals('usb_dac_out'));
          expect(audioCfgEvent['input_device_id'], equals('usb_mic_in'));
          expect(audioCfgEvent['sample_rate'], equals(96000));
          expect(audioCfgEvent['buffer_size'], equals(256));
          expect(
            controller.studioEventLog
                .where((e) => e['event_kind'] == 'set_exclusive_audio_mode')
                .last['exclusive_mode'],
            isFalse,
          );
          expect(audio.masterVolumeDbCalls.last, closeTo(-4.5, 1e-6));
          expect(
            controller.preferencesViewModel.preferences.audio.sampleRate,
            equals(96000),
          );
          expect(
            controller.preferencesViewModel.preferences.audio.bufferSize,
            equals(256),
          );
          expect(
            controller.preferencesViewModel.preferences.audio.exclusiveMode,
            isFalse,
          );
          expect(
            controller
                .preferencesViewModel
                .preferences
                .device
                .audioOutputDeviceId,
            equals('usb_dac_out'),
          );
          final postAudioPrefsCmds =
              bridge.postedCommands
                  .where((c) => c.$1 is StudioCommandUpdatePreferences)
                  .toList();
          expect(postAudioPrefsCmds.length, equals(prePrefsCmdCount + 1));
          final audioCmdJson =
              jsonDecode(
                    (postAudioPrefsCmds.last.$1
                            as StudioCommandUpdatePreferences)
                        .preferencesJson,
                  )
                  as Map<String, dynamic>;
          expect(
            (audioCmdJson['audio'] as Map<String, dynamic>)['sample_rate'],
            equals(96000),
          );
          expect(
            (audioCmdJson['audio'] as Map<String, dynamic>)['buffer_size'],
            equals(256),
          );
          expect(
            (audioCmdJson['audio'] as Map<String, dynamic>)['exclusive_mode'],
            isFalse,
          );
          await audioCfgFuture;
          // No duplicate StudioCommandUpdatePreferences after async store write settles
          expect(
            bridge.postedCommands
                .where((c) => c.$1 is StudioCommandUpdatePreferences)
                .length,
            equals(prePrefsCmdCount + 1),
          );

          // controller.updatePreferences forwards StudioCommandUpdatePreferences once without double-posting on async save_preferences
          controller.updatePreferences(
            controller.preferences.copyWith(
              theme: controller.preferences.theme.copyWith(
                themePreset: StudioThemePreset.cyberpunkSynthwave,
              ),
            ),
          );
          expect(
            bridge.postedCommands
                .where((c) => c.$1 is StudioCommandUpdatePreferences)
                .length,
            equals(prePrefsCmdCount + 2),
          );
          final updatePrefsCmd =
              bridge.postedCommands
                      .where((c) => c.$1 is StudioCommandUpdatePreferences)
                      .last
                      .$1
                  as StudioCommandUpdatePreferences;
          final updatePrefsDecoded =
              jsonDecode(updatePrefsCmd.preferencesJson)
                  as Map<String, dynamic>;
          expect(
            (updatePrefsDecoded['theme']
                as Map<String, dynamic>)['theme_preset'],
            equals('cyberpunkSynthwave'),
          );
          await Future<void>.delayed(const Duration(milliseconds: 25));
          final savePrefEvent =
              controller.studioEventLog
                  .where((e) => e['event_kind'] == 'save_preferences')
                  .last;
          expect(
            savePrefEvent.containsKey('_command_already_forwarded'),
            isFalse,
          );
          expect(
            bridge.postedCommands
                .where((c) => c.$1 is StudioCommandUpdatePreferences)
                .length,
            equals(prePrefsCmdCount + 2),
          );

          // Standalone save_preferences event also forwards StudioCommandUpdatePreferences
          controller.dispatchStudioEvent(<String, dynamic>{
            'event_kind': 'save_preferences',
            'preferences_json': jsonEncode(controller.preferences.toJson()),
          });
          expect(
            bridge.postedCommands
                .where((c) => c.$1 is StudioCommandUpdatePreferences)
                .length,
            equals(prePrefsCmdCount + 3),
          );

          // Post-dispose safety across configureAudioEngine, setTheme, setHighContrastOledMode, & updateEditorPreferences
          PreferencesViewModel buildDisposablePrefsVm() => PreferencesViewModel(
            store: StudioStore(),
            preferencesStore: StudioPreferencesStore(
              storage: _DelayedMemoryPreferencesStorage(),
            ),
            dispatchIntent: (_, {clientSeq}) => true,
            dispatchStudioEvent: (_) {},
            dispatchCommand: (_) {},
          );
          final isolatedAudioVm = buildDisposablePrefsVm();
          var postDisposeListenerCount = 0;
          isolatedAudioVm.addListener(() => postDisposeListenerCount++);
          final inFlightAudio = isolatedAudioVm.configureAudioEngine(
            sampleRate: 44100,
            bufferSize: 512,
          );
          expect(postDisposeListenerCount, equals(1));
          isolatedAudioVm.dispose();
          await inFlightAudio;
          expect(postDisposeListenerCount, equals(1));

          final isolatedThemeVm = buildDisposablePrefsVm();
          final inFlightTheme = isolatedThemeVm.setTheme(
            StudioThemeMode.abletonDark,
          );
          final inFlightOled = isolatedThemeVm.setHighContrastOledMode(true);
          isolatedThemeVm.dispose();
          await Future.wait(<Future<void>>[inFlightTheme, inFlightOled]);

          final isolatedEditorVm = buildDisposablePrefsVm();
          final inFlightEditor = isolatedEditorVm.updateEditorPreferences(
            fontSize: 16.0,
            minimap: false,
          );
          isolatedEditorVm.dispose();
          await inFlightEditor;

          controller.seekToBeat(4.0);
          controller.dispatchStudioEvent(const <String, dynamic>{
            'event_kind': 'start_take_recording',
            'track_id': 'lead',
          });
          expect(audio.startRecordingCalls.last, equals(('lead', 4.0)));
          controller.seekToBeat(8.0);
          controller.dispatchStudioEvent(const <String, dynamic>{
            'event_kind': 'stop_take_recording',
            'track_id': 'lead',
          });
          expect(audio.stopRecordingCalls.last, equals(('lead', 8.0)));

          // zoomController <-> arranger.pxPerBeat bidirectional sync
          controller.zoomController.zoomHorizontalAtCursor(
            cursorPixelX: 0.0,
            scaleFactor: 1.5, // 80.0 * 1.5 = 120.0
          );
          expect(controller.arranger.pxPerBeat, closeTo(120.0, 1e-3));
          controller.arranger.setPxPerBeat(64.0);
          expect(controller.zoomController.pixelsPerBeat, closeTo(64.0, 1e-3));

          // Canonical [x(3, 8)] completion item (never .euclid(3, 8))
          final instantLabels =
              TonaStudioControllerDelegates.computeInstantCompletions(
                'clap ',
                5,
              ).map((c) => c.label).toList();
          expect(instantLabels, contains('[x(3, 8)]'));
          expect(instantLabels, isNot(contains('.euclid(3, 8)')));

          // Lane formatScript() updates tracks/lead.tona immediately instead of pinning stale pre-format snapshot
          controller.loadScript(_kM25StarterScript, quantized: false);
          controller.spawnTrackFile('tracks/lead.tona');
          controller.selectTrackFile('tracks/lead.tona');
          controller.updateActiveFileSourceCode(
            'lead=PolySynth(waveform:#saw,cutoff:1500hz,res:0.4)\n',
            quantized: false,
          );
          expect(controller.activeFileSourceCode, contains('lead=PolySynth('));
          controller.formatScript();
          expect(
            controller.trackFileSource('tracks/lead.tona'),
            contains('lead = PolySynth('),
          );
        },
      );

      test(
        '4. #s=<hash> session slug isolation, clickable HTTP deep-link share URLs, customServerUrl, Agent Stop cancellation, & staged ProposedAgentPatch without auto-overwriting sourceCode',
        () async {
          final storageDir = _createTargetScratchDir('session_and_agent');
          final bridge = TonaRustBridge.open(storageDirPath: storageDir.path);
          final controller = TonaStudioController(
            bridge: bridge,
            initialScript: _kM25StarterScript,
            initialIsPlaying: false,
          );
          addTearDown(() {
            controller.dispose();
            if (storageDir.existsSync()) {
              storageDir.deleteSync(recursive: true);
            }
          });

          // Fresh random session hashes: never hardcoded 'live8f4a2c1e' and distinct across instances
          expect(controller.collab.sessionHash, isNot(equals('live8f4a2c1e')));
          final secondCollab = CollabViewModel(
            store: StudioStore(),
            dispatchIntent: (_, {clientSeq}) => true,
            dispatchStudioEvent: (_) {},
            dispatchCommand: (_) {},
          );
          addTearDown(secondCollab.dispose);
          expect(secondCollab.sessionHash, isNot(equals('live8f4a2c1e')));
          expect(
            secondCollab.sessionHash,
            isNot(equals(controller.collab.sessionHash)),
          );

          // applyStartupDeepLinkUri extracts #s=<hash> and buildCurrentDeepLink emits clickable http(s)://.../#s=<hash> URL
          await controller.applyStartupDeepLinkUri(
            Uri.parse(
              'https://studio.tona.example:8443/#s=jam_room_99a&beat=8.0',
            ),
          );
          expect(controller.collab.sessionHash, equals('jam_room_99a'));
          expect(controller.bridge.activeSessionHash, equals('jam_room_99a'));

          final webShareUri =
              controller
                  .buildCurrentDeepLink(
                    webUriOverride: Uri.parse(
                      'https://studio.tona.example:8443/',
                    ),
                  )
                  .toUriString();
          expect(
            webShareUri,
            startsWith('https://studio.tona.example:8443/#s=jam_room_99a'),
          );
          expect(webShareUri, isNot(contains('live8f4a2c1e')));
          expect(webShareUri, isNot(startsWith('tona://')));
          expect(AppConstants.defaultServerPort, equals(8089));

          // Custom remote server URLs in preferences propagate to TonaRustBridge
          controller.updatePreferences(
            controller.preferences.copyWith(
              collab: controller.preferences.collab.copyWith(
                backendMode: StudioBackendMode.customRemoteServer,
                customServerHttpUrl: 'https://collab.tona.example:9443',
                customServerWsUrl: 'wss://collab.tona.example:9443',
              ),
            ),
          );
          expect(
            controller.bridge.serverBaseUrl,
            equals('https://collab.tona.example:9443'),
          );
          expect(
            controller.bridge.wsBaseUrl,
            equals('wss://collab.tona.example:9443'),
          );

          // Agent cancellation: cancelActiveAgentTurn() suppresses in-flight response completely
          final baselineSource = controller.sourceCode;
          final pendingResponse = Completer<Map<String, dynamic>>();
          Map<String, dynamic>? capturedRequest;
          final cancelledFuture = controller.submitAgentPromptVerified(
            'Add an arpeggiated pluck',
            transportOverride: (Map<String, dynamic> req) {
              capturedRequest = req;
              return pendingResponse.future;
            },
          );
          expect(capturedRequest, isNotNull);
          expect(capturedRequest!['session_id'], equals('jam_room_99a'));
          expect(capturedRequest!.containsKey('session_hash'), isFalse);
          expect(capturedRequest!.containsKey('endpoint_url'), isFalse);
          expect(capturedRequest!.containsKey('model'), isFalse);

          controller.cancelActiveAgentTurn();
          pendingResponse.complete(<String, dynamic>{
            'status': 'agent_reply',
            'reply': 'Added pluck track',
            'proposed_code':
                '$baselineSource\npluck = PolySynth(waveform: #triangle)\n',
          });
          final cancelledResult = await cancelledFuture;
          expect(cancelledResult.proposedPatches, isEmpty);
          expect(controller.sourceCode, equals(baselineSource));
          expect(controller.stagedAgentPatches, isEmpty);

          // Non-cancelled response with proposed_code synthesizes a staged ProposedAgentPatch WITHOUT auto-overwriting sourceCode
          final proposedCandidate =
              '$baselineSource\npad = PolySynth(waveform: #sine, cutoff: 900hz)\n';
          final stagedResult = await controller.submitAgentPromptVerified(
            'Add warm pad layer',
            transportOverride:
                (_) async => <String, dynamic>{
                  'status': 'agent_reply',
                  'reply': 'Proposed warm sine pad',
                  'proposed_code': proposedCandidate,
                },
          );
          expect(stagedResult.isError, isFalse);
          expect(stagedResult.proposedPatches, hasLength(1));
          expect(
            stagedResult.proposedPatches.single.formattedSource,
            equals(proposedCandidate),
          );
          expect(
            stagedResult.proposedPatches.single.unifiedDiff,
            contains('+pad = PolySynth('),
          );
          // Must NOT overwrite sourceCode before user clicks Audition or Apply!
          expect(controller.sourceCode, equals(baselineSource));
          expect(controller.stagedAgentPatches, hasLength(1));
        },
      );
    },
  );
}

import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:tona/src/core/bridge/sample_waveform_decoder.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver_stub.dart';
import 'package:tona/src/core/models/studio_collab_models.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';
import 'package:tona/src/core/view_models/collab_view_model.dart';
import 'package:tona/src/core/view_models/preferences_view_model.dart';
import 'package:tona/src/features/preferences/preferences_modal.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/hardware_device_rack_strip.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart'
    show TonaLiveStudioApp;

import 'test_font_loader.dart';
import 'm40_8c_cross_track_seams_test_harness.dart';

void main() {
  setUpAll(() async => loadRealTestFonts());
  group('M40.8c — Cross-Track Seam Closure', () {
    test(
      '3. [P1-1] Zero HTTP /samples/ 404 fetches on audio/consolidated/, audio/comp/, audio/silence_clip.wav, & solo CAS custom samples',
      () async {
        const localPaths = <String>[
          'audio/consolidated/lead_merged.wav',
          '/audio/consolidated/lead_merged.wav',
          'audio/comp/vox_comp1.wav',
          '/audio/comp/vox_comp1.wav',
          'audio/silence_clip.wav',
          '/audio/silence_clip.wav',
        ];
        for (final path in localPaths) {
          expect(
            isLocalCasOrRecordedSamplePath(path),
            isTrue,
            reason: '$path must be local CAS/recorded',
          );
          expect(
            SampleWaveformDecoder.resolveWebFetchUrl(path),
            isNull,
            reason: '$path must never hit /samples/',
          );
        }
        // [R2-B1] Bare non-file tokens like 'take1' return '' / null, while built-in audio extensions resolve cleanly.
        expect(resolveBuiltinSampleWebUrl('take1'), equals(''));
        expect(resolveBuiltinSampleWebUrl('take2'), equals(''));
        expect(SampleWaveformDecoder.resolveWebFetchUrl('take1'), isNull);
        expect(
          resolveBuiltinSampleWebUrl('amen.wav'),
          equals('/samples/amen.wav'),
        );
        for (final ext in const <String>[
          '.WAV',
          '.flac',
          '.ogg',
          '.mp3',
          '.aiff',
          '.aif',
          '.m4a',
        ]) {
          expect(
            resolveBuiltinSampleWebUrl('loop$ext'),
            equals('/samples/loop$ext'),
          );
        }
        expect(
          SampleWaveformDecoder.resolveWebFetchUrl('assets/samples/amen.wav'),
          equals('/samples/amen.wav'),
        );

        final soloCustomSha = '9' * 64;
        final transport = InMemoryWorkerTransport(
          onCommand: (Map<String, Object?> req) {
            final cmd = req['cmd']?.toString() ?? '';
            if (cmd == 'load_custom_sample_wav') {
              return <String, Object?>{
                'status': 'sample_loaded',
                'sha256_hex': soloCustomSha,
              };
            }
            return const <String, Object?>{'status': 'ok'};
          },
        );
        final wb = StudioBridgeWeb(
          transport: transport,
          projectId: 'default_project',
        );
        final ctrl = makeWebWorkerController(webBridge: wb);
        addTearDown(ctrl.dispose);
        expect(ctrl.hasActiveCollabSampleSyncSession, isFalse);

        // Drop a custom sample in SOLO mode: sha256_hex MUST be recorded in collabSampleCasRefs with ZERO remote uploads!
        final wavBytes = buildPcm16MonoWav(frames: 4410);
        await ctrl.placeDroppedAudioFilesOnTimeline(
          files: <OsDroppedAudioFile>[
            OsDroppedAudioFile(fileName: 'solo_guitar.wav', bytes: wavBytes),
          ],
          dropBeat: 0.0,
        );
        expect(
          ctrl.collabSampleCasRefs['solo_guitar.wav'],
          equals(soloCustomSha),
        );
        expect(
          transport.outbound.where(
            (m) => m['type'] == 'upload_collab_sample_cas',
          ),
          isEmpty,
        );
        expect(ctrl.isLocalOrSessionCasSample('solo_guitar.wav'), isTrue);
        expect(
          ctrl.isLocalOrSessionCasSample('samples/solo_guitar.wav'),
          isTrue,
        );
        expect(ctrl.resolveSamplePyramidWebFetchUrl('solo_guitar.wav'), isNull);
        expect(
          ctrl.resolveSamplePyramidWebFetchUrl('samples/solo_guitar.wav'),
          isNull,
        );
        expect(
          ctrl.resolveSamplePyramidWebFetchUrl('audio/consolidated/stem1.wav'),
          isNull,
        );
        expect(
          ctrl.resolveSamplePyramidWebFetchUrl('audio/silence_clip.wav'),
          isNull,
        );
        expect(ctrl.resolveSamplePyramidWebFetchUrl('take1'), isNull);

        // Native loadScript inserts synthetic sha256(path) placeholders for string literals:
        // built-in samples MUST skip placeholder hashes and still resolve to '/samples/<name>'!
        final nativeDir = Directory.systemTemp.createTempSync(
          'm40_8c_builtin_',
        );
        addTearDown(() {
          if (nativeDir.existsSync()) nativeDir.deleteSync(recursive: true);
        });
        final nativeCtrl = makeNativeController(storageDir: nativeDir);
        addTearDown(nativeCtrl.dispose);
        nativeCtrl.loadScript(
          'bpm: 120\ndrums = Sample("assets/samples/amen.wav")\n',
        );
        expect(
          nativeCtrl.resolveSamplePyramidWebFetchUrl('amen.wav'),
          equals('/samples/amen.wav'),
        );
        expect(
          nativeCtrl.resolveSamplePyramidWebFetchUrl('assets/samples/amen.wav'),
          equals('/samples/amen.wav'),
        );
        nativeCtrl.loadScript(
          'bpm: 120\nbrk = Sample("drum_break_120bpm.wav")\n',
        );
        expect(
          nativeCtrl.resolveSamplePyramidWebFetchUrl('drum_break_120bpm.wav'),
          equals('/samples/drum_break_120bpm.wav'),
        );

        // Intercept HTTP globally: pyramid placement + getWaveformPeaksForSample + fetchSampleWaveformPeaks -> 0 HTTP requests!
        final requestedUris = <Uri>[];
        final mockHttp = MockClient((http.Request req) async {
          requestedUris.add(req.url);
          return http.Response('Not Found', 404);
        });
        await http.runWithClient(() async {
          ctrl.placeBrowserSampleOnTimeline(
            samplePath: 'audio/consolidated/stem1.wav',
            dropBeat: 0.0,
          );
          ctrl.placeBrowserSampleOnTimeline(
            samplePath: 'audio/silence_clip.wav',
            dropBeat: 4.0,
          );
          ctrl.registerCollabSampleCasRef('uncached_custom.wav', 'e' * 64);
          ctrl.placeBrowserSampleOnTimeline(
            samplePath: 'uncached_custom.wav',
            dropBeat: 8.0,
          );
          expect(
            ctrl.getWaveformPeaksForSample('uncached_custom.wav'),
            isEmpty,
          );
          expect(ctrl.getWaveformPeaksForSample('take1'), isEmpty);
          expect(await SampleWaveformDecoder.decodePeaks('take1'), isEmpty);
          expect(
            await ctrl.fetchSampleWaveformPeaks('uncached_custom.wav'),
            isEmpty,
          );
          expect(ctrl.getWaveformPeaksForSample('solo_guitar.wav'), isNotEmpty);
          await Future<void>.delayed(const Duration(milliseconds: 20));
        }, () => mockHttp);
        expect(requestedUris, isEmpty);
      },
    );

    test(
      '4. [P1-2] PreferencesViewModel forwards multi-channel input routing to WebAudioDriver.setInputRouting on hydration and changes',
      () async {
        // Verify WebAudioDriverStub accepts setInputRouting cleanly.
        const WebAudioDriverStub().setInputRouting(
          channelCount: 4,
          inputRoute: '1/2',
          trackRoutesJson: '{"vox":"1"}',
        );

        final probeDriver = ProbeWebAudioDriver();
        final prefsStore = StudioPreferencesStore();
        await prefsStore.updateDeviceConfig(
          prefsStore.deviceConfig.copyWith(
            inputChannelCount: 8,
            inputRoute: const StereoAudioInputRoute(3, 4),
            trackInputRoutes: const <String, AudioInputRoute>{
              'vox': MonoAudioInputRoute(2),
            },
          ),
        );

        final prefsVm = PreferencesViewModel(
          store: StudioStore(),
          dispatchIntent: (_, {clientSeq}) => true,
          dispatchStudioEvent: (_) {},
          dispatchCommand: (_) {},
          preferencesStore: prefsStore,
          webAudioDriver: probeDriver,
        );
        addTearDown(prefsVm.dispose);

        // 1. Initial hydration forwards input routing immediately!
        expect(probeDriver.routingCalls, hasLength(1));
        expect(probeDriver.routingCalls.last.channelCount, equals(8));
        expect(probeDriver.routingCalls.last.inputRoute, equals('3/4'));
        expect(
          jsonDecode(probeDriver.routingCalls.last.trackRoutesJson),
          equals(const <String, Object?>{'vox': '2'}),
        );

        // 2. Changing inputChannelCount forwards updated routing.
        await prefsVm.configureAudioEngine(inputChannelCount: 16);
        expect(probeDriver.routingCalls.last.channelCount, equals(16));
        expect(probeDriver.routingCalls.last.inputRoute, equals('3/4'));

        // 3. Changing default inputRoute forwards updated routing.
        await prefsVm.configureAudioEngine(
          inputRoute: const MonoAudioInputRoute(5),
        );
        expect(probeDriver.routingCalls.last.channelCount, equals(16));
        expect(probeDriver.routingCalls.last.inputRoute, equals('5'));

        // 4. Changing per-track input routes forwards serialized JSON map.
        await prefsVm.configureAudioEngine(
          trackInputRoutes: const <String, AudioInputRoute>{
            'bass_di': MonoAudioInputRoute(1),
            'vox': StereoAudioInputRoute(7, 8),
          },
        );
        expect(
          jsonDecode(probeDriver.routingCalls.last.trackRoutesJson),
          equals(const <String, Object?>{'bass_di': '1', 'vox': '7/8'}),
        );
      },
    );

    test(
      '5. [P1-3] Share Session sends non-placeholder title on WS join & preserves custom title across placeholder session_state',
      () {
        expect(
          kPlaceholderSessionTitles,
          containsAll(const <String>[
            '',
            'Untitled Tona Session',
            'Untitled Vibe Session',
            'Live Studio Session',
            'Untitled Project',
          ]),
        );

        final collab = CollabViewModel(
          store: StudioStore(),
          dispatchIntent: (_, {clientSeq}) => true,
          dispatchStudioEvent: (_) {},
          dispatchCommand: (_) {},
          localPeerId: 'peer_owner',
          localDisplayName: 'Owner',
          localColorHex: '#38BDF8',
        );
        addTearDown(collab.dispose);

        // Default placeholder title -> WS join omits `title`, and incoming non-empty title is adopted.
        collab.connectWebSocketSession(
          'sessplaceholder01',
          customWsBaseUrl: 'ws://127.0.0.1:1',
        );
        final placeholderJoin = collab.sentWsMessages.firstWhere(
          (m) => m['type'] == 'join',
        );
        expect(placeholderJoin.containsKey('title'), isFalse);

        // Set custom project title -> WS join includes exact trimmed `title`.
        collab.setSessionTitle('  Neon Horizon  ');
        expect(collab.sessionTitle, equals('Neon Horizon'));
        collab.connectWebSocketSession(
          'sesscustom02',
          customWsBaseUrl: 'ws://127.0.0.1:1',
        );
        final customJoin = collab.sentWsMessages.lastWhere(
          (m) => m['type'] == 'join',
        );
        expect(customJoin['title'], equals('Neon Horizon'));

        CollabSessionView buildSessionView(String title) => CollabSessionView(
          sessionHash: 'sesscustom02',
          shareUrlFragment: '#s=sesscustom02',
          title: title,
          source: 'bpm: 120\n',
          revision: 1,
          sha256Hex: '0' * 64,
          lens: TonaDocumentLens.empty,
          telemetry: RuntimeTelemetryFrame.idle,
          peers: const <PeerPresence>[],
          history: const <SessionRevisionEntry>[],
        );

        // Async server session_state with ANY placeholder title MUST NOT overwrite 'Neon Horizon'!
        for (final placeholder in kPlaceholderSessionTitles) {
          collab.handleCollabEvent(
            SessionStateBridgeEvent(buildSessionView(placeholder)),
          );
          expect(
            collab.sessionTitle,
            equals('Neon Horizon'),
            reason: 'Placeholder "$placeholder" overwrote custom session title',
          );
        }

        // Genuine non-placeholder remote session title IS adopted cleanly.
        collab.handleCollabEvent(
          SessionStateBridgeEvent(buildSessionView('Neon Horizon (Final Mix)')),
        );
        expect(collab.sessionTitle, equals('Neon Horizon (Final Mix)'));

        // Collaborator with placeholder local title 'Live Studio Session' joining a named room adopts 'Midnight Bassline'.
        final joiner = CollabViewModel(
          store: StudioStore(),
          dispatchIntent: (_, {clientSeq}) => true,
          dispatchStudioEvent: (_) {},
          dispatchCommand: (_) {},
          localPeerId: 'peer_joiner',
          localDisplayName: 'Joiner',
          localColorHex: '#A78BFA',
        );
        addTearDown(joiner.dispose);
        joiner.setSessionTitle('Live Studio Session');
        expect(joiner.sessionTitle, equals('Live Studio Session'));
        joiner.connectWebSocketSession(
          'sessmidnight03',
          customWsBaseUrl: 'ws://127.0.0.1:1',
        );
        expect(
          joiner.sentWsMessages
              .lastWhere((m) => m['type'] == 'join')
              .containsKey('title'),
          isFalse,
        );
        joiner.handleCollabEvent(
          SessionStateBridgeEvent(buildSessionView('Midnight Bassline')),
        );
        expect(joiner.sessionTitle, equals('Midnight Bassline'));
      },
    );

    testWidgets(
      '6. [P1-7] Web PreferencesModal hides Buffer Size slider & marks post-reload unhydrated WASM plugins as Reload .wasm',
      (WidgetTester tester) async {
        setViewport(tester, const Size(1280, 820));
        final tempDir = Directory.systemTemp.createTempSync('m40_8c_prefs_');
        addTearDown(() {
          if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
        });

        final session1Ctrl = makeNativeController(storageDir: tempDir);
        addTearDown(session1Ctrl.dispose);
        final validWasm = buildValidWasmPluginBytes();
        String pickedName = 'Warm Tape.wasm';

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: PreferencesModal(
                initialPreferences: session1Ctrl.preferences,
                onSavePreferences: (_) {},
                controller: session1Ctrl,
                isWebOverride: true,
                wasmPluginFileProvider:
                    () async => (name: pickedName, bytes: validWasm),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Buffer Size slider is gated OFF on Web!
        expect(find.text('Buffer Size'), findsNothing);

        // Load real .wasm bytes in active session -> shows 'Active', toggles to 'Bypassed' and back.
        await tester.ensureVisible(
          find.byKey(const Key('pref_load_wasm_plugin_btn')),
        );
        await tester.tap(find.byKey(const Key('pref_load_wasm_plugin_btn')));
        await tester.pumpAndSettle();
        expect(find.text(kWasmPluginStatusActive), findsOneWidget);
        expect(find.text(kWasmPluginStatusReload), findsNothing);

        await tester.tap(
          find.byKey(const Key('pref_toggle_wasm_plugin_wasm_1')),
        );
        await tester.pumpAndSettle();
        expect(find.text(kWasmPluginStatusBypassed), findsOneWidget);
        await tester.tap(
          find.byKey(const Key('pref_toggle_wasm_plugin_wasm_1')),
        );
        await tester.pumpAndSettle();
        expect(find.text(kWasmPluginStatusActive), findsOneWidget);

        // Load second plugin so both persist in preferences.json.
        pickedName = 'Room Verb.wasm';
        await tester.tap(find.byKey(const Key('pref_load_wasm_plugin_btn')));
        await tester.pumpAndSettle();
        expect(session1Ctrl.preferences.audio.loadedWasmPlugins, hasLength(2));

        // Simulate browser reload: fresh controller hydrated with persisted descriptors, 0 mounted .wasm bytes!
        final persistedPlugins =
            session1Ctrl.preferences.audio.loadedWasmPlugins;
        final tempDir2 = Directory.systemTemp.createTempSync('m40_8c_reload_');
        addTearDown(() {
          if (tempDir2.existsSync()) tempDir2.deleteSync(recursive: true);
        });
        final reloadedCtrl = makeNativeController(storageDir: tempDir2);
        addTearDown(reloadedCtrl.dispose);
        await reloadedCtrl.preferencesVm.configureAudioEngine(
          loadedWasmPlugins: persistedPlugins,
        );
        expect(
          reloadedCtrl.preferencesVm.isWasmPluginSessionMounted('wasm_1'),
          isFalse,
        );
        expect(
          reloadedCtrl.preferencesVm.isWasmPluginSessionMounted('wasm_2'),
          isFalse,
        );

        pickedName = 'Warm Tape.wasm';
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: PreferencesModal(
                initialPreferences: reloadedCtrl.preferences,
                onSavePreferences: (_) {},
                controller: reloadedCtrl,
                isWebOverride: true,
                wasmPluginFileProvider:
                    () async => (name: pickedName, bytes: validWasm),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Reloaded descriptors MUST NOT display as 'Active' — both show 'Reload .wasm'!
        expect(find.text(kWasmPluginStatusActive), findsNothing);
        expect(find.text(kWasmPluginStatusReload), findsNWidgets(2));

        // 1-click re-load on wasm_1 mounts real .wasm bytes and transitions wasm_1 to 'Active'!
        await tester.ensureVisible(
          find.byKey(const Key('pref_toggle_wasm_plugin_wasm_1')),
        );
        await tester.tap(
          find.byKey(const Key('pref_toggle_wasm_plugin_wasm_1')),
        );
        await tester.pumpAndSettle();
        expect(
          reloadedCtrl.preferencesVm.isWasmPluginSessionMounted('wasm_1'),
          isTrue,
        );
        expect(find.text(kWasmPluginStatusActive), findsOneWidget);
        expect(find.text(kWasmPluginStatusReload), findsOneWidget);

        // 1-click remove on unhydrated wasm_2 (plus driver-mounted plugin) unmounts & deletes cleanly.
        reloadedCtrl.webAudio.markWasmPluginSessionMounted(
          'wasm_driver_only',
          mounted: true,
        );
        expect(
          reloadedCtrl.preferencesVm.sessionMountedWasmPluginIds,
          contains('wasm_driver_only'),
        );
        await tester.tap(
          find.byKey(const Key('pref_remove_wasm_plugin_wasm_2')),
        );
        await tester.pumpAndSettle();
        expect(
          reloadedCtrl.webAudio.isWasmPluginSessionMounted('wasm_driver_only'),
          isFalse,
        );
        expect(
          reloadedCtrl.preferences.audio.loadedWasmPlugins.map((p) => p.id),
          equals(const <String>['wasm_1']),
        );
        expect(find.text(kWasmPluginStatusReload), findsNothing);

        // Desktop PreferencesModal (`isWebOverride: false`) still displays Buffer Size slider.
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: PreferencesModal(
                initialPreferences: reloadedCtrl.preferences,
                onSavePreferences: (_) {},
                controller: reloadedCtrl,
                isWebOverride: false,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(find.text('Buffer Size'), findsOneWidget);
      },
    );

    testWidgets(
      '7. [P2-2] eq_band_shape_badge_* & clip_crossfade_handle_* expose >= 24x24 opaque hit targets & Linux CMake bundles libtona_studio_native.so',
      (WidgetTester tester) async {
        setViewport(tester, const Size(1280, 760));
        final tempDir = Directory.systemTemp.createTempSync('m40_8c_hits_');
        addTearDown(() {
          if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
        });

        final wav = buildPcm16MonoWav(frames: 44100 * 2);
        final controller = makeNativeController(storageDir: tempDir);
        addTearDown(controller.dispose);
        await controller.registerSampleAsset('audio/rec/vox_left.wav', wav);
        await controller.registerSampleAsset('audio/rec/vox_right.wav', wav);
        controller.loadScript('''bpm: 120
lead = PolySynth(cutoff: 1.5khz).eq(low_freq: 100hz, low: 0db, mid_freq: 1000hz, mid: 2db, mid_q: 1.2, high_freq: 6khz, high: 0db)
vox = Audio()
#main 4bars {
  lead[C4 _ E4 _]
}
song {
  #main
  vox 1 "audio/rec/vox_left.wav" dur: 1bar name: "vox_left"
  vox 2 "audio/rec/vox_right.wav" dur: 1bar name: "vox_right"
}
''');
        controller.selectInstrument('lead');

        // 7a. Verify mounted EQ band shape badge >= 24x24 px with HitTestBehavior.opaque.
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1200,
                height: 220,
                child: HardwareDeviceRackStrip(
                  controller: controller,
                  studioTheme: StudioThemeData.nordicObsidian,
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final eqBadgeFinder = find.byWidgetPredicate((Widget w) {
          final k = w.key;
          return k is ValueKey<String> &&
              k.value.startsWith('eq_band_shape_badge_');
        });
        expect(eqBadgeFinder, findsOneWidget);
        final eqBadgeWidget = tester.widget<GestureDetector>(eqBadgeFinder);
        expect(eqBadgeWidget.behavior, equals(HitTestBehavior.opaque));
        final eqBadgeSize = tester.getSize(eqBadgeFinder);
        expect(eqBadgeSize.width, greaterThanOrEqualTo(24.0));
        expect(eqBadgeSize.height, greaterThanOrEqualTo(24.0));

        // Tapping the badge cycles the EQ band shape cleanly without errors.
        final codeBeforeTap = controller.sourceCode;
        await tester.tap(eqBadgeFinder);
        await tester.pumpAndSettle();
        expect(controller.sourceCode, isNot(equals(codeBeforeTap)));
        expect(
          controller.lens.diagnostics.where((d) => d.severity == 'error'),
          isEmpty,
        );

        // 7b. Verify mounted TonaLiveStudioApp + clip_crossfade_handle_* >= 24x24 px with HitTestBehavior.opaque.
        final voxClips = controller.clipsForTrack('vox');
        expect(voxClips, hasLength(2));
        final xfadeKey = Key(
          'clip_crossfade_handle_${voxClips[0].clipId}_${voxClips[1].clipId}',
        );
        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await tester.pumpAndSettle();

        final xfadeFinder = find.byKey(xfadeKey);
        expect(xfadeFinder, findsOneWidget);
        final xfadeWidget = tester.widget<GestureDetector>(xfadeFinder);
        expect(xfadeWidget.behavior, equals(HitTestBehavior.opaque));
        final xfadeSize = tester.getSize(xfadeFinder);
        expect(xfadeSize.width, greaterThanOrEqualTo(24.0));
        expect(xfadeSize.height, greaterThanOrEqualTo(24.0));

        // Dragging crossfade handle updates fade_out / fade_in in canonical .tona.
        await tester.drag(xfadeFinder, const Offset(28.0, 0.0));
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('fade_out:'));
        expect(controller.sourceCode, contains('fade_in:'));

        // 7c. Verify Linux CMakeLists.txt bundles both libtonalang.so & libtona_studio_native.so.
        final cmakeFile = File('linux/CMakeLists.txt');
        expect(cmakeFile.existsSync(), isTrue);
        final cmakeText = cmakeFile.readAsStringSync();
        expect(cmakeText, contains('libtonalang.so'));
        expect(cmakeText, contains('libtona_studio_native.so'));
        expect(cmakeText, contains('INSTALL_BUNDLE_LIB_DIR'));
      },
    );
  });
}

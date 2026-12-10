import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/browser/browser_models.dart';
import 'package:tona/src/features/browser/left_collapsible_browser.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';
import 'package:tona/src/features/midi/midi_hardware_service.dart';
import 'package:tona/src/features/midi/midi_models.dart';
import 'package:tona/src/features/preferences/preferences_modal.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

import 'test_font_loader.dart';

/// Assembles a minimal, standards-compliant WebAssembly DSP plug-in exporting `memory` and
/// `process(i32, i32, i32, i32, i32)` plus optional `init(f32)` and `set_param(i32, f32)`.
Uint8List _buildValidWasmDspPluginBytes() {
  const bytes = <int>[
    0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00, // \0asm v1
    // Type section (id=1, 18 bytes): 3 func types
    0x01, 0x12, 0x03,
    0x60, 0x05, 0x7F, 0x7F, 0x7F, 0x7F, 0x7F, 0x00, // 0: (i32 x5) -> ()
    0x60, 0x01, 0x7D, 0x00, // 1: (f32) -> ()
    0x60, 0x02, 0x7F, 0x7D, 0x00, // 2: (i32, f32) -> ()
    // Function section (id=3, 4 bytes): [0, 1, 2]
    0x03, 0x04, 0x03, 0x00, 0x01, 0x02,
    // Memory section (id=5, 3 bytes): 1 memory, min=1 page
    0x05, 0x03, 0x01, 0x00, 0x01,
    // Export section (id=7, 39 bytes = 0x27): memory, process, init, set_param
    0x07, 0x27, 0x04,
    0x06, 0x6D, 0x65, 0x6D, 0x6F, 0x72, 0x79, 0x02, 0x00, // "memory" mem 0
    0x07,
    0x70,
    0x72,
    0x6F,
    0x63,
    0x65,
    0x73,
    0x73,
    0x00,
    0x00, // "process" fn 0
    0x04, 0x69, 0x6E, 0x69, 0x74, 0x00, 0x01, // "init" fn 1
    0x09,
    0x73,
    0x65,
    0x74,
    0x5F,
    0x70,
    0x61,
    0x72,
    0x61,
    0x6D,
    0x00,
    0x02, // "set_param" fn 2
    // Code section (id=10): 3 empty bodies
    0x0A, 0x0A, 0x03,
    0x02, 0x00, 0x0B,
    0x02, 0x00, 0x0B,
    0x02, 0x00, 0x0B,
  ];
  return Uint8List.fromList(bytes);
}

/// Assembles a valid `.wasm` module exporting `memory` only (missing `process`).
Uint8List _buildMissingProcessWasmBytes() => Uint8List.fromList(const <int>[
  0x00,
  0x61,
  0x73,
  0x6D,
  0x01,
  0x00,
  0x00,
  0x00,
  0x05,
  0x03,
  0x01,
  0x00,
  0x01,
  0x07,
  0x0A,
  0x01,
  0x06,
  0x6D,
  0x65,
  0x6D,
  0x6F,
  0x72,
  0x79,
  0x02,
  0x00,
]);

void _configureViewport(WidgetTester tester, Size size) {
  tester.view.devicePixelRatio = 1.0;
  tester.view.physicalSize = size;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

void main() {
  setUpAll(() async {
    await loadRealTestFonts();
  });

  group(
    'M40.6 — Editor Gutter, Autocomplete, Web Gating, Audio I/O, MIDI FFI, & Desktop Shells',
    () {
      testWidgets(
        '1. Soft-wrapped multi-row code lines align 1:1 with gutter line numbers and preserve >= 20 lines at 1280x720',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(520, 680));
          final wrappedSource = <String>[
            'bpm: 128',
            'lead = PolySynth(waveform: #saw, cutoff: 1450hz, res: 0.42, attack: 12ms, decay: 240ms, sustain: 0.65, release: 380ms).reverb(0.28, decay: 2.6, damping: 0.45).delay(0.375, feedback: 0.38, mix: 0.22)',
            'bass = BassSynth(cutoff: 320hz, res: 0.35)',
            'pad = PolySynth(waveform: #triangle, cutoff: 980hz, attack: 420ms, decay: 600ms, sustain: 0.8, release: 1200ms).chorus(0.35, rate: 0.6, depth: 0.5).reverb(0.42, decay: 3.8)',
            'kick = Drum(#kick)',
            'snare = Drum(#snare)',
            '#intro {',
            '  lead [C4 E4 G4 B4 D5 B4 G4 E4 C4 E4 G4 B4 D5 F5 E5 D5 C4 E4 G4 B4 D5 B4 G4 E4]',
            '  bass [C2 _ C2 _ G1 _ A1 _]',
            '  pad [C4 _ _ _ G4 _ _ _]',
            '  kick [x _ _ _ x _ _ _]',
            '  snare [_ _ x _ _ _ x _]',
            '}',
          ].join('\n');

          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          controller.loadScript(wrappedSource, quantized: false);

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: TonaCodeEditorPanel(
                  controller: controller,
                  initialWordWrap: true,
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          final editableFinder = find.descendant(
            of: find.byKey(AppConstants.codeEditorTextFieldKey),
            matching: find.byType(EditableText),
          );
          final editableElement = tester.element(editableFinder);
          RenderEditable? renderEditable;
          void findRenderEditable(Element el) {
            final ro = el.renderObject;
            if (ro is RenderEditable) {
              renderEditable = ro;
              return;
            }
            el.visitChildren(findRenderEditable);
          }

          findRenderEditable(editableElement);
          expect(renderEditable, isNotNull);

          // Verify line 2 wrapped across multiple visual rows.
          final row1Rect = tester.getRect(
            find.byKey(const Key('editor_gutter_row_1')),
          );
          final row2Rect = tester.getRect(
            find.byKey(const Key('editor_gutter_row_2')),
          );
          expect(
            row2Rect.height,
            greaterThan(row1Rect.height * 2.5),
            reason:
                'Long soft-wrapped line 2 must span >= 3 visual rows (row1=${row1Rect.height}, row2=${row2Rect.height})',
          );

          // Compare every logical line's exact RenderEditable Y offset & first-row vertical center
          // against its gutter row across multi-row soft wraps (strict sub-pixel 1:1 parity).
          final lines = wrappedSource.split('\n');
          int charOffset = 0;
          final editableOrigin = renderEditable!.localToGlobal(Offset.zero);
          double? line1GutterTop;
          double? line1GlyphTop;
          for (int i = 0; i < lines.length; i++) {
            final lineNum = i + 1;
            final gutterTop =
                tester
                    .getTopLeft(find.byKey(Key('editor_gutter_row_$lineNum')))
                    .dy;
            final badgeCenterY =
                tester
                    .getCenter(
                      find.byKey(Key('editor_gutter_line_badge_$lineNum')),
                    )
                    .dy;
            final caretRect = renderEditable!.getLocalRectForCaret(
              TextPosition(offset: charOffset),
            );
            final actualGlyphTop = editableOrigin.dy + caretRect.top;
            final actualGlyphCenterY = editableOrigin.dy + caretRect.center.dy;
            line1GutterTop ??= gutterTop;
            line1GlyphTop ??= actualGlyphTop;
            final gutterDelta = gutterTop - line1GutterTop;
            final textDelta = actualGlyphTop - line1GlyphTop;
            expect(
              (gutterDelta - textDelta).abs(),
              lessThanOrEqualTo(0.5),
              reason:
                  'Line $lineNum cumulative gutter Y ($gutterDelta) drifted from wrapped text Y ($textDelta)',
            );
            expect(
              (badgeCenterY - actualGlyphCenterY).abs(),
              lessThanOrEqualTo(2.5),
              reason:
                  'Line $lineNum badge center ($badgeCenterY) misaligned with first visual row center ($actualGlyphCenterY)',
            );
            charOffset += lines[i].length + 1;
          }

          // Also verify soft-wrap line lookup resolves wrapped lines without uniform-height drift.
          const sampleLayout = EditorGutterLineLayout(
            lineHeights: <double>[20.0, 60.0, 40.0, 20.0],
            firstRowHeights: <double>[20.0, 20.0, 20.0, 20.0],
            singleRowHeight: 20.0,
            wrapWidth: 240.0,
          );
          expect(
            sampleLayout.locateLineAtOffset(10.0),
            equals((lineIndex: 0, wrappedSubRow: 0)),
          );
          expect(
            sampleLayout.locateLineAtOffset(65.0),
            equals((lineIndex: 1, wrappedSubRow: 2)),
          );
          expect(
            sampleLayout.locateLineAtOffset(85.0),
            equals((lineIndex: 2, wrappedSubRow: 0)),
          );
          expect(sampleLayout.topOffsetForLine(3), closeTo(120.0, 1e-6));

          // Also verify >= 20 visible code lines in the full Studio shell at 1280x720.
          controller.loadScript(
            'bpm: 128\nkick = Drum(#kick)\nlead = PolySynth(waveform: #saw, cutoff: 1400hz)\n#intro {\n  kick [x _ _ _ x _ _ _]\n  lead [C4 E4 G4 B4]\n}\nsong {\n  1 #intro x4\n}\n',
            quantized: false,
          );
          _configureViewport(tester, const Size(1280, 720));
          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(const Key('view_switcher_code')));
          await tester.pumpAndSettle();

          final textField = tester.widget<TextField>(
            find.byKey(AppConstants.codeEditorTextFieldKey),
          );
          final fieldRect = tester.getRect(
            find.byKey(AppConstants.codeEditorTextFieldKey),
          );
          final lineH =
              (textField.style?.fontSize ?? 13.5) *
              (textField.style?.height ?? 1.4);
          expect(fieldRect.height / lineH, greaterThanOrEqualTo(20.0));
        },
      );

      testWidgets(
        '2. Editor autocomplete sanitizes markdown, hides FrozenTrack/__*, and emits PascalCase BassSynth hints',
        (WidgetTester tester) async {
          expect(isHiddenEditorCompletionLabel('FrozenTrack'), isTrue);
          expect(isHiddenEditorCompletionLabel('frozen_track'), isTrue);
          expect(isHiddenEditorCompletionLabel('__freeze_bus'), isTrue);
          expect(isHiddenEditorCompletionLabel('BassSynth'), isFalse);

          expect(
            sanitizeEditorCompletionDetail(
              '# Poly Synth Module\n\nRich **analog** `Saw` with [MPE](docs/mpe.md)',
            ),
            equals('Rich analog Saw with MPE'),
          );

          _configureViewport(tester, const Size(1280, 800));
          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);
          controller.loadScript('bass = BassSynt()\n', quantized: false);

          expect(
            controller.bridge.isNativeFfiBound,
            isTrue,
            reason: 'Expected compiled libtonalang.so FFI binding',
          );

          // Diagnostic suggests canonical PascalCase `BassSynth` (never lowercase `basssynth`).
          final diagMessages = controller.lens.diagnostics
              .map((d) => d.message)
              .join('\n');
          expect(diagMessages, contains("did you mean 'BassSynth'?"));
          expect(diagMessages, isNot(contains("'basssynth'")));

          // Constructor context completion via live editor omits FrozenTrack and raw markdown.
          controller.loadScript('bass = Ba', quantized: false);
          controller.updateCursorOffset('bass = Ba'.length);
          controller.refreshCompletions('bass = Ba'.length);

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(body: TonaCodeEditorPanel(controller: controller)),
            ),
          );
          await tester.pumpAndSettle();

          // Focus editor and press Ctrl+Space to open completion popup.
          await tester.tap(find.byKey(AppConstants.codeEditorTextFieldKey));
          await tester.pump();
          await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.space);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.space);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
          await tester.pumpAndSettle();

          expect(
            find.byKey(const Key('code_editor_autocomplete_popup')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('autocomplete_popup_item_BassSynth')),
            findsOneWidget,
          );
          expect(find.textContaining('FrozenTrack'), findsNothing);
          expect(find.textContaining('`'), findsNothing);
          expect(find.textContaining('**'), findsNothing);
        },
      );

      testWidgets(
        '3. Injectable isWebPlatform / isWebOverride gates native VST3/CLAP & desktop prefs and loads real .wasm plugins',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1280, 820));
          final controller = TonaStudioController(
            bridge: TonaRustBridge.open(),
            initialIsPlaying: false,
          );
          addTearDown(controller.dispose);

          // Browser on Web hides CLAP/VST3/SandboxedVst3 and surfaces WASM Audio Plug-In;
          // clicking `+` invokes onOpenWebWasmPluginLoader without mutating source with WasmPlugin.
          int openedWasmLoaderCount = 0;
          final scriptBeforeAdd = controller.sourceCode;
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: LeftCollapsibleBrowser(
                  controller: controller,
                  isWebPlatform: true,
                  onOpenWebWasmPluginLoader: () => openedWasmLoaderCount += 1,
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          expect(find.text('CLAP Instrument'), findsNothing);
          expect(find.text('VST3 Instrument'), findsNothing);
          expect(find.text('VST3 Plug-In'), findsNothing);
          expect(find.text('CLAP Plug-In'), findsNothing);

          // Switch to Effects tab -> WASM Audio Plug-In is surfaced, zero VST3/CLAP items.
          await tester.tap(find.byKey(LeftCollapsibleBrowserKeys.tabEffects));
          await tester.pumpAndSettle();
          expect(find.text('VST3 Plug-In'), findsNothing);
          expect(find.text('CLAP Plug-In'), findsNothing);
          final wasmAddBtn = find.byKey(
            const Key('browser_add_button_wasm_dsp_plugin'),
          );
          await tester.ensureVisible(wasmAddBtn);
          await tester.tap(wasmAddBtn);
          await tester.pumpAndSettle();
          expect(openedWasmLoaderCount, equals(1));
          expect(controller.sourceCode, equals(scriptBeforeAdd));
          expect(controller.sourceCode, isNot(contains('WasmPlugin')));
          final webCatalog = browserCatalogForPlatform(isWebPlatform: true);
          expect(
            webCatalog.any((item) => item.id == 'wasm_dsp_plugin'),
            isTrue,
          );
          expect(
            webCatalog.any((item) => isNativeOnlyPluginModuleName(item.id)),
            isFalse,
          );

          // PreferencesModal with isWebOverride: true hides desktop driver, routing matrix,
          // Exclusive Pro-Audio Mode, and Plugins tab while surfacing the WASM plug-in loader.
          Uint8List nextPickedWasm = _buildMissingProcessWasmBytes();
          String nextPickedName = 'broken_fx.wasm';
          StudioPreferences latestPrefs = controller.preferences;

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: PreferencesModal(
                  initialPreferences: controller.preferences,
                  onSavePreferences: (StudioPreferences p) => latestPrefs = p,
                  controller: controller,
                  isWebOverride: true,
                  wasmPluginFileProvider:
                      () async => (name: nextPickedName, bytes: nextPickedWasm),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          expect(find.byKey(const Key('pref_tab_plugins')), findsNothing);
          expect(find.text('Audio Driver Backend'), findsNothing);
          expect(
            find.byKey(const Key('pref_routing_matrix_card')),
            findsNothing,
          );
          expect(find.text('Exclusive Pro-Audio Mode'), findsNothing);
          expect(
            find.byKey(const Key('pref_web_wasm_plugin_section')),
            findsOneWidget,
          );

          // Rejects invalid missing-`process` .wasm module cleanly.
          await tester.ensureVisible(
            find.byKey(const Key('pref_load_wasm_plugin_btn')),
          );
          await tester.tap(find.byKey(const Key('pref_load_wasm_plugin_btn')));
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('pref_wasm_plugin_error_text')),
            findsOneWidget,
          );
          expect(find.textContaining('process'), findsWidgets);

          // Accepts valid self-contained `memory + process(i32 x5)` .wasm DSP plug-in.
          nextPickedWasm = _buildValidWasmDspPluginBytes();
          nextPickedName = 'Tape Saturation DSP.wasm';
          await tester.tap(find.byKey(const Key('pref_load_wasm_plugin_btn')));
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('pref_wasm_plugin_error_text')),
            findsNothing,
          );
          expect(
            find.byKey(const Key('pref_loaded_wasm_plugin_wasm_1')),
            findsOneWidget,
          );
          expect(find.text('Tape Saturation DSP'), findsOneWidget);

          // Load 2nd plugin -> wasm_2, toggle bypass (persists), remove wasm_1 (persists),
          // load 3rd plugin -> strictly monotonic wasm_3 (no ID collision with wasm_2!).
          nextPickedName = 'Stereo Chorus DSP.wasm';
          await tester.tap(find.byKey(const Key('pref_load_wasm_plugin_btn')));
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('pref_loaded_wasm_plugin_wasm_2')),
            findsOneWidget,
          );
          await tester.tap(
            find.byKey(const Key('pref_toggle_wasm_plugin_wasm_2')),
          );
          await tester.pumpAndSettle();
          expect(
            controller.preferences.audio.loadedWasmPlugins
                .firstWhere((p) => p.id == 'wasm_2')
                .bypassed,
            isTrue,
          );
          await tester.tap(
            find.byKey(const Key('pref_remove_wasm_plugin_wasm_1')),
          );
          await tester.pumpAndSettle();
          expect(
            controller.preferences.audio.loadedWasmPlugins.map((p) => p.id),
            equals(const <String>['wasm_2']),
          );
          nextPickedName = 'Sub Harmonic DSP.wasm';
          await tester.tap(find.byKey(const Key('pref_load_wasm_plugin_btn')));
          await tester.pumpAndSettle();
          expect(
            controller.preferences.audio.loadedWasmPlugins.map((p) => p.id),
            equals(const <String>['wasm_2', 'wasm_3']),
          );

          // Workspace tab on Web hides desktop filesystem Storage Path & Default Workspace Dir.
          await tester.tap(find.byKey(const Key('pref_tab_workspace')));
          await tester.pumpAndSettle();
          expect(
            find.text('Default Project Workspace Directory'),
            findsNothing,
          );
          expect(find.text('Storage Path'), findsNothing);
          expect(find.textContaining('/.local/share/tona'), findsNothing);
          expect(find.textContaining('~/TonaProjects'), findsNothing);

          await tester.tap(find.byKey(const Key('pref_close_btn')));
          await tester.pumpAndSettle();
          expect(latestPrefs.audio.loadedWasmPlugins.length, equals(2));
          expect(latestPrefs.audio.loadedWasmPlugins.first.hasInit, isTrue);
          expect(latestPrefs.audio.loadedWasmPlugins.first.hasSetParam, isTrue);

          // Direct `initialTabName: 'plugins'` on Web mounts WASM plugin loader with zero VST3/CLAP text.
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: PreferencesModal(
                  initialPreferences: latestPrefs,
                  onSavePreferences: (_) {},
                  controller: controller,
                  isWebOverride: true,
                  initialTabName: 'plugins',
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();
          expect(
            find.byKey(const Key('pref_web_wasm_plugin_section')),
            findsOneWidget,
          );
          expect(find.textContaining('VST3'), findsNothing);
          expect(find.textContaining('CLAP'), findsNothing);
        },
      );

      testWidgets(
        '4. Multi-channel AudioInputRoute selects Stereo 3/4 and Mono 2 and extracts exact hardware channels',
        (WidgetTester tester) async {
          _configureViewport(tester, const Size(1280, 820));
          final routes4 = AudioInputRoute.enumerateForInterface(4);
          expect(
            routes4.map((r) => r.displayLabel).toList(),
            equals(const <String>[
              'Stereo 1/2',
              'Stereo 3/4',
              'Mono 1',
              'Mono 2',
              'Mono 3',
              'Mono 4',
            ]),
          );

          // Verify Mono 2 and Stereo 3/4 channel extraction plus safe out-of-bounds silencing.
          const hw4 = <double>[0.1, -0.25, 0.5, -0.75, 0.2, -0.5, 0.6, -0.8];
          final mono2Out = AudioInputRoute.parse(
            'Mono 2',
          ).extractStereoBus(interleavedHardware: hw4, hardwareChannels: 4);
          expect(mono2Out.channelAvailable, isTrue);
          expect(mono2Out.left, orderedEquals(<double>[-0.25, -0.5]));
          expect(mono2Out.right, orderedEquals(<double>[-0.25, -0.5]));

          final stereo34Out = AudioInputRoute.parse(
            'Stereo 3/4',
          ).extractStereoBus(interleavedHardware: hw4, hardwareChannels: 4);
          expect(stereo34Out.channelAvailable, isTrue);
          expect(stereo34Out.left[0], closeTo(0.5, 1e-6));
          expect(stereo34Out.left[1], closeTo(0.6, 1e-6));
          expect(stereo34Out.right[0], closeTo(-0.75, 1e-6));
          expect(stereo34Out.right[1], closeTo(-0.8, 1e-6));

          final oobOut = AudioInputRoute.parse(
            'Stereo 7/8',
          ).extractStereoBus(interleavedHardware: hw4, hardwareChannels: 4);
          expect(oobOut.channelAvailable, isFalse);
          expect(oobOut.left, orderedEquals(<double>[0.0, 0.0]));
          expect(oobOut.right, orderedEquals(<double>[0.0, 0.0]));

          // Mounted desktop PreferencesModal Audio Engine selector updates AudioInputRoute.
          StudioPreferences saved = const StudioPreferences();
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: PreferencesModal(
                  initialPreferences: saved,
                  onSavePreferences: (StudioPreferences p) => saved = p,
                  isWebOverride: false,
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          expect(find.text('Audio Input Route'), findsOneWidget);
          await tester.tap(find.text('Stereo 1/2'));
          await tester.pumpAndSettle();
          await tester.tap(find.text('Stereo 3/4').last);
          await tester.pumpAndSettle();

          await tester.tap(find.byKey(const Key('pref_close_btn')));
          await tester.pumpAndSettle();
          expect(
            saved.audio.inputRoute,
            equals(const StereoAudioInputRoute(3, 4)),
          );

          // Verify inputRoute, inputChannelCount, trackInputRoutes, and loadedWasmPlugins survive
          // setTheme, setUiScale, updateEditorPreferences, and fresh StudioPreferencesStore reload.
          final tempDir = Directory.systemTemp.createTempSync(
            'tona_m40_6_prefs_',
          );
          addTearDown(() {
            if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
          });
          final store = StudioPreferencesStore(storageDirPath: tempDir.path);
          await store.initialize();
          final ctrl = TonaStudioController(
            bridge: TonaRustBridge.open(),
            preferencesStore: store,
            initialIsPlaying: false,
          );
          addTearDown(ctrl.dispose);
          const wasmDesc = WasmDspPluginDescriptor(
            id: 'wasm_1',
            name: 'Tape Drive',
            byteLength: 144,
            hasInit: true,
            hasReset: true,
            hasSetParam: true,
          );
          await ctrl.preferencesVm.configureAudioEngine(
            inputChannelCount: 8,
            inputRoute: const StereoAudioInputRoute(3, 4),
            trackInputRoutes: const <String, AudioInputRoute>{
              'vox': MonoAudioInputRoute(2),
              'synth': StereoAudioInputRoute(5, 6),
            },
            loadedWasmPlugins: const <WasmDspPluginDescriptor>[wasmDesc],
          );
          await ctrl.preferencesVm.setTheme(StudioThemeMode.studioVintage);
          await ctrl.preferencesVm.setUiScale(1.1);
          await ctrl.preferencesVm.updateEditorPreferences(fontSize: 15.0);

          expect(ctrl.preferences.audio.inputChannelCount, equals(8));
          expect(
            ctrl.preferences.audio.inputRoute,
            equals(const StereoAudioInputRoute(3, 4)),
          );
          expect(
            ctrl.preferences.audio.trackInputRoutes['vox'],
            equals(const MonoAudioInputRoute(2)),
          );
          expect(
            ctrl.preferences.audio.trackInputRoutes['synth'],
            equals(const StereoAudioInputRoute(5, 6)),
          );
          expect(ctrl.preferences.audio.loadedWasmPlugins.length, equals(1));
          expect(
            ctrl.preferences.audio.loadedWasmPlugins.first.id,
            equals('wasm_1'),
          );

          final reloadedStore = StudioPreferencesStore(
            storageDirPath: tempDir.path,
          );
          await reloadedStore.initialize();
          final reloaded = reloadedStore.toStudioPreferences();
          expect(reloaded.audio.inputChannelCount, equals(8));
          expect(
            reloaded.audio.inputRoute,
            equals(const StereoAudioInputRoute(3, 4)),
          );
          expect(
            reloaded.audio.trackInputRoutes['vox'],
            equals(const MonoAudioInputRoute(2)),
          );
          expect(
            reloaded.audio.loadedWasmPlugins.single.name,
            equals('Tape Drive'),
          );
        },
      );

      test(
        '5. Bidirectional native Rust midir FFI receives NoteOn/CC/PitchBend/NoteOff and sends controller feedback',
        () async {
          final backend = PlatformMidiBackend();
          final service = MidiHardwareService(backend: backend);
          addTearDown(service.dispose);

          await service.initialize();
          expect(
            backend.isNativeFfiBound,
            isTrue,
            reason: 'PlatformMidiBackend must bind Rust midir FFI cleanly',
          );

          final loopback = backend.attachNativeLoopback('Desk Fader Port');
          expect(loopback, isNotNull);
          expect(
            service.connectedDevices.any(
              (d) => d.id == loopback!.inputPortId && d.isInput,
            ),
            isTrue,
          );
          expect(
            service.connectedDevices.any(
              (d) => d.id == loopback!.outputPortId && d.isOutput,
            ),
            isTrue,
          );

          final received = <MidiMessage>[];
          final sub = service.onMessage.listen(received.add);
          addTearDown(sub.cancel);

          expect(
            backend.pushNativeLoopbackInput(loopback!.inputPortId, const <int>[
              0x90,
              64,
              108,
            ], timestampUs: 1000),
            isTrue,
          );
          expect(
            backend.pushNativeLoopbackInput(loopback.inputPortId, const <int>[
              0xB0,
              74,
              92,
            ], timestampUs: 2000),
            isTrue,
          );
          expect(
            backend.pushNativeLoopbackInput(loopback.inputPortId, const <int>[
              0xE0,
              0x00,
              0x60,
            ], timestampUs: 3000),
            isTrue,
          );
          expect(
            backend.pushNativeLoopbackInput(loopback.inputPortId, const <int>[
              0x80,
              64,
              0,
            ], timestampUs: 4000),
            isTrue,
          );

          expect(backend.pollNativeEvents(), equals(4));
          expect(received.length, equals(4));
          expect(received[0].type, equals(MidiMessageType.noteOn));
          expect(received[0].data1, equals(64));
          expect(received[0].data2, equals(108));
          expect(received[1].type, equals(MidiMessageType.controlChange));
          expect(received[1].data1, equals(74));
          expect(received[1].data2, equals(92));
          expect(received[2].type, equals(MidiMessageType.pitchBend));
          expect(received[3].type, equals(MidiMessageType.noteOff));

          // Send controller LED & motorized-fader feedback outbound through Rust FFI.
          service.sendRawBytes(const <int>[
            0xB0,
            16,
            127,
          ], targetDeviceId: loopback.outputPortId);
          service.sendRawBytes(const <int>[
            0x90,
            36,
            127,
          ], targetDeviceId: loopback.outputPortId);

          final sentToHardware = backend.drainNativeLoopbackOutput(
            loopback.outputPortId,
          );
          expect(
            sentToHardware,
            equals(const <List<int>>[
              <int>[0xB0, 16, 127],
              <int>[0x90, 36, 127],
            ]),
          );

          // Verify automatic desktop background polling delivers live incoming MIDI frames without
          // manual pollNativeEvents() calls and halts cleanly on service.dispose().
          final autoBackend = PlatformMidiBackend(
            enableBackgroundPolling: true,
          );
          final autoService = MidiHardwareService(backend: autoBackend);
          await autoService.initialize();
          final autoLb = autoBackend.attachNativeLoopback('Live Desktop Keys');
          expect(autoLb, isNotNull);
          final autoReceived = <MidiMessage>[];
          final autoSub = autoService.onMessage.listen(autoReceived.add);
          addTearDown(autoSub.cancel);

          expect(
            autoBackend.pushNativeLoopbackInput(
              autoLb!.inputPortId,
              const <int>[0x90, 72, 100],
              timestampUs: 5000,
            ),
            isTrue,
          );
          expect(
            autoBackend.pushNativeLoopbackInput(autoLb.inputPortId, const <int>[
              0xB0,
              1,
              88,
            ], timestampUs: 6000),
            isTrue,
          );
          await Future<void>.delayed(const Duration(milliseconds: 40));
          expect(autoReceived.length, equals(2));
          expect(autoReceived[0].type, equals(MidiMessageType.noteOn));
          expect(autoReceived[0].data1, equals(72));
          expect(autoReceived[1].type, equals(MidiMessageType.controlChange));
          expect(autoReceived[1].data2, equals(88));

          autoService.dispose();
          expect(
            autoBackend.pushNativeLoopbackInput(autoLb.inputPortId, const <int>[
              0x90,
              60,
              90,
            ], timestampUs: 7000),
            isFalse,
          );
          await Future<void>.delayed(const Duration(milliseconds: 20));
          expect(autoReceived.length, equals(2));
        },
      );

      test(
        '6. Native desktop runner shells (linux, macos, windows) are scaffolded with clean Tona metadata',
        () {
          final linuxCmake = File('linux/CMakeLists.txt');
          final linuxApp = File('linux/runner/my_application.cc');
          final macInfo = File('macos/Runner/Configs/AppInfo.xcconfig');
          final macPlist = File('macos/Runner/Info.plist');
          final winCmake = File('windows/CMakeLists.txt');
          final winMain = File('windows/runner/main.cpp');

          expect(linuxCmake.existsSync(), isTrue);
          expect(linuxApp.existsSync(), isTrue);
          expect(macInfo.existsSync(), isTrue);
          expect(macPlist.existsSync(), isTrue);
          expect(winCmake.existsSync(), isTrue);
          expect(winMain.existsSync(), isTrue);

          final linuxCmakeSrc = linuxCmake.readAsStringSync();
          expect(
            linuxCmakeSrc,
            allOf(
              contains('dev.tona.studio'),
              contains('libtonalang.so'),
              contains('ENV{CARGO_TARGET_DIR}'),
            ),
          );
          expect(linuxCmakeSrc, isNot(contains('IS_NEWER_THAN')));
          expect(
            winCmake.readAsStringSync(),
            contains('ENV{CARGO_TARGET_DIR}'),
          );
          expect(linuxApp.readAsStringSync(), contains('"Tondaw"'));
          expect(macInfo.readAsStringSync(), contains('PRODUCT_NAME = Tondaw'));
          expect(
            macPlist.readAsStringSync(),
            contains('NSMicrophoneUsageDescription'),
          );
          expect(winMain.readAsStringSync(), contains('L"Tondaw"'));
        },
      );
    },
  );
}

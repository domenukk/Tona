import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';
import 'package:tona/src/features/sequencer/piano_roll_and_drums_panel.dart';
import 'package:tona/src/features/studio/arrangement_clip_painters.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

void main() {
  group(
    'M18.9: True Monospace RobotoMono, Live Sounding Code/Timeline/Piano-Roll Telemetry & 4-Pillar Desktop Split',
    () {
      testWidgets(
        '1. RobotoMono font assets are bundled in pubspec.yaml and TonaCodeEditorPanel highlights active #section gutter & sounding step token in real time',
        (WidgetTester tester) async {
          final pubspec = File('pubspec.yaml').readAsStringSync();
          expect(pubspec, contains('family: RobotoMono'));
          expect(
            pubspec,
            contains('asset: assets/fonts/RobotoMono-Regular.ttf'),
          );
          expect(pubspec, contains('asset: assets/fonts/RobotoMono-Bold.ttf'));
          expect(
            File('assets/fonts/RobotoMono-Regular.ttf').lengthSync(),
            greaterThan(100000),
          );
          expect(
            File('assets/fonts/RobotoMono-Bold.ttf').lengthSync(),
            greaterThan(100000),
          );

          final bridge = TonaRustBridge.open();
          final controller = TonaStudioController(
            bridge: bridge,
            initialIsPlaying: true,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript('''
bpm = 124
sub = PolySynth()
#intro {
  sub [C3 D3 Eb3 G3]
}
song {
  play #intro (1.bars)
}
''', quantized: false);

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 900.0,
                  height: 640.0,
                  child: TonaCodeEditorPanel(controller: controller),
                ),
              ),
            ),
          );
          await tester.pump();

          final textField = tester.widget<TextField>(
            find.byKey(AppConstants.codeEditorTextFieldKey),
          );
          expect(
            textField.style?.fontFamily,
            equals(AppConstants.monoFontFamily),
          );
          expect(textField.style?.fontFamilyFallback, contains('RobotoMono'));

          // Drive live telemetry into #intro at Beat 1.0 (step 4 -> 2nd quarter note D3 in a 4-step pattern)
          controller.telemetryNotifier.value = RuntimeTelemetryFrame.idle
              .copyWith(currentBeat: 1.0, activeSection: 'intro');
          await tester.pump();

          expect(
            find.byKey(const Key('editor_live_playing_status_badge')),
            findsNothing,
          );

          final syntaxCtrl = textField.controller as TonaSyntaxTextController;
          // Panel keeps code text calm during playback (no 64th-note token strobing),
          // while still marking the active #section line range in the left gutter.
          expect(syntaxCtrl.isPlaying, isFalse);
          expect(syntaxCtrl.activeSectionLines, isNotNull);
          expect(syntaxCtrl.activeSixteenthStep, isNull);

          final introStartLine = syntaxCtrl.activeSectionLines!.$1;
          final gutterRow = tester.widget<Container>(
            find.byKey(Key('editor_gutter_row_$introStartLine')),
          );
          final gutterDecoration = gutterRow.decoration as BoxDecoration;
          final leftBorder = (gutterDecoration.border as Border).left;
          expect(leftBorder.width, closeTo(2.5, 0.01));
          expect(leftBorder.color, equals(AppConstants.statusGreen));

          // Verify live panel playback does not strobe per-step cyan highlights onto code tokens
          final rootSpan = syntaxCtrl.buildTextSpan(
            context: tester.element(
              find.byKey(AppConstants.codeEditorTextFieldKey),
            ),
            style: textField.style,
            withComposing: false,
          );
          final highlightedTokens = <String>[];
          rootSpan.visitChildren((InlineSpan span) {
            if (span is TextSpan &&
                span.style?.backgroundColor ==
                    AppConstants.accentCyan.withValues(alpha: 0.38) &&
                span.style?.fontWeight == FontWeight.w800) {
              highlightedTokens.add(span.text ?? '');
            }
            return true;
          });
          expect(highlightedTokens, isEmpty);

          // M18.10: 8-token melodic pattern at activeSixteenthStep = 9 (Beat 2.25) highlights token index 2 (9 ~/ 4 = 2 -> 'E2'), NOT token index 4 ('G2')
          final eightStepCtrl = TonaSyntaxTextController(
            text: '#intro {\n  sub [C2 _ E2 _ G2 _ Bb2 _]\n}\n',
          )..updateLivePlaybackHighlight(
            activeSectionLines: (1, 3),
            activeSixteenthStep: 9,
            isPlaying: true,
          );
          addTearDown(eightStepCtrl.dispose);
          final eightStepSpan = eightStepCtrl.buildTextSpan(
            context: tester.element(
              find.byKey(AppConstants.codeEditorTextFieldKey),
            ),
            style: textField.style,
            withComposing: false,
          );
          final eightStepHighlighted = <String>[];
          eightStepSpan.visitChildren((InlineSpan span) {
            if (span is TextSpan &&
                span.style?.backgroundColor ==
                    AppConstants.accentCyan.withValues(alpha: 0.38) &&
                span.style?.fontWeight == FontWeight.w800) {
              eightStepHighlighted.add(span.text ?? '');
            }
            return true;
          });
          expect(eightStepHighlighted, equals(<String>['E2']));

          // Multi-bar '|' separators, ':Nbars' chord durations, and bare ':N' sixteenth-step durations in _resolveActiveStepTokensForSection
          final multiBarCtrl = TonaSyntaxTextController(
            text:
                '#intro {\n  kick [X _ _ _ | x _ _ _]\n  harmony [Fm9:2bars Db9:2bars]\n  lead [C4:2 D4:4 Eb4:2]\n}\n',
          )..updateLivePlaybackHighlight(
            activeSectionLines: (1, 5),
            activeSixteenthStep:
                20, // Bar 2, beat 2 (step index 5 -> 'x' on kick, still 'Fm9:2bars' on harmony, step 20 % 8 = 4 -> 'D4:4' on lead)
            isPlaying: true,
          );
          addTearDown(multiBarCtrl.dispose);
          final multiBarSpanBar2 = multiBarCtrl.buildTextSpan(
            context: tester.element(
              find.byKey(AppConstants.codeEditorTextFieldKey),
            ),
            style: textField.style,
            withComposing: false,
          );
          final multiBarHighlightedBar2 = <String>[];
          multiBarSpanBar2.visitChildren((InlineSpan span) {
            if (span is TextSpan &&
                span.style?.backgroundColor ==
                    AppConstants.accentCyan.withValues(alpha: 0.38) &&
                span.style?.fontWeight == FontWeight.w800) {
              multiBarHighlightedBar2.add(span.text ?? '');
            }
            return true;
          });
          expect(
            multiBarHighlightedBar2,
            containsAll(<String>['_', 'Fm9:2bars', 'D4:4']),
          );
          expect(multiBarHighlightedBar2, isNot(contains('|')));

          multiBarCtrl.updateLivePlaybackHighlight(
            activeSectionLines: (1, 5),
            activeSixteenthStep:
                38, // Bar 3, step 6 -> 'Db9:2bars' on harmony, step 38 % 8 = 6 -> 'Eb4:2' on lead
            isPlaying: true,
          );
          final multiBarSpanBar3 = multiBarCtrl.buildTextSpan(
            context: tester.element(
              find.byKey(AppConstants.codeEditorTextFieldKey),
            ),
            style: textField.style,
            withComposing: false,
          );
          final multiBarHighlightedBar3 = <String>[];
          multiBarSpanBar3.visitChildren((InlineSpan span) {
            if (span is TextSpan &&
                span.style?.backgroundColor ==
                    AppConstants.accentCyan.withValues(alpha: 0.38) &&
                span.style?.fontWeight == FontWeight.w800) {
              multiBarHighlightedBar3.add(span.text ?? '');
            }
            return true;
          });
          expect(
            multiBarHighlightedBar3,
            containsAll(<String>['Db9:2bars', 'Eb4:2']),
          );

          final mainDart = File('lib/main.dart').readAsStringSync();
          expect(
            mainDart,
            contains('!widget.controller.isEmbedMode && wantCodeOnStartup'),
          );
        },
      );

      testWidgets(
        '2. Timeline clip painter & track headers reflect live sounding telemetry, Piano Roll highlights active step via beatsPerStep & follows #section, and Desktop Code mode shows 4-pillar split',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1920, 1080);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          // a) ArrangementClipWaveformAndCurvePainter activeSoundingSlotIndex
          const clip = ArrangementClipBlock(
            clipId: 'sub_intro',
            trackId: 'sub',
            label: 'sub [C3 D3 Eb3 D3]',
            startBeat: 0.0,
            durationBeats: 4.0,
            loopLengthBeats: 4.0,
          );
          const painterStep0 = ArrangementClipWaveformAndCurvePainter(
            color: AppConstants.accentCyan,
            clip: clip,
            showAutomationOverlay: false,
            playheadBeat: 0.25,
            isPlaying: true,
          );
          const painterStep1 = ArrangementClipWaveformAndCurvePainter(
            color: AppConstants.accentCyan,
            clip: clip,
            showAutomationOverlay: false,
            playheadBeat: 1.25,
            isPlaying: true,
          );
          const painterStopped = ArrangementClipWaveformAndCurvePainter(
            color: AppConstants.accentCyan,
            clip: clip,
            showAutomationOverlay: false,
            playheadBeat: 1.25,
            isPlaying: false,
          );
          expect(painterStep0.activeSoundingSlotIndex, equals(0));
          expect(painterStep1.activeSoundingSlotIndex, equals(1));
          expect(painterStopped.activeSoundingSlotIndex, isNull);

          // b) Full Studio Desktop Shell: 4-pillar split + live section badge + Piano Roll step sync
          final bridge = TonaRustBridge.open();
          final controller = TonaStudioController(
            bridge: bridge,
            initialIsPlaying: true,
          );
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );

          controller.loadScript('''
bpm = 124
sub = PolySynth()
#intro {
  sub [C3 D3 Eb3 D3]
}
#drop {
  sub [F3 G3 Ab3 G3]
}
song {
  play #intro (1.bars)
  play #drop (1.bars)
}
''', quantized: false);

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: true,
            ),
          );
          await tester.pump(const Duration(milliseconds: 200));

          await tester.tap(find.byKey(const Key('workbench_tab_piano_roll')));
          await tester.pump(const Duration(milliseconds: 100));

          // Desktop Code view shows BOTH CenterPrimaryWorkspace (Timeline) and TonaCodeEditorPanel side-by-side
          expect(find.byType(CenterPrimaryWorkspace), findsOneWidget);
          expect(find.byType(TonaCodeEditorPanel), findsOneWidget);
          expect(find.byType(PianoRollTouchStudio), findsOneWidget);

          // Drive telemetry to Beat 1.2 in #intro (step 1 of the 4-step sequence `[C3 D3 Eb3 D3]`, where D3 is at step 1)
          controller
              .telemetryNotifier
              .value = RuntimeTelemetryFrame.idle.copyWith(
            currentBeat: 1.2,
            activeSection: 'intro',
            trackPeaks: const <String, (double, double)>{'sub': (0.72, 0.68)},
          );
          await tester.pump();

          // Simplified top bar omits top_bar_now_playing_section_badge while telemetry activeSection & calm track header stay synced
          expect(
            find.byKey(const Key('top_bar_now_playing_section_badge')),
            findsNothing,
          );
          expect(
            controller.telemetryNotifier.value.activeSection,
            equals('intro'),
          );
          expect(
            find.byKey(const Key('track_header_volume_fill_sub')),
            findsOneWidget,
          );
          expect(
            find.byKey(const Key('track_header_live_vu_fill_sub')),
            findsNothing,
          );
          expect(
            find.byKey(const Key('track_header_sounding_dot_sub')),
            findsNothing,
          );

          // Piano Roll uses isolated PianoRollSmoothPlayheadPainter (no per-step note strobing)
          final smoothPlayheadPaints = tester
              .widgetList<CustomPaint>(
                find.descendant(
                  of: find.byType(PianoRollTouchStudio),
                  matching: find.byType(CustomPaint),
                ),
              )
              .where(
                (CustomPaint p) => p.painter is PianoRollSmoothPlayheadPainter,
              );
          expect(smoothPlayheadPaints, isNotEmpty);
          final pills =
              tester
                  .widgetList<DawActiveNotePill>(find.byType(DawActiveNotePill))
                  .toList();
          expect(pills.length, greaterThanOrEqualTo(2));
          for (final DawActiveNotePill pill in pills) {
            expect(pill.isPlayheadActive, isFalse);
          }

          // Advance telemetry to #drop at Beat 4.2 -> Piano Roll stays calm on user's selected #intro pattern
          // (no unexpected pattern switching while editing; explicit pill click switches to #drop).
          controller.telemetryNotifier.value = RuntimeTelemetryFrame.idle
              .copyWith(currentBeat: 4.2, activeSection: 'drop');
          await tester.pump();
          expect(controller.selectedMelodicSequenceIndex, equals(0));
          await tester.tap(find.byKey(const Key('piano_roll_seq_pill_1')));
          await tester.pump();
          expect(controller.selectedMelodicSequenceIndex, equals(1));
        },
      );
    },
  );
}

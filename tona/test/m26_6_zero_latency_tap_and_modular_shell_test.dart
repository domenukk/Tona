import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';

import 'test_font_loader.dart';

enum _TokKind { ident, punct }

final class _Tok {
  const _Tok(this.kind, this.text);
  final _TokKind kind;
  final String text;
}

List<_Tok> _tokenizeDartSource(String src) {
  final tokens = <_Tok>[];
  var i = 0;
  final n = src.length;
  while (i < n) {
    final c = src[i];
    if (c == '/' && i + 1 < n && src[i + 1] == '/') {
      final nl = src.indexOf('\n', i + 2);
      i = nl == -1 ? n : nl + 1;
      continue;
    }
    if (c == '/' && i + 1 < n && src[i + 1] == '*') {
      final end = src.indexOf('*/', i + 2);
      i = end == -1 ? n : end + 2;
      continue;
    }
    if (c == 'r' &&
        i + 3 < n &&
        (src.startsWith("'''", i + 1) || src.startsWith('"""', i + 1))) {
      final q = src.substring(i + 1, i + 4);
      final end = src.indexOf(q, i + 4);
      i = end == -1 ? n : end + 3;
      continue;
    }
    if (src.startsWith("'''", i) || src.startsWith('"""', i)) {
      final q = src.substring(i, i + 3);
      var j = i + 3;
      while (j < n) {
        if (src[j] == r'\') {
          j += 2;
          continue;
        }
        if (src.startsWith(q, j)) {
          j += 3;
          break;
        }
        j++;
      }
      i = j;
      continue;
    }
    if (c == 'r' && i + 1 < n && (src[i + 1] == "'" || src[i + 1] == '"')) {
      final q = src[i + 1];
      final end = src.indexOf(q, i + 2);
      i = end == -1 ? n : end + 1;
      continue;
    }
    if (c == "'" || c == '"') {
      final q = c;
      var j = i + 1;
      while (j < n) {
        final ch = src[j];
        if (ch == r'\') {
          j += 2;
          continue;
        }
        if (ch == r'$' && j + 1 < n && src[j + 1] == '{') {
          var braces = 1;
          j += 2;
          while (j < n && braces > 0) {
            if (src[j] == r'\') {
              j += 2;
              continue;
            }
            if (src[j] == "'" || src[j] == '"') {
              final sq = src[j++];
              while (j < n && src[j] != sq) {
                j += src[j] == r'\' ? 2 : 1;
              }
              j++;
              continue;
            }
            if (src[j] == '{') {
              braces++;
            } else if (src[j] == '}') {
              braces--;
            }
            j++;
          }
          continue;
        }
        if (ch == q) {
          j++;
          break;
        }
        j++;
      }
      i = j;
      continue;
    }
    final code = c.codeUnitAt(0);
    if ((code >= 65 && code <= 90) ||
        (code >= 97 && code <= 122) ||
        c == '_' ||
        c == r'$') {
      var j = i + 1;
      while (j < n) {
        final ch = src[j];
        final cu = ch.codeUnitAt(0);
        if (!((cu >= 65 && cu <= 90) ||
            (cu >= 97 && cu <= 122) ||
            (cu >= 48 && cu <= 57) ||
            ch == '_' ||
            ch == r'$')) {
          break;
        }
        j++;
      }
      tokens.add(_Tok(_TokKind.ident, src.substring(i, j)));
      i = j;
      continue;
    }
    if ('()[]{}:,;.'.contains(c)) {
      tokens.add(_Tok(_TokKind.punct, c));
    }
    i++;
  }
  return tokens;
}

List<String> _findDualTapViolationsInFile(String relPath, String src) {
  final tokens = _tokenizeDartSource(src);
  final violations = <String>[];
  for (var idx = 0; idx < tokens.length; idx++) {
    final tok = tokens[idx];
    if (tok.kind != _TokKind.ident ||
        (tok.text != 'InkWell' &&
            tok.text != 'GestureDetector' &&
            tok.text != 'InkResponse')) {
      continue;
    }
    if ((idx > 0 && tokens[idx - 1].text == '.') ||
        idx + 1 >= tokens.length ||
        tokens[idx + 1].text != '(') {
      continue;
    }
    var paren = 1, brace = 0, bracket = 0;
    var atArgStart = true;
    final namedArgs = <String>{};
    for (var k = idx + 2; k < tokens.length && paren > 0; k++) {
      final tk = tokens[k];
      if (tk.kind == _TokKind.punct) {
        if (tk.text == '(') {
          paren++;
        } else if (tk.text == ')' && --paren == 0) {
          break;
        } else if (tk.text == '{') {
          brace++;
        } else if (tk.text == '}') {
          brace--;
        } else if (tk.text == '[') {
          bracket++;
        } else if (tk.text == ']') {
          bracket--;
        } else if (tk.text == ',' && paren == 1 && brace == 0 && bracket == 0) {
          atArgStart = true;
          continue;
        }
      }
      if (paren == 1 && brace == 0 && bracket == 0 && atArgStart) {
        if (tk.kind == _TokKind.ident &&
            k + 1 < tokens.length &&
            tokens[k + 1].text == ':') {
          namedArgs.add(tk.text);
        }
        atArgStart = false;
      }
    }
    final hasSingleTap =
        namedArgs.contains('onTap') ||
        namedArgs.contains('onTapDown') ||
        namedArgs.contains('onTapUp');
    if (hasSingleTap && namedArgs.contains('onDoubleTap')) {
      violations.add('$relPath: ${tok.text}(${namedArgs.join(', ')})');
    }
  }
  return violations;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M26.6 TonaZeroLatencyTap & Dead Legacy Shell Removal', () {
    testWidgets(
      '(a)+(b) TonaZeroLatencyTap.gesture fires onTap in 1 ms (no Material ancestor, no 300 ms arena delay), fires onDoubleTap within 50 ms, resets on 3rd tap, and fires onTap after 350 ms',
      (WidgetTester tester) async {
        var singleTaps = 0;
        var doubleTaps = 0;

        await tester.pumpWidget(
          Directionality(
            textDirection: TextDirection.ltr,
            child: Center(
              child: TonaZeroLatencyTap.gesture(
                key: const Key('pure_gesture_zlt'),
                behavior: HitTestBehavior.opaque,
                onTap: () => singleTaps++,
                onDoubleTap: () => doubleTaps++,
                child: const SizedBox(width: 80.0, height: 32.0),
              ),
            ),
          ),
        );

        final target = find.byKey(const Key('pure_gesture_zlt'));
        await tester.tap(target);
        await tester.pump(const Duration(milliseconds: 1));
        expect(singleTaps, equals(1));
        expect(doubleTaps, equals(0));

        await tester.pump(const Duration(milliseconds: 50));
        await tester.tap(target);
        await tester.pump(const Duration(milliseconds: 1));
        expect(doubleTaps, equals(1));
        expect(singleTaps, equals(1));

        await tester.pump(const Duration(milliseconds: 50));
        await tester.tap(target);
        await tester.pump(const Duration(milliseconds: 1));
        expect(singleTaps, equals(2));
        expect(doubleTaps, equals(1));

        await tester.pump(const Duration(milliseconds: 350));
        await tester.tap(target);
        await tester.pump(const Duration(milliseconds: 1));
        expect(singleTaps, equals(3));
        expect(doubleTaps, equals(1));
      },
    );

    testWidgets(
      '(b.4) TonaZeroLatencyTap.ink preserves Material InkWell styling, fires onTap in 1 ms, and supports double-tap-only mode',
      (WidgetTester tester) async {
        var inkSingleTaps = 0;
        var inkDoubleTaps = 0;
        var doubleOnlyFires = 0;

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: Column(
                children: <Widget>[
                  TonaZeroLatencyTap.ink(
                    key: const Key('ink_dual_zlt'),
                    borderRadius: BorderRadius.circular(5.0),
                    hoverColor: const Color(0x2200E5FF),
                    onTap: () => inkSingleTaps++,
                    onDoubleTap: () => inkDoubleTaps++,
                    child: const SizedBox(width: 96.0, height: 32.0),
                  ),
                  TonaZeroLatencyTap.ink(
                    key: const Key('ink_double_only_zlt'),
                    borderRadius: BorderRadius.circular(5.0),
                    onDoubleTap: () => doubleOnlyFires++,
                    child: const SizedBox(width: 96.0, height: 32.0),
                  ),
                  TonaZeroLatencyTap.ink(
                    gestureKey: const Key('ink_gesture_key_zlt'),
                    borderRadius: BorderRadius.circular(5.0),
                    onTap: () => inkSingleTaps++,
                    onDoubleTap: () => inkDoubleTaps++,
                    child: const SizedBox(width: 96.0, height: 32.0),
                  ),
                ],
              ),
            ),
          ),
        );

        final dualFinder = find.byKey(const Key('ink_dual_zlt'));
        final innerInkWell = tester.widget<InkWell>(
          find.descendant(of: dualFinder, matching: find.byType(InkWell)),
        );
        expect(innerInkWell.borderRadius, equals(BorderRadius.circular(5.0)));
        expect(innerInkWell.onDoubleTap, isNull);

        final gestureKeyFinder = find.byKey(const Key('ink_gesture_key_zlt'));
        final directInkWell = tester.widget<InkWell>(gestureKeyFinder);
        expect(directInkWell.borderRadius, equals(BorderRadius.circular(5.0)));

        // Back-to-back 0ms FakeAsync taps fire single-tap then double-tap cleanly.
        await tester.tap(gestureKeyFinder);
        await tester.tap(gestureKeyFinder);
        expect(inkSingleTaps, equals(1));
        expect(inkDoubleTaps, equals(1));

        inkSingleTaps = 0;
        inkDoubleTaps = 0;
        await tester.tap(dualFinder);
        await tester.pump(const Duration(milliseconds: 1));
        expect(inkSingleTaps, equals(1));
        expect(inkDoubleTaps, equals(0));

        await tester.pump(const Duration(milliseconds: 50));
        await tester.tap(dualFinder);
        await tester.pump(const Duration(milliseconds: 1));
        expect(inkDoubleTaps, equals(1));

        final doubleOnlyFinder = find.byKey(const Key('ink_double_only_zlt'));
        await tester.tap(doubleOnlyFinder);
        await tester.pump(const Duration(milliseconds: 1));
        expect(doubleOnlyFires, equals(0));

        await tester.pump(const Duration(milliseconds: 50));
        await tester.tap(doubleOnlyFinder);
        await tester.pump(const Duration(milliseconds: 1));
        expect(doubleOnlyFires, equals(1));
      },
    );

    testWidgets(
      '(c) Mounted TonaLiveStudioApp Mix Console dual-gesture controls respond to single tap in 1 ms and double-tap reset within 50 ms',
      (WidgetTester tester) async {
        await tester.binding.setSurfaceSize(const Size(1440, 900));
        tester.view.physicalSize = const Size(1440, 900);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() async {
          await tester.binding.setSurfaceSize(null);
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final storageDir = Directory(
          '../target/m26_6_test_${DateTime.now().microsecondsSinceEpoch}',
        )..createSync(recursive: true);
        addTearDown(() {
          if (storageDir.existsSync()) {
            storageDir.deleteSync(recursive: true);
          }
        });

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(storageDirPath: storageDir.path),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.setViewMode(StudioViewMode.mix);
        controller.selectWorkbenchTab(StudioWorkbenchTab.pianoRoll);
        final firstTrackId = controller.arrangementTrackStrips.first.trackId;
        controller.setTrackSend(firstTrackId, 0, -12.0);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        final returnBusA = find.byKey(const Key('mixer_return_bus_a_badge'));
        expect(returnBusA, findsOneWidget);
        await tester.ensureVisible(returnBusA);
        await tester.pumpAndSettle();

        await tester.tap(returnBusA);
        await tester.pump(const Duration(milliseconds: 1));
        expect(controller.activeTab, equals(StudioWorkbenchTab.devices));
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == firstTrackId)
              .sendADb,
          closeTo(-12.0, 0.05),
        );

        await tester.pump(const Duration(milliseconds: 50));
        await tester.tap(returnBusA);
        await tester.pump(const Duration(milliseconds: 1));
        expect(
          controller.arrangementTrackStrips
              .firstWhere((s) => s.trackId == firstTrackId)
              .sendADb,
          closeTo(-48.0, 0.05),
        );

        final limiterBadge = find.byKey(
          const Key('master_limiter_toggle_badge'),
        );
        expect(limiterBadge, findsOneWidget);
        controller.setMasterLimiterCeiling(-1.0);
        await tester.pumpAndSettle();
        expect(controller.masterLimiterCeilingDb, closeTo(-1.0, 0.05));

        await tester.tap(limiterBadge);
        await tester.pump(const Duration(milliseconds: 1));
        expect(controller.masterLimiterCeilingDb, closeTo(0.0, 0.05));

        await tester.pump(const Duration(milliseconds: 50));
        await tester.tap(limiterBadge);
        await tester.pump(const Duration(milliseconds: 1));
        expect(controller.masterLimiterCeilingDb, closeTo(-1.0, 0.05));
      },
    );

    test(
      '(d) Structural gate: 0 '
      'StackedDetail'
      'Container/'
      'Tona'
      'StudioApp refs, 0 dual onTap+onDoubleTap InkWell/GestureDetector calls in lib/, and modular line budgets',
      () {
        final libDir = Directory('lib');
        expect(libDir.existsSync(), isTrue);
        expect(
          File(
            'lib/src/features/arranger/'
            'stacked_detail_'
            'container.dart',
          ).existsSync(),
          isFalse,
        );
        expect(
          File(
            'lib/src/core/widgets/tona_zero_latency_tap.dart',
          ).readAsLinesSync().length,
          lessThan(250),
        );

        const modularizedBudgets = <String>[
          'lib/src/features/studio/live_studio_app_shell.dart',
          'lib/src/features/studio/web_embed_player_card.dart',
          'lib/src/features/sequencer/sampler_chop_widgets.dart',
          'lib/src/features/live_performance/live_arranger_module_library_part.dart',
          'lib/src/core/bridge/tona_studio_controller.dart',
          'test/m14438_dogfood_device_curves_bpf_reset_eq_type_and_mod_route_depth_test.dart',
        ];
        for (final rel in modularizedBudgets) {
          expect(
            File(rel).readAsLinesSync().length,
            lessThan(900),
            reason: '$rel must stay < 900 lines',
          );
        }

        final deadShellHits = <String>[];
        final dualTapViolations = <String>[];
        final overCeilingFiles = <String>[];

        for (final entity in libDir.listSync(recursive: true)) {
          if (entity is! File || !entity.path.endsWith('.dart')) {
            continue;
          }
          final src = entity.readAsStringSync();
          final lineCount = '\n'.allMatches(src).length + 1;
          if (lineCount >= 1199) {
            overCeilingFiles.add('${entity.path} ($lineCount lines)');
          }
          if (src.contains(
                'StackedDetail'
                'Container',
              ) ||
              src.contains(
                'Tona'
                'StudioApp',
              )) {
            deadShellHits.add(entity.path);
          }
          dualTapViolations.addAll(
            _findDualTapViolationsInFile(entity.path, src),
          );
        }

        expect(overCeilingFiles, isEmpty);
        expect(deadShellHits, isEmpty);
        expect(dualTapViolations, isEmpty);
      },
    );
  });
}

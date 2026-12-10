import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';

void main() {
  setUp(() {
    browserStorageClear();
  });

  group('Incoming URL song loading, confirmation prompt & non-example #tona= links', () {
    test(
      '1. #tona= raw-deflate base64url round-trips arbitrary non-example songs cleanly',
      () async {
        const customSong = '''
// Midnight Mall 1995 — Custom Non-Example Vaporwave
bpm: 88
root: Eb2
scale: #minor
harmony [Ebm9:2bars Abm9:2bars]
lead = PolySynth(waveform: #saw, cutoff: 1.6khz)
#hook 4bars { lead [Eb4 G4 Bb4 Db5]/4 }
song { #hook }
''';
        final encoded = await encodeEmbeddedTonaPayload(customSong);
        expect(encoded, isNotEmpty);
        expect(encoded.contains('='), isFalse);
        expect(encoded.contains('+'), isFalse);
        expect(encoded.contains('/'), isFalse);

        final frag = TonaDeepLink.buildEmbeddedSongFragment(
          compressedPayload: encoded,
          title: 'Midnight Mall 1995',
        );
        final parsed = TonaDeepLink.parse('https://tona.local/#$frag');
        expect(parsed.hasEmbeddedSong, isTrue);
        expect(parsed.hasActionableTarget, isTrue);
        expect(parsed.songTitle, equals('Midnight Mall 1995'));

        final decoded = await decodeEmbeddedTonaPayload(
          parsed.embeddedTonaPayload!,
        );
        expect(decoded, equals(customSong));
        expect(
          TonaDeepLink.extractSongTitleFromSource(customSong),
          equals('Midnight Mall 1995'),
        );
      },
    );

    test(
      '2. CollaborationAndServerPreferences no longer freezes default runtime origin in JSON',
      () {
        const defaults = CollaborationAndServerPreferences();
        final json = defaults.toJson();
        expect(json['custom_server_http_url'], equals(''));
        expect(json['custom_server_ws_url'], equals(''));

        // Legacy polluted localStorage in localOfflineOnly mode follows live page origin.
        final hydrated =
            CollaborationAndServerPreferences.fromJson(const <String, dynamic>{
              'backend_mode': 'localOfflineOnly',
              'custom_server_http_url': 'http://old-host.example:9999',
              'custom_server_ws_url': 'ws://old-host.example:9999',
            }, baseUri: Uri.parse('http://new-host.example:3000/'));
        expect(
          hydrated.resolveHttpUrl(
            baseUri: Uri.parse('http://new-host.example:3000/'),
          ),
          equals('http://new-host.example:3000'),
        );
        expect(
          hydrated.resolveWsUrl(
            baseUri: Uri.parse('http://new-host.example:3000/'),
          ),
          equals('ws://new-host.example:3000'),
        );
      },
    );

    test(
      '3. Opening #tona= on starter loads directly; opening over existing song prompts & respects Keep/Load',
      () async {
        const songA = '''
// Song Alpha — Existing Work
bpm: 92
bass = PolySynth(waveform: #saw, cutoff: 800hz)
#a 2bars { bass [C2 C2 G2 Bb2]/4 }
song { #a }
''';
        const songB = '''
// Song Beta — Shared Non-Example Link
bpm: 86
lead = PolySynth(waveform: #triangle, cutoff: 1.5khz)
#b 2bars { lead [Eb4 Gb4 Bb4 Db5]/4 }
song { #b }
''';
        final encodedA = await encodeEmbeddedTonaPayload(songA);
        final encodedB = await encodeEmbeddedTonaPayload(songB);

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          initialScript: AppConstants.defaultStarterScript,
        );
        addTearDown(controller.dispose);

        // Fresh starter -> loads Song A immediately without prompting.
        final loadedA = await controller.handleIncomingUrlTarget(
          Uri.parse('https://tona.local/#tona=$encodedA'),
          promptIfReplacingExisting: true,
        );
        expect(loadedA, isTrue);
        expect(controller.pendingIncomingSongPrompt.value, isNull);
        expect(controller.sourceCode.trim(), equals(songA.trim()));

        // Existing non-starter Song A -> opening Song B prompts instead of clobbering.
        final loadedB = await controller.handleIncomingUrlTarget(
          Uri.parse('https://tona.local/#tona=$encodedB'),
          promptIfReplacingExisting: true,
        );
        expect(loadedB, isFalse);
        final prompt = controller.pendingIncomingSongPrompt.value;
        expect(prompt, isNotNull);
        expect(prompt!.incomingTitle, equals('Song Beta'));
        expect(prompt.currentTitle, equals('Song Alpha'));
        expect(prompt.sourceKind, equals(IncomingSongSourceKind.embeddedLink));
        expect(controller.sourceCode.trim(), equals(songA.trim()));

        // Keep Current dismisses prompt and leaves Song A intact.
        controller.dismissPendingIncomingSongLoad();
        expect(controller.pendingIncomingSongPrompt.value, isNull);
        expect(controller.sourceCode.trim(), equals(songA.trim()));

        // Re-trigger and confirm Load New Song -> switches to Song B.
        await controller.handleIncomingUrlTarget(
          Uri.parse('https://tona.local/#tona=$encodedB'),
          promptIfReplacingExisting: true,
        );
        expect(controller.pendingIncomingSongPrompt.value, isNotNull);
        await controller.confirmPendingIncomingSongLoad();
        expect(controller.pendingIncomingSongPrompt.value, isNull);
        expect(controller.sourceCode.trim(), equals(songB.trim()));
      },
    );

    test(
      '4. Opening ?s=<id> hydrates via GET /api/sessions/<id> and prompts when replacing existing work',
      () async {
        const existingLocal = '''
// Existing Local Jam — Draft
bpm: 120
k = Drum(#kick)
#a 1bar { k [X _ X _]/4 }
song { #a }
''';
        const remoteSong = '''
// Neon Horizon — Remote Session
bpm: 88
lead = PolySynth(waveform: #saw, cutoff: 1.4khz)
#hook 2bars { lead [F4 Ab4 C5 Eb5]/4 }
song { #hook }
''';
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          initialScript: existingLocal,
        );
        addTearDown(controller.dispose);
        controller.setSessionCreateHttpClientFactory(
          () => MockClient((http.Request req) async {
            if (req.method == 'GET' &&
                req.url.path == '/api/sessions/neon_horizon') {
              return http.Response.bytes(
                utf8.encode(
                  jsonEncode(<String, Object?>{
                    'session_hash': 'neon_horizon',
                    'title': 'Neon Horizon',
                    'revision': 7,
                    'source': remoteSong,
                    'sha256_hex': 'abc123',
                    'files': const <String, String>{},
                    'peers': const <Object?>[],
                    'lens': const <String, Object?>{},
                  }),
                ),
                200,
                headers: const <String, String>{
                  'content-type': 'application/json',
                },
              );
            }
            return http.Response('not found', 404);
          }),
        );

        final immediate = await controller.handleIncomingUrlTarget(
          Uri.parse('http://example.local:3000/?s=neon_horizon#s=neon_horizon'),
          promptIfReplacingExisting: true,
        );
        expect(immediate, isFalse);
        final prompt = controller.pendingIncomingSongPrompt.value;
        expect(prompt, isNotNull);
        expect(prompt!.incomingTitle, equals('Neon Horizon'));
        expect(prompt.currentTitle, equals('Existing Local Jam'));
        expect(prompt.sessionHash, equals('neon_horizon'));
        expect(controller.sourceCode.trim(), equals(existingLocal.trim()));

        await controller.confirmPendingIncomingSongLoad();
        expect(controller.pendingIncomingSongPrompt.value, isNull);
        expect(controller.sourceCode.trim(), equals(remoteSong.trim()));
        expect(controller.sessionHash, equals('neon_horizon'));
      },
    );

    testWidgets(
      '5. TonaLiveStudioApp renders incoming song confirmation dialog and loads on tap',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1440, 900);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(tester.view.resetPhysicalSize);

        const songA = '''
// Current Song — Local
bpm: 100
k = Drum(#kick)
#a 1bar { k [X _ X _]/4 }
song { #a }
''';
        const songB = '''
// Incoming Vapor — Shared Link
bpm: 88
lead = PolySynth(waveform: #saw, cutoff: 1.5khz)
#b 1bar { lead [F4 Ab4 C5 Eb5]/4 }
song { #b }
''';
        final encodedB = await encodeEmbeddedTonaPayload(songB);
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          initialScript: songA,
        );
        addTearDown(controller.dispose);

        await tester.pumpWidget(TonaLiveStudioApp(controller: controller));
        await tester.pumpAndSettle();

        await controller.handleIncomingUrlTarget(
          Uri.parse('https://tona.local/#tona=$encodedB'),
          promptIfReplacingExisting: true,
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('incoming_song_confirm_dialog')),
          findsOneWidget,
        );
        expect(find.text('Load "Incoming Vapor"?'), findsOneWidget);
        expect(
          find.byKey(const Key('incoming_song_keep_current_btn')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('incoming_song_load_new_btn')),
          findsOneWidget,
        );

        await tester.tap(find.byKey(const Key('incoming_song_load_new_btn')));
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('incoming_song_confirm_dialog')),
          findsNothing,
        );
        expect(controller.sourceCode.trim(), equals(songB.trim()));
      },
    );

    test(
      '6. Placeholder server title ("Untitled Tona Session") yields to song header comment',
      () {
        const song = '''
// Neon Arcade 1994 — Slowed 4-on-the-Floor Hypnotic Vaporwave
bpm: 76
''';
        expect(
          TonaStudioIncomingUrlExt.resolveSongDisplayTitle(
            explicitTitle: 'Untitled Tona Session',
            source: song,
            fallbackId: 'neon_arcade_1994_vaporwave',
          ),
          equals('Neon Arcade 1994'),
        );
      },
    );
  });
}

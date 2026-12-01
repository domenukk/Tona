import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';
import 'package:tona/src/core/view_models/collab_view_model.dart';
import 'package:tona/src/features/preferences/preferences_modal.dart';

import 'test_font_loader.dart';

class _SilentWebAudioDriver extends WebAudioDriver {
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
}

class _InMemoryPrefsAdapter implements PreferencesStorageAdapter {
  final Map<String, String> files = <String, String>{};

  @override
  Future<String?> read(String scopeKey) async => files[scopeKey];

  @override
  Future<void> write(String scopeKey, String content) async {
    files[scopeKey] = content;
  }

  @override
  Future<void> delete(String scopeKey) async {
    files.remove(scopeKey);
  }
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  setUp(() {
    HttpOverrides.global = null;
  });

  group('ML.82 Server Auth Token, HTTP->WS URL Derivation & WS Handshake', () {
    test(
      '1. resolveWsUrl derives ws:// and wss:// from customServerHttpUrl across direct construction, JSON round-trip, and copyWith',
      () {
        const httpRemote = CollaborationAndServerPreferences(
          backendMode: StudioBackendMode.customRemoteServer,
          customServerHttpUrl: 'http://remote.example:3000',
        );
        expect(
          httpRemote.resolveWsUrl(baseUri: Uri.file('/tmp/tona')),
          equals('ws://remote.example:3000'),
        );
        expect(
          httpRemote.customServerWsUrl,
          equals('ws://remote.example:3000'),
        );

        const httpsRemote = CollaborationAndServerPreferences(
          backendMode: StudioBackendMode.customRemoteServer,
          customServerHttpUrl: 'https://remote.example:8443/vibe/',
        );
        expect(
          httpsRemote.resolveWsUrl(baseUri: Uri.file('/tmp/tona')),
          equals('wss://remote.example:8443/vibe'),
        );
        expect(
          httpsRemote.customServerWsUrl,
          equals('wss://remote.example:8443/vibe'),
        );

        // Updating customServerHttpUrl after a legacy JSON round-trip re-derives WS scheme/origin cleanly
        final hydratedDefault = CollaborationAndServerPreferences.fromJson(
          const CollaborationAndServerPreferences().toJson(),
        );
        final upgraded = hydratedDefault.copyWith(
          backendMode: StudioBackendMode.customRemoteServer,
          customServerHttpUrl: 'https://edge.tona.io:9443',
        );
        expect(upgraded.customServerWsUrl, equals('wss://edge.tona.io:9443'));
      },
    );

    test(
      '2. buildSessionWebSocketUri attaches RFC 3986 percent-encoded ?auth_token= without corrupting /ws/session/<hash> or base path',
      () {
        final startupUri = Uri.parse(
          'https://studio.tona.dev:8443/?auth_token=boot+tok/1=2&other=1#s=jam99',
        );
        final vm = CollabViewModel(
          store: StudioStore(),
          dispatchIntent: (_, {clientSeq}) => true,
          dispatchStudioEvent: (_) {},
          dispatchCommand: (_) {},
          startupUri: startupUri,
        );
        addTearDown(vm.dispose);

        expect(vm.authToken, equals('boot+tok/1=2'));
        final bootWs = vm.buildSessionWebSocketUri('jam99');
        expect(bootWs.scheme, equals('wss'));
        expect(bootWs.host, equals('studio.tona.dev'));
        expect(bootWs.port, equals(8443));
        expect(bootWs.path, equals('/ws/session/jam99'));
        expect(bootWs.query, equals('auth_token=boot%2Btok%2F1%3D2'));
        expect(bootWs.queryParameters['auth_token'], equals('boot+tok/1=2'));

        // Explicit complex token with +, /, =, :, &, %, and space over subpath base URL
        const rawComplexToken = 'vibe+sec/ret=42&k%9:prod token';
        final subpathWs = vm.buildSessionWebSocketUri(
          'room_alpha_01',
          customWsBaseUrl: 'wss://gateway.example.com/studio/',
          authToken: '  $rawComplexToken  ',
        );
        expect(subpathWs.path, equals('/studio/ws/session/room_alpha_01'));
        expect(
          subpathWs.query,
          equals('auth_token=vibe%2Bsec%2Fret%3D42%26k%259%3Aprod%20token'),
        );
        expect(
          subpathWs.queryParameters['auth_token'],
          equals(rawComplexToken),
        );

        // Empty token omits ?auth_token completely
        vm.setAuthToken('');
        final unauthWs = vm.buildSessionWebSocketUri(
          'room_alpha_01',
          customWsBaseUrl: 'ws://127.0.0.1:18099',
        );
        expect(
          unauthWs.toString(),
          equals('ws://127.0.0.1:18099/ws/session/room_alpha_01'),
        );
      },
    );

    test(
      '3. TonaRustBridge and StudioExportFileSaver.fetchWebText attach Authorization: Bearer <token> against real HTTP server',
      () async {
        const expectedToken = 'tok_ml82_live+secret/99=';
        final seenCommandAuthHeaders = <String?>[];
        final seenStatusAuthHeaders = <String?>[];
        final seenSessionHeaders = <String?>[];

        final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
        addTearDown(() => server.close(force: true));
        server.listen((HttpRequest req) async {
          final authHeader = req.headers.value('authorization');
          if (req.uri.path == '/api/tona/command' ||
              req.uri.path == '/api/vibe/command') {
            seenCommandAuthHeaders.add(authHeader);
            seenSessionHeaders.add(req.headers.value('x-tona-session-id'));
            if (authHeader != 'Bearer $expectedToken') {
              req.response.statusCode = HttpStatus.unauthorized;
              req.response.write('{"status":"error","message":"Unauthorized"}');
              await req.response.close();
              return;
            }
            req.response.statusCode = HttpStatus.ok;
            req.response.headers.contentType = ContentType.json;
            req.response.write(
              '{"status":"module_catalog_loaded","modules":[]}',
            );
            await req.response.close();
            return;
          }
          if (req.uri.path == '/api/agent/status') {
            seenStatusAuthHeaders.add(authHeader);
            if (authHeader != 'Bearer $expectedToken') {
              req.response.statusCode = HttpStatus.unauthorized;
              await req.response.close();
              return;
            }
            req.response.statusCode = HttpStatus.ok;
            req.response.headers.contentType = ContentType.json;
            req.response.write('{"models":["gemini-pro-studio"]}');
            await req.response.close();
            return;
          }
          req.response.statusCode = HttpStatus.notFound;
          await req.response.close();
        });

        final baseUrl = 'http://127.0.0.1:${server.port}';
        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/force_http_transport_only.so',
          serverBaseUrl: baseUrl,
        );
        addTearDown(bridge.dispose);
        expect(bridge.isNativeFfiBound, isFalse);
        bridge.activeSessionHash = 'sess_ml82';

        // Without token -> 401 error
        final unauthResp = await bridge.executeCommand(const <String, dynamic>{
          'cmd': 'get_module_catalog',
        });
        expect(unauthResp['status'], equals('error'));
        expect(seenCommandAuthHeaders.last, isNull);

        // Configure token -> 200 OK with Authorization: Bearer <token>
        bridge.applyCustomServerUrls(authToken: '  $expectedToken  ');
        expect(bridge.authToken, equals(expectedToken));
        final authedResp = await bridge.executeCommand(const <String, dynamic>{
          'cmd': 'get_module_catalog',
        });
        expect(authedResp['status'], equals('module_catalog_loaded'));
        expect(seenCommandAuthHeaders.last, equals('Bearer $expectedToken'));
        expect(seenSessionHeaders.last, equals('sess_ml82'));

        // StudioExportFileSaver.fetchWebText (/api/agent/status probe) attaches Bearer token
        final unauthStatus = await StudioExportFileSaver.fetchWebText(
          '$baseUrl/api/agent/status',
        );
        expect(unauthStatus, isNull);
        expect(seenStatusAuthHeaders.last, isNull);

        final authedStatus = await StudioExportFileSaver.fetchWebText(
          '$baseUrl/api/agent/status',
          authToken: expectedToken,
        );
        expect(authedStatus, isNotNull);
        expect(
          PreferencesModal.parseAgentStatusOrModelsJson(authedStatus!),
          equals(const <String>['gemini-pro-studio']),
        );
        expect(seenStatusAuthHeaders.last, equals('Bearer $expectedToken'));
      },
    );

    test(
      '4. serverAuthToken persists strictly in device_config.json and NEVER leaks into createProjectSyncPayload(), StudioPreferences.toJson(), or buildShareableSessionUrl()',
      () async {
        const secretToken = 'super_secret_never_leak_token_98765';
        final adapter = _InMemoryPrefsAdapter();
        final store = StudioPreferencesStore(storage: adapter);
        await store.initialize();

        final configuredPrefs = const StudioPreferences().copyWith(
          collab: const CollaborationAndServerPreferences(
            backendMode: StudioBackendMode.customRemoteServer,
            customServerHttpUrl: 'https://studio.remote.io:9443',
            serverAuthToken: '  $secretToken  ',
          ),
        );
        expect(configuredPrefs.collab.serverAuthToken, equals(secretToken));

        await store.applyStudioPreferences(configuredPrefs);

        // 1. Project sync payload & project.json NEVER contain the secret token
        final syncPayload = store.createProjectSyncPayload();
        expect(jsonEncode(syncPayload), isNot(contains(secretToken)));
        expect(syncPayload.containsKey('server_auth_token'), isFalse);
        expect(syncPayload.containsKey('auth_token'), isFalse);
        expect(
          adapter.files[StudioPreferencesStore.projectPrefsFile] ?? '',
          isNot(contains(secretToken)),
        );
        expect(
          adapter.files[StudioPreferencesStore.userPrefsFile] ?? '',
          isNot(contains(secretToken)),
        );

        // 2. StudioPreferences.toJson() (forwarded into .tona metadata) NEVER contains secretToken
        expect(configuredPrefs.toJsonString(), isNot(contains(secretToken)));
        expect(
          adapter.files[StudioPreferencesStore.compositePrefsFile] ?? '',
          isNot(contains(secretToken)),
        );

        // 3. Device-local device_config.json DOES persist and restore serverAuthToken locally
        expect(
          adapter.files[StudioPreferencesStore.deviceConfigFile] ?? '',
          contains(secretToken),
        );
        final reloadedStore = StudioPreferencesStore(storage: adapter);
        await reloadedStore.initialize();
        expect(
          reloadedStore.toStudioPreferences().collab.serverAuthToken,
          equals(secretToken),
        );

        // 4. Controller syncs URLs + token with forceOverrideExplicit: true, while share link omits token
        final bridge = TonaRustBridge.open(
          explicitLibraryPath: '/nonexistent/libtonalang.so',
          serverBaseUrl: 'http://127.0.0.1:8089',
          wsBaseUrl: 'ws://127.0.0.1:8089',
        );
        final controller = TonaStudioController(
          bridge: bridge,
          webAudioDriver: _SilentWebAudioDriver(),
          preferencesStore: reloadedStore,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        controller.updatePreferences(reloadedStore.toStudioPreferences());

        expect(bridge.serverBaseUrl, equals('https://studio.remote.io:9443'));
        expect(bridge.wsBaseUrl, equals('wss://studio.remote.io:9443'));
        expect(bridge.authToken, equals(secretToken));
        expect(controller.collab.authToken, equals(secretToken));

        final shareUrl = controller.buildShareableSessionUrl(
          sessionId: 'jamshare01',
        );
        expect(shareUrl, equals('https://studio.remote.io:9443/#s=jamshare01'));
        expect(shareUrl, isNot(contains(secretToken)));
        expect(shareUrl, isNot(contains('auth_token')));
      },
    );

    test(
      '5. Failed 401 WebSocket handshake logs error and clears isWsConnected, while valid ?auth_token= handshake upgrades cleanly',
      () async {
        const validWsToken = 'ws+valid/tok=1';
        final receivedUpgradeQueries = <String>[];

        final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
        addTearDown(() => server.close(force: true));
        server.listen((HttpRequest req) async {
          receivedUpgradeQueries.add(req.uri.query);
          final tok = req.uri.queryParameters['auth_token'];
          if (tok != validWsToken) {
            req.response.statusCode = HttpStatus.unauthorized;
            req.response.headers.set(
              'WWW-Authenticate',
              'Bearer realm="tona-server"',
            );
            req.response.write('{"error":"Unauthorized"}');
            await req.response.close();
            return;
          }
          final ws = await WebSocketTransformer.upgrade(req);
          ws.listen(
            (_) {},
            onError: (Object err) {
              debugPrint('[TestWsServer] client socket error: $err');
            },
          );
        });

        final logs = <String>[];
        final origDebugPrint = debugPrint;
        debugPrint = (String? message, {int? wrapWidth}) {
          if (message != null) logs.add(message);
        };
        addTearDown(() {
          debugPrint = origDebugPrint;
        });

        final vm = CollabViewModel(
          store: StudioStore(),
          dispatchIntent: (_, {clientSeq}) => true,
          dispatchStudioEvent: (_) {},
          dispatchCommand: (_) {},
        );
        addTearDown(vm.dispose);

        // (a) Wrong/missing token -> 401 handshake rejected -> logged & isWsConnected cleared to false
        vm.connectWebSocketSession(
          'jam401',
          customWsBaseUrl: 'ws://127.0.0.1:${server.port}',
          authToken: 'wrong_token',
        );
        for (int i = 0; i < 30 && vm.isWsConnected; i++) {
          await Future<void>.delayed(const Duration(milliseconds: 20));
        }
        expect(vm.isWsConnected, isFalse);
        expect(
          logs.any(
            (String l) =>
                l.contains('[CollabViewModel] WebSocket handshake failed:'),
          ),
          isTrue,
        );

        // (b) Valid special-char token -> 101 Switching Protocols -> stays connected
        vm.connectWebSocketSession(
          'jam200',
          customWsBaseUrl: 'ws://127.0.0.1:${server.port}',
          authToken: validWsToken,
        );
        await Future<void>.delayed(const Duration(milliseconds: 80));
        expect(vm.isWsConnected, isTrue);
        expect(
          receivedUpgradeQueries.last,
          equals('auth_token=ws%2Bvalid%2Ftok%3D1'),
        );
      },
    );

    testWidgets(
      '6. Mounted PreferencesModal Collaboration tab renders & updates server HTTP URL and obscured auth token field into controller & bridge',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280, 820);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final bridge = TonaRustBridge.open(
          serverBaseUrl: 'http://127.0.0.1:8089',
          wsBaseUrl: 'ws://127.0.0.1:8089',
        );
        final controller = TonaStudioController(
          bridge: bridge,
          webAudioDriver: _SilentWebAudioDriver(),
          preferencesStore: StudioPreferencesStore(
            storage: _InMemoryPrefsAdapter(),
          ),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);

        StudioPreferences? savedPrefs;
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: PreferencesModal(
                initialPreferences: controller.preferences,
                controller: controller,
                initialTabName: 'collab',
                onSavePreferences: (StudioPreferences updated) {
                  savedPrefs = updated;
                },
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final urlFieldFinder = find.byKey(
          const ValueKey<String>(
            'pref_textfield_Collaborative Server HTTP URL',
          ),
        );
        final authFieldFinder = find.byKey(
          AppConstants.prefCollabAuthTokenFieldKey,
        );
        expect(urlFieldFinder, findsOneWidget);
        expect(authFieldFinder, findsOneWidget);

        final authEditable = tester.widget<EditableText>(
          find.descendant(
            of: authFieldFinder,
            matching: find.byType(EditableText),
          ),
        );
        expect(authEditable.obscureText, isTrue);

        await tester.enterText(
          urlFieldFinder,
          'https://collab.tona.example:8443',
        );
        await tester.enterText(authFieldFinder, '  ui_entered_secret_77  ');
        await tester.pump();

        await tester.tap(find.byKey(const Key('pref_close_btn')));
        await tester.pumpAndSettle();

        expect(savedPrefs, isNotNull);
        expect(
          savedPrefs!.collab.customServerHttpUrl,
          equals('https://collab.tona.example:8443'),
        );
        expect(
          savedPrefs!.collab.customServerWsUrl,
          equals('wss://collab.tona.example:8443'),
        );
        expect(
          savedPrefs!.collab.serverAuthToken,
          equals('ui_entered_secret_77'),
        );
        expect(
          bridge.serverBaseUrl,
          equals('https://collab.tona.example:8443'),
        );
        expect(bridge.wsBaseUrl, equals('wss://collab.tona.example:8443'));
        expect(bridge.authToken, equals('ui_entered_secret_77'));
        expect(controller.collab.authToken, equals('ui_entered_secret_77'));
      },
    );
  });
}

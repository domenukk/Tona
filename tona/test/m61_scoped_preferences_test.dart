import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/core/store/studio_preferences_store.dart';

/// Test storage adapter for in-memory scoped persistence.
class InMemoryPreferencesStorage implements PreferencesStorageAdapter {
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
  TestWidgetsFlutterBinding.ensureInitialized();

  group('M6.1 Scoped Preferences Partitioning', () {
    test('DeviceConfig serialization and defaults match specification', () {
      const config = DeviceConfig();
      expect(config.audioOutputDeviceId, 'default');
      expect(config.audioInputDeviceId, 'default');
      expect(config.sampleRate, 48000);
      expect(config.bufferSize, 128);
      expect(config.enabledOutputChannels, const <bool>[
        true,
        true,
        true,
        true,
      ]);
      expect(config.masterMonitorTrimDb, 0.0);
      expect(config.midiInputDeviceId, 'default');
      expect(config.midiOutputDeviceId, 'default');
      expect(config.enableMpe, isTrue);
      expect(config.sendMidiClock, isFalse);
      expect(config.midiCcLearnTable, isEmpty);
      expect(config.uiScale, 1.0);
      expect(config.uiLayoutScalePercent, 100);
      expect(config.highContrastOledMode, isFalse);
      expect(config.enableGpuShaderStage, isTrue);
      expect(config.fpsCap, 60);
      expect(config.localStoragePath, '~/TonaProjects');

      final json = config.toJson();
      expect(json['sample_rate'], 48000);
      expect(json['buffer_size'], 128);
      expect(json['ui_scale'], 1.0);
      expect(json['fps_cap'], 60);
      expect(json['enable_gpu_shader_stage'], isTrue);

      final roundTrip = DeviceConfig.fromJson(json);
      expect(roundTrip.sampleRate, 48000);
      expect(roundTrip.bufferSize, 128);
      expect(roundTrip.uiScale, 1.0);
      expect(roundTrip.uiLayoutScalePercent, 100);
      expect(roundTrip.enableGpuShaderStage, isTrue);
      expect(roundTrip.highContrastOledMode, isFalse);
    });

    test('UserPrefs serialization and defaults match specification', () {
      const prefs = UserPrefs();
      expect(prefs.themePreset, StudioThemePreset.nordicObsidian);
      expect(prefs.accentColor, const Color(0xFF00E5FF));
      expect(prefs.fontSize, 13.5);
      expect(prefs.editorLigatures, isTrue);
      expect(prefs.editorMinimap, isTrue);
      expect(prefs.editorRelativeLineNumbers, isFalse);
      expect(prefs.keymapProfile, 'Studio Live');
      expect(prefs.activeKeymapProfile, 'Studio Live');
      expect(prefs.customKeyBindings, isEmpty);
      expect(prefs.keyBindings, isEmpty);
      expect(prefs.displayName, 'Producer');
      expect(prefs.avatar, 'default_avatar.png');
      expect(prefs.agentEndpointUrl, isEmpty);
      expect(prefs.agentModelName, 'auto');
      expect(prefs.autoGenerateAuditionSnippet, isTrue);
      expect(prefs.streamTokenSpeed, 60);

      final json = prefs.toJson();
      expect(json['theme_preset'], 'nordicObsidian');
      expect(json['font_size'], 13.5);
      expect(json['editor_ligatures'], isTrue);
      expect(json['keymap_profile'], 'Studio Live');
      expect(json['display_name'], 'Producer');

      final roundTrip = UserPrefs.fromJson(json);
      expect(roundTrip.themePreset, StudioThemePreset.nordicObsidian);
      expect(roundTrip.fontSize, 13.5);
      expect(roundTrip.editorLigatures, isTrue);
      expect(roundTrip.keymapProfile, 'Studio Live');
      expect(roundTrip.displayName, 'Producer');

      final legacyMigrated = UserPrefs.fromJson(<String, Object?>{
        ...json,
        'keymap_profile': 'Ableton',
      });
      expect(legacyMigrated.keymapProfile, 'Studio Live');
    });

    test('ProjectPrefs serialization and defaults match specification', () {
      const project = ProjectPrefs();
      expect(project.bpm, 128.0);
      expect(project.meter, '4/4');
      expect(project.root, 'C');
      expect(project.scale, 'minor');
      expect(project.groove, 'straight');
      expect(project.defaultLaunchQuantize, '1 Bar');
      expect(project.defaultQuantizeGrid, '1 Bar');
      expect(project.defaultWarpAlgorithm, WarpAlgorithm.complexPro);
      expect(project.projectTitle, 'Untitled');
      expect(project.autoDuckMasterOnClip, isFalse);

      final json = project.toJson();
      expect(json['bpm'], 128.0);
      expect(json['meter'], '4/4');
      expect(json['default_launch_quantize'], '1 Bar');
      expect(json['default_warp_algorithm'], 'complexPro');

      final roundTrip = ProjectPrefs.fromJson(json);
      expect(roundTrip.bpm, 128.0);
      expect(roundTrip.meter, '4/4');
      expect(roundTrip.defaultLaunchQuantize, '1 Bar');
      expect(roundTrip.defaultWarpAlgorithm, WarpAlgorithm.complexPro);
    });

    test(
      'StudioPreferences 3-scope model exposes designated fields and defaults',
      () {
        const prefs = StudioPreferences();
        expect(prefs.uiLayoutScalePercent, 100);
        expect(prefs.autoDuckMasterOnClip, isFalse);
        expect(prefs.defaultQuantizeGrid, '1 Bar');
        expect(prefs.enableGpuShaderStage, isTrue);
        expect(prefs.keyBindings, isEmpty);
        expect(prefs.activeKeymapProfile, 'Studio Live');
        expect(prefs.uiScale, 1.0);
        expect(prefs.sampleRate, 48000);
        expect(prefs.bufferSize, 128);
        expect(prefs.bpm, 128.0);
        expect(prefs.meter, '4/4');
        expect(prefs.projectTitle, 'Untitled');
      },
    );

    test(
      'StudioPreferencesStore persists device config only to device_config.json',
      () async {
        final storage = InMemoryPreferencesStorage();
        final store = StudioPreferencesStore(storage: storage);
        await store.initialize();

        // Update a device setting (buffer size and ui scale)
        await store.updateDeviceConfig(
          store.deviceConfig.copyWith(bufferSize: 256, uiScale: 1.25),
        );

        expect(
          storage.files.containsKey(StudioPreferencesStore.deviceConfigFile),
          isTrue,
        );
        expect(
          storage.files.containsKey(StudioPreferencesStore.userPrefsFile),
          isFalse,
        );
        expect(
          storage.files.containsKey(StudioPreferencesStore.projectPrefsFile),
          isFalse,
        );

        final deviceJson =
            jsonDecode(storage.files[StudioPreferencesStore.deviceConfigFile]!)
                as Map<String, dynamic>;
        expect(deviceJson['buffer_size'], 256);
        expect(deviceJson['ui_scale'], 1.25);
        // Ensure user and project fields are NOT in device_config.json
        expect(deviceJson.containsKey('theme_preset'), isFalse);
        expect(deviceJson.containsKey('bpm'), isFalse);
        expect(deviceJson.containsKey('display_name'), isFalse);
      },
    );

    test(
      'StudioPreferencesStore persists user prefs only to user_prefs.json',
      () async {
        final storage = InMemoryPreferencesStorage();
        final store = StudioPreferencesStore(storage: storage);
        await store.initialize();

        // Update user prefs
        await store.updateUserPrefs(
          store.userPrefs.copyWith(
            themePreset: StudioThemePreset.cyberpunkSynthwave,
            displayName: 'CyberArtist',
            editorRelativeLineNumbers: true,
          ),
        );

        expect(
          storage.files.containsKey(StudioPreferencesStore.userPrefsFile),
          isTrue,
        );
        expect(
          storage.files.containsKey(StudioPreferencesStore.deviceConfigFile),
          isFalse,
        );
        expect(
          storage.files.containsKey(StudioPreferencesStore.projectPrefsFile),
          isFalse,
        );

        final userJson =
            jsonDecode(storage.files[StudioPreferencesStore.userPrefsFile]!)
                as Map<String, dynamic>;
        expect(userJson['theme_preset'], 'cyberpunkSynthwave');
        expect(userJson['display_name'], 'CyberArtist');
        expect(userJson['editor_relative_line_numbers'], isTrue);
        // Ensure device and project fields are NOT in user_prefs.json
        expect(userJson.containsKey('buffer_size'), isFalse);
        expect(userJson.containsKey('bpm'), isFalse);
      },
    );

    test(
      'StudioPreferencesStore persists project prefs only to project.json',
      () async {
        final storage = InMemoryPreferencesStorage();
        final store = StudioPreferencesStore(storage: storage);
        await store.initialize();

        // Update project prefs
        await store.updateProjectPrefs(
          store.projectPrefs.copyWith(
            bpm: 140.0,
            root: 'F#',
            projectTitle: 'Banger Track',
          ),
        );

        expect(
          storage.files.containsKey(StudioPreferencesStore.projectPrefsFile),
          isTrue,
        );
        expect(
          storage.files.containsKey(StudioPreferencesStore.deviceConfigFile),
          isFalse,
        );
        expect(
          storage.files.containsKey(StudioPreferencesStore.userPrefsFile),
          isFalse,
        );

        final projectJson =
            jsonDecode(storage.files[StudioPreferencesStore.projectPrefsFile]!)
                as Map<String, dynamic>;
        expect(projectJson['bpm'], 140.0);
        expect(projectJson['root'], 'F#');
        expect(projectJson['project_title'], 'Banger Track');
        // Ensure device and user fields are NOT in project.json
        expect(projectJson.containsKey('buffer_size'), isFalse);
        expect(projectJson.containsKey('theme_preset'), isFalse);
      },
    );

    test(
      'Peer synchronization payload never leaks device or user settings',
      () async {
        final storage = InMemoryPreferencesStorage();
        final store = StudioPreferencesStore(storage: storage);
        await store.initialize();

        await store.updateDeviceConfig(
          store.deviceConfig.copyWith(
            bufferSize: 512,
            sampleRate: 96000,
            uiScale: 1.5,
          ),
        );
        await store.updateUserPrefs(
          store.userPrefs.copyWith(
            displayName: 'PrivateProducer',
            themePreset: StudioThemePreset.abletonDark,
          ),
        );
        await store.updateProjectPrefs(
          store.projectPrefs.copyWith(
            bpm: 132.0,
            meter: '3/4',
            defaultLaunchQuantize: '2 Bars',
          ),
        );

        // Generate the project-synced representation for collaborators
        final syncPayload = store.createProjectSyncPayload();

        // Verify project fields are included
        expect(syncPayload['bpm'], 132.0);
        expect(syncPayload['meter'], '3/4');
        expect(syncPayload['default_launch_quantize'], '2 Bars');

        // Verify device and user settings are STRICTLY absent
        expect(syncPayload.containsKey('buffer_size'), isFalse);
        expect(syncPayload.containsKey('sample_rate'), isFalse);
        expect(syncPayload.containsKey('ui_scale'), isFalse);
        expect(syncPayload.containsKey('audio_output_device_id'), isFalse);
        expect(syncPayload.containsKey('display_name'), isFalse);
        expect(syncPayload.containsKey('theme_preset'), isFalse);
        expect(syncPayload.containsKey('avatar'), isFalse);
        expect(syncPayload.containsKey('custom_key_bindings'), isFalse);
      },
    );

    test(
      'Peer A device configuration changes never mutate Peer B device configuration',
      () async {
        final storageA = InMemoryPreferencesStorage();
        final storageB = InMemoryPreferencesStorage();

        final peerA = StudioPreferencesStore(storage: storageA);
        final peerB = StudioPreferencesStore(storage: storageB);
        await peerA.initialize();
        await peerB.initialize();

        expect(peerA.deviceConfig.bufferSize, 128);
        expect(peerB.deviceConfig.bufferSize, 128);

        // Peer A updates local audio buffer size to 64 and UI scale to 1.25
        await peerA.updateDeviceConfig(
          peerA.deviceConfig.copyWith(bufferSize: 64, uiScale: 1.25),
        );
        expect(peerA.deviceConfig.bufferSize, 64);
        expect(peerA.deviceConfig.uiScale, 1.25);
        expect(peerB.deviceConfig.bufferSize, 128);
        expect(peerB.deviceConfig.uiScale, 1.0);

        // Peer A exports project sync payload and Peer B ingests it
        final peerASyncPayload = peerA.createProjectSyncPayload();
        await peerB.applyProjectSyncPayload(peerASyncPayload);

        // Peer B retains its own buffer size and ui scale untouched
        expect(peerB.deviceConfig.bufferSize, 128);
        expect(peerB.deviceConfig.uiScale, 1.0);
        expect(peerB.deviceConfig.uiLayoutScalePercent, 100);
      },
    );

    test('Peer A user prefs changes never mutate Peer B user prefs', () async {
      final storageA = InMemoryPreferencesStorage();
      final storageB = InMemoryPreferencesStorage();

      final peerA = StudioPreferencesStore(storage: storageA);
      final peerB = StudioPreferencesStore(storage: storageB);
      await peerA.initialize();
      await peerB.initialize();

      expect(peerA.userPrefs.themePreset, StudioThemePreset.nordicObsidian);
      expect(peerB.userPrefs.themePreset, StudioThemePreset.nordicObsidian);
      expect(peerA.userPrefs.keymapProfile, 'Studio Live');
      expect(peerB.userPrefs.keymapProfile, 'Studio Live');

      // Peer A changes theme to Cyberpunk Synthwave and keymap to Vim
      await peerA.updateUserPrefs(
        peerA.userPrefs.copyWith(
          themePreset: StudioThemePreset.cyberpunkSynthwave,
          keymapProfile: 'Vim',
          displayName: 'SynthHacker',
        ),
      );
      expect(peerA.userPrefs.themePreset, StudioThemePreset.cyberpunkSynthwave);
      expect(peerA.userPrefs.keymapProfile, 'Vim');
      expect(peerA.userPrefs.displayName, 'SynthHacker');

      // Peer A broadcasts project sync payload and Peer B ingests it
      final peerASyncPayload = peerA.createProjectSyncPayload();
      await peerB.applyProjectSyncPayload(peerASyncPayload);

      // Peer B's theme, keymap, and display name remain completely unmodified
      expect(peerB.userPrefs.themePreset, StudioThemePreset.nordicObsidian);
      expect(peerB.userPrefs.keymapProfile, 'Studio Live');
      expect(peerB.userPrefs.displayName, 'Producer');
    });

    test('Peer A project settings changes sync to Peer B', () async {
      final storageA = InMemoryPreferencesStorage();
      final storageB = InMemoryPreferencesStorage();

      final peerA = StudioPreferencesStore(storage: storageA);
      final peerB = StudioPreferencesStore(storage: storageB);
      await peerA.initialize();
      await peerB.initialize();

      // Initial BPM on both peers is default
      expect(peerA.projectPrefs.bpm, 128.0);
      expect(peerB.projectPrefs.bpm, 128.0);

      // Peer A updates BPM to 174.0, meter to 7/8, and project title
      await peerA.updateProjectPrefs(
        peerA.projectPrefs.copyWith(
          bpm: 174.0,
          meter: '7/8',
          projectTitle: 'Collab Neurofunk',
        ),
      );
      expect(peerA.projectPrefs.bpm, 174.0);
      expect(peerA.projectPrefs.meter, '7/8');
      expect(peerA.projectPrefs.projectTitle, 'Collab Neurofunk');

      // Peer A broadcasts project sync payload
      final syncPayload = peerA.createProjectSyncPayload();
      await peerB.applyProjectSyncPayload(syncPayload);

      // Peer B receives updated project settings
      expect(peerB.projectPrefs.bpm, 174.0);
      expect(peerB.projectPrefs.meter, '7/8');
      expect(peerB.projectPrefs.projectTitle, 'Collab Neurofunk');
    });

    test(
      'StudioPreferences scoped model sync roundtrip preserves local scopes',
      () {
        final localPrefs = const StudioPreferences().copyWith(
          device: const DeviceConfig(bufferSize: 256, uiScale: 1.25),
          user: const UserPrefs(
            displayName: 'LocalMusician',
            keymapProfile: 'Bitwig',
          ),
          project: const ProjectPrefs(
            bpm: 120.0,
            projectTitle: 'Local Session',
          ),
        );

        // Remote peer sends updated project settings
        final remotePayload = <String, dynamic>{
          'project': <String, dynamic>{
            'bpm': 160.0,
            'meter': '6/8',
            'root': 'A',
            'scale': 'dorian',
            'groove': 'swing',
            'default_launch_quantize': '1/8',
            'default_warp_algorithm': 'beats',
            'project_title': 'Remote Groove',
          },
        };

        final merged = localPrefs.applySyncPayload(remotePayload);

        // Project settings updated from remote
        expect(merged.project.bpm, 160.0);
        expect(merged.project.meter, '6/8');
        expect(merged.project.root, 'A');
        expect(merged.project.scale, 'dorian');
        expect(merged.project.projectTitle, 'Remote Groove');

        // Local device and user settings strictly preserved
        expect(merged.device.bufferSize, 256);
        expect(merged.device.uiScale, 1.25);
        expect(merged.user.displayName, 'LocalMusician');
        expect(merged.user.activeKeymapProfile, 'Bitwig');
      },
    );
  });
}

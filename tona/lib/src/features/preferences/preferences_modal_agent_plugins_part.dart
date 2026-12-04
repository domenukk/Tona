part of 'preferences_modal.dart';

extension _PreferencesModalAgentAndPluginsExt on _PreferencesModalState {
  Future<void> _discoverEndpointModels() async {
    var baseEndpoint = _prefs.agent.endpointUrl.trim();
    while (baseEndpoint.endsWith('/')) {
      baseEndpoint = baseEndpoint.substring(0, baseEndpoint.length - 1);
    }
    final getOverride = widget.httpGetOverride;
    if (!_isWeb && getOverride == null && baseEndpoint.isEmpty) {
      if (!mounted) return;
      updateState(() {
        _discoveredModels = widget.availableModels;
        _discoveryError = null;
        _modelDiscoveryStatus = 'Configure an endpoint URL to discover models';
      });
      return;
    }
    final modelsUrl = StudioPreferences.resolveModelsEndpointUrl(baseEndpoint);
    final authToken = _prefs.collab.serverAuthToken;
    if (_isWeb && getOverride == null) {
      final statusUrl =
          kIsWeb
              ? '/api/agent/status'
              : '${_prefs.collab.customServerHttpUrl}/api/agent/status';
      final statusBody =
          await StudioExportFileSaver.fetchWebText(
            statusUrl,
            authToken: authToken,
          ) ??
          await StudioExportFileSaver.fetchWebText(
            modelsUrl,
            authToken: authToken,
          );
      if (!mounted) return;
      if (statusBody != null && statusBody.trim().isNotEmpty) {
        final webModels = PreferencesModal.parseAgentStatusOrModelsJson(
          statusBody,
        );
        updateState(() {
          _discoveredModels = webModels;
          _discoveryError = null;
          _modelDiscoveryStatus = '${webModels.length} models connected';
        });
      } else {
        updateState(() {
          _discoveredModels = widget.availableModels;
          _discoveryError = null;
          _modelDiscoveryStatus =
              '${widget.availableModels.length} models connected';
        });
      }
      return;
    }
    try {
      final String responseBody;
      if (getOverride != null) {
        responseBody = await getOverride(modelsUrl);
      } else {
        final client =
            HttpClient()
              ..connectionTimeout = const Duration(milliseconds: 1200);
        try {
          final req = await client.getUrl(Uri.parse(modelsUrl));
          if (authToken.isNotEmpty) {
            req.headers.set(
              AppConstants.headerAuthorization,
              '${AppConstants.headerBearerPrefix}$authToken',
            );
          }
          final resp = await req.close().timeout(
            const Duration(milliseconds: 1200),
          );
          if (resp.statusCode != 200) {
            throw HttpException('HTTP ${resp.statusCode} from $modelsUrl');
          }
          responseBody = await resp.transform(utf8.decoder).join();
        } finally {
          client.close(force: true);
        }
      }
      final models = PreferencesModal.parseAgentStatusOrModelsJson(
        responseBody,
      );
      if (!mounted) return;
      updateState(() {
        _discoveredModels = models;
        _discoveryError = null;
        _modelDiscoveryStatus = '${models.length} models connected';
      });
    } on Object catch (err) {
      if (!mounted) return;
      updateState(() {
        _discoveryError = 'Endpoint unreachable ($modelsUrl): $err';
        _modelDiscoveryStatus = 'Discovery failed — see details below';
      });
    }
  }

  Widget _buildAgentTab() {
    final agent = _prefs.agent;
    final isLight =
        _studioTheme.mode == StudioThemeMode.abletonLight ||
        _studioTheme.background.computeLuminance() > 0.45;
    final errColor =
        isLight ? const Color(0xFFB91C1C) : AppConstants.statusError;
    final dynamicModels =
        _discoveredModels.isNotEmpty
            ? _discoveredModels
            : (widget.availableModels.isNotEmpty
                ? widget.availableModels
                : <String>[agent.modelName]);
    return ListView(
      children: <Widget>[
        _buildSectionTitle('AI Co-Producer & Bootstrapping Model'),
        const SizedBox(height: 12),
        _buildTextFieldRow(
          label: 'Custom API / Agent Proxy Endpoint',
          value: agent.endpointUrl,
          defaultValue: const AiCoProducerPreferences().endpointUrl,
          onChanged: (String val) {
            updateState(
              () =>
                  _prefs = _prefs.copyWith(
                    agent: agent.copyWith(endpointUrl: val),
                  ),
            );
            unawaited(_discoverEndpointModels());
          },
        ),
        const SizedBox(height: 10),
        Row(
          children: <Widget>[
            ElevatedButton.icon(
              key: const Key('pref_agent_discover_models_btn'),
              icon: TonaSvgIcon(
                TonaIcon.refresh,
                size: 14,
                color: isLight ? Colors.white : Colors.black,
              ),
              label: Text(
                'Refresh Models',
                style: TextStyle(
                  fontSize: 11,
                  height: 1.0,
                  fontWeight: FontWeight.w700,
                  color: isLight ? Colors.white : Colors.black,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
              style: ElevatedButton.styleFrom(
                backgroundColor: _activeCyan,
                foregroundColor: isLight ? Colors.white : Colors.black,
                minimumSize: const Size(0, 32.0),
                fixedSize: const Size.fromHeight(32.0),
                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                visualDensity: VisualDensity.compact,
                padding: const EdgeInsets.symmetric(horizontal: 12.0),
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(5.0),
                  side: BorderSide(color: _activeCyan, width: 0.8),
                ),
              ),
              onPressed: () => unawaited(_discoverEndpointModels()),
            ),
            const SizedBox(width: 10),
            Expanded(
              child: Align(
                alignment: Alignment.centerLeft,
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () => unawaited(_discoverEndpointModels()),
                  child: Container(
                    key: const Key('pref_agent_discovery_status_badge'),
                    height: 24.0,
                    padding: const EdgeInsets.symmetric(horizontal: 8.0),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        _modelDiscoveryStatus,
                        style: TextStyle(
                          fontSize: 11,
                          height: 1.0,
                          fontFamily: AppConstants.monoFontFamily,
                          color:
                              _discoveryError != null
                                  ? errColor
                                  : _studioTheme.secondaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ],
        ),
        if (_discoveryError != null) ...<Widget>[
          const SizedBox(height: 8),
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: () => updateState(() => _discoveryError = null),
            child: Container(
              key: const Key('pref_agent_discovery_error_banner'),
              constraints: const BoxConstraints(minHeight: 26.0),
              padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 7),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              child: Text(
                _discoveryError ?? '',
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.5,
                  height: 1.25,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color: errColor,
                ),
              ),
            ),
          ),
        ],
        const SizedBox(height: 16),
        _buildDropdownRow(
          key: const Key('pref_agent_model_dropdown'),
          label: 'Inference Model (Dynamic Discovery)',
          value: agent.modelName,
          defaultValue: dynamicModels.first,
          items: dynamicModels,
          onChanged: (String? val) {
            if (val != null) {
              updateState(
                () =>
                    _prefs = _prefs.copyWith(
                      agent: agent.copyWith(modelName: val),
                    ),
              );
              unawaited(
                widget.controller?.preferencesVm.configureAiAgent(
                      modelName: val,
                    ) ??
                    Future<void>.value(),
              );
            }
          },
        ),
        const SizedBox(height: 16),
        _buildSwitchRow(
          title: 'Auto-Generate 1-Bar Audition Snippets',
          subtitle:
              'Renders audio preview pills immediately when agent suggests chord/bass mutations',
          value: agent.autoGenerateAuditionSnippet,
          defaultValue: true,
          onChanged: (bool val) {
            updateState(
              () =>
                  _prefs = _prefs.copyWith(
                    agent: agent.copyWith(autoGenerateAuditionSnippet: val),
                  ),
            );
            unawaited(
              widget.controller?.preferencesVm.configureAiAgent(
                    autoGenerateAuditionSnippet: val,
                  ) ??
                  Future<void>.value(),
            );
          },
        ),
      ],
    );
  }

  Widget _buildMidiTab() {
    final midi = _prefs.midi;
    final midiService = MidiHardwareService.instance;
    final List<MidiDevice> connectedDevices = midiService.devices;
    final isLight =
        _studioTheme.mode == StudioThemeMode.abletonLight ||
        _studioTheme.background.computeLuminance() > 0.45;
    return ListView(
      children: <Widget>[
        _buildSectionTitle(
          _isWeb ? 'WebMIDI & Hardware Sync' : 'MIDI & Tempo Link Sync',
        ),
        const SizedBox(height: 12),
        Row(
          children: <Widget>[
            ElevatedButton.icon(
              key: const Key('pref_midi_connect_btn'),
              icon: TonaSvgIcon(
                TonaIcon.piano,
                size: 14,
                color: isLight ? Colors.white : Colors.black,
              ),
              label: Text(
                _isWeb ? 'Connect MIDI' : 'Rescan MIDI Ports',
                style: TextStyle(
                  fontSize: 11,
                  height: 1.0,
                  fontWeight: FontWeight.w700,
                  color: isLight ? Colors.white : Colors.black,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
              style: ElevatedButton.styleFrom(
                backgroundColor: _activeCyan,
                foregroundColor: isLight ? Colors.white : Colors.black,
                minimumSize: const Size(0, 32.0),
                fixedSize: const Size.fromHeight(32.0),
                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                visualDensity: VisualDensity.compact,
                padding: const EdgeInsets.symmetric(horizontal: 12.0),
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(5.0),
                ),
              ),
              onPressed: () async {
                await midiService.requestUserGestureAccess();
                if (mounted) updateState(() {});
              },
            ),
            const SizedBox(width: 10),
            Expanded(
              child: Text(
                connectedDevices.isEmpty
                    ? 'No MIDI hardware ports connected'
                    : '${connectedDevices.length} MIDI port${connectedDevices.length == 1 ? '' : 's'} active: '
                        '${connectedDevices.map((MidiDevice d) => d.name).join(', ')}',
                key: const Key('pref_midi_ports_status'),
                style: TextStyle(
                  fontSize: 11,
                  fontFamily: AppConstants.monoFontFamily,
                  color: _studioTheme.secondaryText,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ],
        ),
        const SizedBox(height: 12),
        _buildSwitchRow(
          title: 'Send MIDI Clock (24 PPQN)',
          subtitle:
              'Transmits real-time 0xF8 clock pulses to external hardware synths during playback',
          value: midi.sendMidiClock,
          defaultValue: false,
          onChanged: (bool val) {
            unawaited(
              widget.controller?.preferencesVm.configureMidi(
                    sendMidiClock: val,
                  ) ??
                  Future<void>.value(),
            );
            _updatePrefs(
              _prefs.copyWith(midi: midi.copyWith(sendMidiClock: val)),
            );
          },
        ),
        if (!_isWeb)
          _buildSwitchRow(
            title: 'Tempo Link Sync',
            subtitle:
                'Peer-to-peer tempo and beat synchronization over local network',
            value: midi.enableAbletonLink,
            defaultValue: false,
            onChanged: (bool val) {
              widget.controller?.toggleLinkSync(val);
              _updatePrefs(
                _prefs.copyWith(midi: midi.copyWith(enableAbletonLink: val)),
              );
            },
          ),
        _buildSwitchRow(
          title: 'MIDI Polyphonic Expression (MPE)',
          subtitle:
              'Per-note pitch bend, slide, and pressure from MPE hardware keyboards',
          value: midi.enableMpe,
          defaultValue: true,
          onChanged: (bool val) {
            unawaited(
              widget.controller?.preferencesVm.configureMidi(enableMpe: val) ??
                  Future<void>.value(),
            );
            _updatePrefs(_prefs.copyWith(midi: midi.copyWith(enableMpe: val)));
          },
        ),
      ],
    );
  }

  Widget _buildWarpTab() {
    final warp = _prefs.warp;
    return ListView(
      children: <Widget>[
        _buildSectionTitle('Elastic Audio Warping & Clip Launch'),
        const SizedBox(height: 12),
        _buildDropdownRow(
          label: 'Default Warp Algorithm',
          value: warp.defaultWarpAlgorithm.displayName,
          defaultValue:
              const RecordAndWarpPreferences().defaultWarpAlgorithm.displayName,
          items:
              WarpAlgorithm.values
                  .map((WarpAlgorithm w) => w.displayName)
                  .toList(),
          onChanged: (String? val) {
            if (val != null) {
              final algo = WarpAlgorithm.values.firstWhere(
                (WarpAlgorithm w) => w.displayName == val,
              );
              _updatePrefs(
                _prefs.copyWith(
                  warp: warp.copyWith(defaultWarpAlgorithm: algo),
                ),
              );
            }
          },
        ),
        const SizedBox(height: 16),
        _buildDropdownRow(
          label: 'Default Launch Quantization',
          value: warp.launchQuantization,
          defaultValue: const RecordAndWarpPreferences().launchQuantization,
          items: const <String>[
            'None',
            '1/16',
            '1/8',
            '1/4',
            '1 Bar',
            '2 Bars',
            '4 Bars',
          ],
          onChanged: (String? val) {
            if (val != null) {
              _updatePrefs(
                _prefs.copyWith(warp: warp.copyWith(launchQuantization: val)),
              );
            }
          },
        ),
      ],
    );
  }

  Widget _buildPluginsTab() {
    if (_isWeb) {
      return _buildWebPluginsTab();
    }
    final plugins = _prefs.plugins;
    return ListView(
      children: <Widget>[
        _buildSectionTitle('Plug-Ins & Remote Bridge'),
        const SizedBox(height: 12),
        if (!kIsWeb) ...<Widget>[
          _buildTextFieldRow(
            label: 'VST3 / CLAP Scan Paths',
            value: plugins.vst3SearchPath,
            defaultValue: const PluginAndVstPreferences().vst3SearchPath,
            onChanged:
                (String val) => _updatePrefs(
                  _prefs.copyWith(
                    plugins: plugins.copyWith(vst3SearchPath: val),
                  ),
                ),
          ),
        ],
      ],
    );
  }

  Widget _buildActiveTabContent({bool isCompact = false}) {
    final studioTheme = _studioTheme;
    return Container(
      color: studioTheme.surface,
      padding: EdgeInsets.symmetric(
        horizontal: isCompact ? 12 : 24,
        vertical: isCompact ? 8 : 10,
      ),
      child: switch (_activeTab) {
        _PrefTab.display => _buildDisplayTab(),
        _PrefTab.theme => _buildThemeTab(),
        _PrefTab.audio => _buildAudioTab(),
        _PrefTab.midi => _buildMidiTab(),
        _PrefTab.workspace => _buildWorkspaceTab(),
        _PrefTab.plugins => _isWeb ? _buildWebPluginsTab() : _buildPluginsTab(),
        _PrefTab.warp => _buildWarpTab(),
        _PrefTab.video => ListView(
          primary: false,
          padding: const EdgeInsets.only(bottom: 12),
          children: <Widget>[
            _buildAudioExportMasteringSection(),
            const SizedBox(height: 8),
            _buildVideoExportSettingsSection(),
          ],
        ),
        _PrefTab.collab => _buildCollabTab(),
        _PrefTab.agent => _buildAgentTab(),
        _PrefTab.keymap => _buildKeymapTab(),
      },
    );
  }
}

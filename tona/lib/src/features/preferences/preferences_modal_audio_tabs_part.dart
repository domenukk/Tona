part of 'preferences_modal.dart';

/// Status pill labels for WebAssembly DSP plug-in rows (`M40.8c`).
const String kWasmPluginStatusActive = 'Active';
const String kWasmPluginStatusBypassed = 'Bypassed';
const String kWasmPluginStatusReload = 'Reload .wasm';

final Expando<Set<String>> _standaloneMountedWasmPluginIds =
    Expando<Set<String>>('PreferencesModalMountedWasmPlugins');

extension _PreferencesModalAudioTabsExt on _PreferencesModalState {
  Set<String> get _localSessionMountedWasmIds =>
      _standaloneMountedWasmPluginIds[this] ??= <String>{};

  bool _isWasmPluginSessionMounted(String pluginId) {
    final vm = widget.controller?.preferencesVm;
    if (vm != null) return vm.isWasmPluginSessionMounted(pluginId);
    return _localSessionMountedWasmIds.contains(pluginId.trim());
  }

  void _setWasmPluginSessionMounted(String pluginId, {required bool mounted}) {
    final clean = pluginId.trim();
    if (clean.isEmpty) return;
    if (mounted) {
      _localSessionMountedWasmIds.add(clean);
    } else {
      _localSessionMountedWasmIds.remove(clean);
    }
    widget.controller?.preferencesVm.markWasmPluginSessionMounted(
      clean,
      mounted: mounted,
    );
  }

  Widget _buildWebAudioBackendStatusRow(
    WebAudioBackendMode mode,
    StudioThemeData studioTheme,
  ) => Padding(
    key: const Key('pref_audio_backend_status_row'),
    padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 2.0),
    child: Row(
      children: <Widget>[
        Text(
          'Audio Engine Backend',
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(
            fontSize: 12.0,
            height: 1.2,
            fontWeight: FontWeight.w500,
            color: studioTheme.secondaryText,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          ),
        ),
        const SizedBox(width: 12.0),
        Expanded(
          child: Text(
            mode.displayLabel,
            key: const Key('pref_audio_backend_mode_label'),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            textAlign: TextAlign.right,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 11.0,
              height: 1.2,
              fontWeight: FontWeight.w600,
              color: studioTheme.primaryText,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        ),
      ],
    ),
  );

  Widget _buildMonochromeAudioSectionHeader(
    String title,
    StudioThemeData studioTheme,
  ) => Align(
    alignment: Alignment.centerLeft,
    child: Container(
      key: Key('pref_section_title_badge_$title'),
      height: 22.0,
      padding: const EdgeInsets.symmetric(horizontal: 8.0),
      child: Center(
        widthFactor: 1.0,
        child: Text(
          title,
          style: TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            fontSize: 11.0,
            height: 1.0,
            fontWeight: FontWeight.w700,
            color: studioTheme.secondaryText,
            letterSpacing: 0.2,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          ),
        ),
      ),
    ),
  );

  Widget _buildAudioTab() {
    final studioTheme = _studioTheme;
    final audio = _prefs.audio;
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCoral =
        isLight ? const Color(0xFFC2410C) : AppConstants.accentCoral;
    const allowedBufferSizes = <int>[64, 128, 256, 512, 1024, 2048];
    final bufferIdx = allowedBufferSizes.indexOf(audio.bufferSize);
    final sliderVal = (bufferIdx >= 0 ? bufferIdx : 1).toDouble();

    void resetRoutingToStereoDiagonal() {
      updateState(() {
        _routingMatrix = <String>{'0_0', '1_1'};
        final enabledOutputs = <bool>[true, true, false, false];
        _prefs = _prefs.copyWith(
          audio: audio.copyWith(
            channelRoutingMatrix: Set<String>.from(_routingMatrix),
            enabledOutputChannels: enabledOutputs,
          ),
        );
        unawaited(
          widget.controller?.preferencesVm.configureAudioEngine(
                enabledOutputChannels: enabledOutputs,
              ) ??
              Future<void>.value(),
        );
      });
    }

    final driverChoices = AudioDriverKind.choicesForPlatform(
      isWeb: _isWeb,
      platform: Theme.of(context).platform,
    );
    final effectiveDriver =
        driverChoices.contains(audio.driver)
            ? audio.driver
            : driverChoices.first;
    final routeOptions = audio.availableInputRoutes;
    final activeInputRoute =
        routeOptions.contains(audio.inputRoute)
            ? audio.inputRoute
            : (routeOptions.isNotEmpty
                ? routeOptions.first
                : AudioInputRoute.defaultStereo);
    final channelCountItems = <String>[
      for (final int count in kStandardInterfaceInputCounts) '$count Channels',
    ];
    final activeChannelCountLabel =
        kStandardInterfaceInputCounts.contains(audio.inputChannelCount)
            ? '${audio.inputChannelCount} Channels'
            : '4 Channels';

    return ListView(
      primary: false,
      padding: const EdgeInsets.only(bottom: 12),
      children: <Widget>[
        _buildMonochromeAudioSectionHeader(
          'Audio Hardware Interface',
          studioTheme,
        ),
        const SizedBox(height: 8),
        if (_isWeb && widget.controller != null) ...<Widget>[
          _buildWebAudioBackendStatusRow(
            widget.controller!.webAudio.getAudioBackendMode(),
            studioTheme,
          ),
          const SizedBox(height: 8),
        ],
        if (!_isWeb) ...<Widget>[
          _buildDropdownRow(
            label: 'Audio Driver Backend',
            value: effectiveDriver.displayName,
            defaultValue: driverChoices.first.displayName,
            items:
                driverChoices
                    .map((AudioDriverKind d) => d.displayName)
                    .toList(),
            onChanged: (String? val) {
              if (val != null) {
                final newDriver = driverChoices.firstWhere(
                  (AudioDriverKind d) => d.displayName == val,
                );
                updateState(() {
                  _prefs = _prefs.copyWith(
                    audio: audio.copyWith(driver: newDriver),
                  );
                });
                unawaited(
                  widget.controller?.preferencesVm.configureAudioEngine(
                        outputDeviceId: newDriver.name,
                      ) ??
                      Future<void>.value(),
                );
              }
            },
          ),
          const SizedBox(height: 8),
        ],
        _buildDropdownRow(
          label: 'Interface Input Channels',
          value: activeChannelCountLabel,
          defaultValue: '4 Channels',
          items: channelCountItems,
          onChanged: (String? val) {
            if (val == null) return;
            final spaceIdx = val.indexOf(' ');
            final parsedCount =
                int.tryParse(spaceIdx > 0 ? val.substring(0, spaceIdx) : val) ??
                4;
            final nextRoute =
                audio.inputRoute.fitsHardwareChannels(parsedCount)
                    ? audio.inputRoute
                    : (parsedCount >= 2
                        ? AudioInputRoute.defaultStereo
                        : const MonoAudioInputRoute(1));
            updateState(() {
              _prefs = _prefs.copyWith(
                audio: audio.copyWith(
                  inputChannelCount: parsedCount,
                  inputRoute: nextRoute,
                ),
              );
            });
            unawaited(
              widget.controller?.preferencesVm.configureAudioEngine(
                    inputChannelCount: parsedCount,
                    inputRoute: nextRoute,
                  ) ??
                  Future<void>.value(),
            );
          },
        ),
        const SizedBox(height: 8),
        _buildDropdownRow(
          label: 'Audio Input Route',
          value: activeInputRoute.displayLabel,
          defaultValue: AudioInputRoute.defaultStereo.displayLabel,
          items: routeOptions
              .map((AudioInputRoute r) => r.displayLabel)
              .toList(growable: false),
          onChanged: (String? val) {
            if (val == null) return;
            final selected = AudioInputRoute.tryParse(val);
            if (selected == null) return;
            final selectedTrack =
                widget.controller?.selectedArrangementTrackId ??
                widget.controller?.selectedInstrumentId;
            final nextTrackRoutes = <String, AudioInputRoute>{
              ...audio.trackInputRoutes,
              if (selectedTrack != null && selectedTrack.trim().isNotEmpty)
                selectedTrack.trim(): selected,
            };
            updateState(() {
              _prefs = _prefs.copyWith(
                audio: audio.copyWith(
                  inputRoute: selected,
                  trackInputRoutes: Map<String, AudioInputRoute>.unmodifiable(
                    nextTrackRoutes,
                  ),
                ),
              );
            });
            unawaited(
              widget.controller?.preferencesVm.configureAudioEngine(
                    inputRoute: selected,
                    trackInputRoutes: nextTrackRoutes,
                  ) ??
                  Future<void>.value(),
            );
          },
        ),
        const SizedBox(height: 8),
        _buildDropdownRow(
          label: 'Sample Rate',
          value: '${audio.sampleRate} Hz',
          defaultValue: '48000 Hz',
          items: const <String>[
            '44100 Hz',
            '48000 Hz',
            '88200 Hz',
            '96000 Hz',
            '192000 Hz',
          ],
          onChanged: (String? val) {
            if (val != null) {
              final rate = int.parse(val.replaceAll(' Hz', ''));
              updateState(() {
                _prefs = _prefs.copyWith(
                  audio: audio.copyWith(sampleRate: rate),
                );
              });
              unawaited(
                widget.controller?.preferencesVm.configureAudioEngine(
                      sampleRate: rate,
                    ) ??
                    Future<void>.value(),
              );
            }
          },
        ),
        if (!_isWeb) ...<Widget>[
          const SizedBox(height: 8),
          _buildSliderRow(
            label: 'Buffer Size',
            value: sliderVal,
            defaultValue: 1.0,
            min: 0,
            max: (allowedBufferSizes.length - 1).toDouble(),
            divisions: allowedBufferSizes.length - 1,
            unit: 'samples',
            displayValue: '${audio.bufferSize} samples',
            badgeText:
                '${audio.bufferSize} samples · Latency: ${audio.roundTripLatencyMs.toStringAsFixed(2)} ms',
            onChanged: (double val) {
              final idx = val.round().clamp(0, allowedBufferSizes.length - 1);
              final chosenSize = allowedBufferSizes[idx];
              updateState(() {
                _prefs = _prefs.copyWith(
                  audio: audio.copyWith(bufferSize: chosenSize),
                );
              });
              unawaited(
                widget.controller?.preferencesVm.configureAudioEngine(
                      bufferSize: chosenSize,
                    ) ??
                    Future<void>.value(),
              );
            },
          ),
        ],
        const SizedBox(height: 8),
        Align(
          alignment: Alignment.centerLeft,
          child: KeyedSubtree(
            key: const Key('pref_test_tone_btn'),
            child: ElevatedButton.icon(
              key: const Key('pref_audio_test_tone_btn'),
              icon: TonaSvgIcon(
                _isPlayingTestTone ? TonaIcon.stop : TonaIcon.volumeUp,
                size: 14,
                color:
                    _isPlayingTestTone
                        ? Colors.white
                        : studioTheme.secondaryText,
              ),
              label: Text(
                _isPlayingTestTone
                    ? 'Calibration Test Tone: ACTIVE'
                    : 'Calibration Test Tone: OFF',
                style: TextStyle(
                  fontSize: 11.5,
                  height: 1.0,
                  fontWeight: FontWeight.w600,
                  color:
                      _isPlayingTestTone
                          ? Colors.white
                          : studioTheme.primaryText,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
              style: ElevatedButton.styleFrom(
                elevation: 0,
                shadowColor: Colors.transparent,
                backgroundColor:
                    _isPlayingTestTone ? activeCoral : studioTheme.card,
                foregroundColor:
                    _isPlayingTestTone ? Colors.white : studioTheme.primaryText,
                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                visualDensity: VisualDensity.compact,
                padding: const EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 7,
                ),
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(5.0),
                ),
              ),
              onPressed: _bindTapWithDoubleTap(
                'pref_test_tone_btn',
                onTap: () {
                  updateState(() => _isPlayingTestTone = !_isPlayingTestTone);
                  widget.onPlayTestTone?.call();
                  widget.controller?.toggleCalibrationTestTone();
                },
                onDoubleTap: () {
                  updateState(() => _isPlayingTestTone = false);
                  if (widget.controller?.calibrationTestToneActive ?? false) {
                    widget.controller?.toggleCalibrationTestTone();
                  }
                },
              ),
            ),
          ),
        ),
        if (_isWeb) ...<Widget>[
          const SizedBox(height: 14),
          _buildWebWasmDspPluginSection(audio, studioTheme),
        ],
        if (!_isWeb) ...<Widget>[
          const SizedBox(height: 10),
          _buildMonochromeAudioSectionHeader(
            'Channel Routing Matrix',
            studioTheme,
          ),
          const SizedBox(height: 8),
          Container(
            key: const Key('pref_routing_matrix_card'),
            padding: const EdgeInsets.all(8),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: Colors.transparent, width: 0.8),
            ),
            child: Column(
              children: <Widget>[
                Row(
                  children: <Widget>[
                    SizedBox(
                      width: 58,
                      child: Align(
                        alignment: Alignment.centerLeft,
                        child: GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onDoubleTap: resetRoutingToStereoDiagonal,
                          child: Container(
                            key: const Key('pref_routing_header_output_badge'),
                            height: 20.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 2.0,
                            ),
                            decoration: BoxDecoration(
                              color: Colors.transparent,
                              borderRadius: BorderRadius.circular(5.0),
                              border: Border.all(
                                color: Colors.transparent,
                                width: 0.8,
                              ),
                            ),
                            child: Center(
                              widthFactor: 1.0,
                              child: Text(
                                'Output',
                                maxLines: 1,
                                softWrap: false,
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  height: 1.0,
                                  color: studioTheme.secondaryText,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                    ...List<Widget>.generate(
                      4,
                      (int i) => Expanded(
                        child: Center(
                          child: GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onDoubleTap: resetRoutingToStereoDiagonal,
                            child: Container(
                              key: Key(
                                'pref_routing_header_input_badge_${i + 1}',
                              ),
                              height: 20.0,
                              padding: EdgeInsets.zero,
                              decoration: BoxDecoration(
                                color: Colors.transparent,
                                borderRadius: BorderRadius.circular(5.0),
                                border: Border.all(
                                  color: Colors.transparent,
                                  width: 0.8,
                                ),
                              ),
                              child: Center(
                                widthFactor: 1.0,
                                child: Text(
                                  'Input ${i + 1}',
                                  maxLines: 1,
                                  softWrap: false,
                                  style: TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 10.0,
                                    height: 1.0,
                                    letterSpacing: -0.35,
                                    fontWeight: FontWeight.w600,
                                    color: studioTheme.primaryText,
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                  ),
                                ),
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                ...List<Widget>.generate(4, (int rowIdx) {
                  return Padding(
                    padding: const EdgeInsets.symmetric(vertical: 2),
                    child: Row(
                      children: <Widget>[
                        SizedBox(
                          width: 58,
                          child: Align(
                            alignment: Alignment.centerLeft,
                            child: GestureDetector(
                              behavior: HitTestBehavior.opaque,
                              onDoubleTap: resetRoutingToStereoDiagonal,
                              child: Container(
                                key: Key(
                                  'pref_routing_row_label_badge_${rowIdx + 1}',
                                ),
                                height: 20.0,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 2.0,
                                ),
                                decoration: BoxDecoration(
                                  color: Colors.transparent,
                                  borderRadius: BorderRadius.circular(5.0),
                                  border: Border.all(
                                    color: Colors.transparent,
                                    width: 0.8,
                                  ),
                                ),
                                child: Center(
                                  widthFactor: 1.0,
                                  child: Text(
                                    'Output ${rowIdx + 1}',
                                    maxLines: 1,
                                    softWrap: false,
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.0,
                                      height: 1.0,
                                      letterSpacing: -0.3,
                                      fontWeight: FontWeight.w500,
                                      color: studioTheme.primaryText,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                    ),
                                  ),
                                ),
                              ),
                            ),
                          ),
                        ),
                        ...List<Widget>.generate(4, (int colIdx) {
                          final cellKey = '${rowIdx}_$colIdx';
                          final isChecked = _routingMatrix.contains(cellKey);
                          return Expanded(
                            child: Center(
                              child: KeyedSubtree(
                                key: Key('pref_route_cell_$cellKey'),
                                child: Checkbox(
                                  key: Key('pref_routing_matrix_$cellKey'),
                                  value: isChecked,
                                  visualDensity: VisualDensity.compact,
                                  materialTapTargetSize:
                                      MaterialTapTargetSize.shrinkWrap,
                                  activeColor: _activeCyan,
                                  checkColor:
                                      (studioTheme.mode ==
                                                  StudioThemeMode
                                                      .abletonLight ||
                                              studioTheme.background
                                                      .computeLuminance() >
                                                  0.45)
                                          ? Colors.white
                                          : Colors.black,
                                  onChanged: (bool? next) {
                                    updateState(() {
                                      if (next ?? false) {
                                        _routingMatrix.add(cellKey);
                                      } else {
                                        _routingMatrix.remove(cellKey);
                                      }
                                      final enabledOutputs =
                                          List<bool>.generate(
                                            4,
                                            (int r) => List<int>.generate(
                                              4,
                                              (int c) => c,
                                            ).any(
                                              (int c) => _routingMatrix
                                                  .contains('${r}_$c'),
                                            ),
                                          );
                                      _prefs = _prefs.copyWith(
                                        audio: audio.copyWith(
                                          channelRoutingMatrix:
                                              Set<String>.from(_routingMatrix),
                                          enabledOutputChannels: enabledOutputs,
                                        ),
                                      );
                                      unawaited(
                                        widget.controller?.preferencesVm
                                                .configureAudioEngine(
                                                  enabledOutputChannels:
                                                      enabledOutputs,
                                                ) ??
                                            Future<void>.value(),
                                      );
                                    });
                                  },
                                ),
                              ),
                            ),
                          );
                        }),
                      ],
                    ),
                  );
                }),
              ],
            ),
          ),
          const SizedBox(height: 12),
          _buildSwitchRow(
            title: 'Exclusive Pro-Audio Mode',
            subtitle: 'Bypasses OS sound mixer for minimum jitter',
            value: audio.exclusiveMode,
            defaultValue: false,
            onChanged: (bool val) {
              updateState(() {
                _prefs = _prefs.copyWith(
                  audio: audio.copyWith(exclusiveMode: val),
                );
              });
              unawaited(
                widget.controller?.preferencesVm.configureAudioEngine(
                      exclusiveMode: val,
                    ) ??
                    Future<void>.value(),
              );
            },
          ),
        ],
      ],
    );
  }

  static String _nextMonotonicWasmPluginId(
    List<WasmDspPluginDescriptor> existing,
  ) {
    int maxSuffix = 0;
    for (final plugin in existing) {
      if (!plugin.id.startsWith('wasm_')) continue;
      final parsed = int.tryParse(plugin.id.substring(5));
      if (parsed != null && parsed > maxSuffix) {
        maxSuffix = parsed;
      }
    }
    return 'wasm_${maxSuffix + 1}';
  }

  Future<void> _handlePickAndLoadWasmPlugin({
    WasmDspPluginDescriptor? reloadTarget,
  }) async {
    final customPicker = widget.wasmPluginFileProvider;
    String rawName = reloadTarget?.name ?? 'Custom WASM Plug-In';
    Uint8List? wasmBytes;
    if (customPicker != null) {
      final picked = await customPicker();
      if (picked == null) return;
      rawName = picked.name;
      wasmBytes = picked.bytes;
    } else {
      final importProvider = widget.importFileProvider;
      if (importProvider != null) {
        final list = await importProvider('wasm');
        if (list == null) return;
        wasmBytes = Uint8List.fromList(list);
      } else {
        final pickedFile = await StudioExportFileSaver.pickFileWithMetadata(
          accept: '.wasm,application/wasm',
        );
        if (pickedFile == null) return;
        rawName = pickedFile.name;
        wasmBytes = pickedFile.bytes;
      }
    }
    if (!mounted) return;
    final cleanTitle =
        rawName.endsWith('.wasm')
            ? rawName.substring(0, rawName.length - 5).trim()
            : rawName.trim();
    final pluginId =
        reloadTarget?.id ??
        _nextMonotonicWasmPluginId(_prefs.audio.loadedWasmPlugins);
    final resolvedTitle =
        cleanTitle.isEmpty
            ? (reloadTarget?.name ?? 'WASM Audio Plug-In')
            : cleanTitle;
    final inspected = WasmDspBinaryInspector.inspect(
      wasmBytes,
      id: pluginId,
      name: resolvedTitle,
    );
    if (inspected.error != null || inspected.descriptor == null) {
      updateState(() {
        _wasmPluginError = inspected.error ?? 'Invalid WebAssembly plug-in';
      });
      return;
    }
    final descriptor = inspected.descriptor!;
    final workletErr = wasm_plugin_bridge.forwardWasmPluginLoadToWorklet(
      id: descriptor.id,
      name: descriptor.name,
      wasmBytes: wasmBytes,
      sampleRate: _prefs.audio.sampleRate,
    );
    if (workletErr != null) {
      updateState(() => _wasmPluginError = workletErr);
      return;
    }
    _setWasmPluginSessionMounted(descriptor.id, mounted: true);
    final currentPlugins = _prefs.audio.loadedWasmPlugins;
    final nextList = List<WasmDspPluginDescriptor>.unmodifiable(
      reloadTarget != null
          ? <WasmDspPluginDescriptor>[
            for (final WasmDspPluginDescriptor existing in currentPlugins)
              if (existing.id == reloadTarget.id) descriptor else existing,
          ]
          : <WasmDspPluginDescriptor>[...currentPlugins, descriptor],
    );
    updateState(() {
      _wasmPluginError = null;
      _prefs = _prefs.copyWith(
        audio: _prefs.audio.copyWith(loadedWasmPlugins: nextList),
      );
    });
    unawaited(
      widget.controller?.preferencesVm.configureAudioEngine(
            loadedWasmPlugins: nextList,
          ) ??
          Future<void>.value(),
    );
  }

  Widget _buildWebWasmDspPluginSection(
    AudioEnginePreferences audio,
    StudioThemeData studioTheme,
  ) {
    final isMobile = MediaQuery.sizeOf(context).width < 600.0;
    final minActionHeight = isMobile ? 40.0 : 28.0;
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final errColor =
        isLight ? const Color(0xFFB91C1C) : AppConstants.statusError;

    return Container(
      key: const Key('pref_web_wasm_plugin_section'),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          _buildMonochromeAudioSectionHeader(
            'WebAssembly Audio Plug-Ins',
            studioTheme,
          ),
          const SizedBox(height: 6),
          Text(
            'Load custom WebAssembly audio plug-ins.',
            style: TextStyle(
              fontSize: 11.5,
              height: 1.3,
              color: studioTheme.secondaryText,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
          const SizedBox(height: 8),
          InkWell(
            key: const Key('pref_load_wasm_plugin_btn'),
            borderRadius: BorderRadius.circular(5.0),
            onTap: () => unawaited(_handlePickAndLoadWasmPlugin()),
            child: Container(
              constraints: BoxConstraints(
                minHeight: minActionHeight,
                minWidth: isMobile ? 40.0 : 28.0,
              ),
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
              decoration: BoxDecoration(
                color: studioTheme.card,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  TonaSvgIcon(
                    TonaIcon.add,
                    size: 14,
                    color: studioTheme.secondaryText,
                  ),
                  const SizedBox(width: 6),
                  Text(
                    'Load WASM Plug-In',
                    style: TextStyle(
                      fontSize: 11.5,
                      height: 1.0,
                      fontWeight: FontWeight.w600,
                      color: studioTheme.primaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
          if (_wasmPluginError != null) ...<Widget>[
            const SizedBox(height: 6),
            Text(
              _wasmPluginError!,
              key: const Key('pref_wasm_plugin_error_text'),
              style: TextStyle(
                fontSize: 11.0,
                height: 1.2,
                color: errColor,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ],
          if (audio.loadedWasmPlugins.isNotEmpty) ...<Widget>[
            const SizedBox(height: 8),
            for (final WasmDspPluginDescriptor plugin
                in audio.loadedWasmPlugins)
              Builder(
                builder: (BuildContext context) {
                  final isSessionMounted = _isWasmPluginSessionMounted(
                    plugin.id,
                  );
                  final isInactive = !isSessionMounted || plugin.bypassed;
                  final statusLabel =
                      !isSessionMounted
                          ? kWasmPluginStatusReload
                          : (plugin.bypassed
                              ? kWasmPluginStatusBypassed
                              : kWasmPluginStatusActive);
                  return Padding(
                    padding: const EdgeInsets.only(bottom: 6),
                    child: Container(
                      key: Key('pref_loaded_wasm_plugin_${plugin.id}'),
                      padding: const EdgeInsets.symmetric(
                        horizontal: 10,
                        vertical: 6,
                      ),
                      decoration: BoxDecoration(
                        color: studioTheme.card,
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      child: Row(
                        children: <Widget>[
                          Expanded(
                            child: Text(
                              plugin.name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontSize: 11.5,
                                height: 1.0,
                                fontWeight: FontWeight.w600,
                                color:
                                    isInactive
                                        ? studioTheme.secondaryText
                                        : studioTheme.primaryText,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                            ),
                          ),
                          const SizedBox(width: 8),
                          InkWell(
                            key: Key('pref_toggle_wasm_plugin_${plugin.id}'),
                            borderRadius: BorderRadius.circular(5.0),
                            onTap: () {
                              if (!isSessionMounted) {
                                unawaited(
                                  _handlePickAndLoadWasmPlugin(
                                    reloadTarget: plugin,
                                  ),
                                );
                                return;
                              }
                              final nextBypassed = !plugin.bypassed;
                              wasm_plugin_bridge
                                  .forwardWasmPluginBypassToWorklet(
                                    plugin.id,
                                    bypassed: nextBypassed,
                                  );
                              final updated = List<
                                WasmDspPluginDescriptor
                              >.unmodifiable(<WasmDspPluginDescriptor>[
                                for (final WasmDspPluginDescriptor p
                                    in audio.loadedWasmPlugins)
                                  if (p.id == plugin.id)
                                    p.copyWith(bypassed: nextBypassed)
                                  else
                                    p,
                              ]);
                              updateState(() {
                                _prefs = _prefs.copyWith(
                                  audio: audio.copyWith(
                                    loadedWasmPlugins: updated,
                                  ),
                                );
                              });
                              unawaited(
                                widget.controller?.preferencesVm
                                        .configureAudioEngine(
                                          loadedWasmPlugins: updated,
                                        ) ??
                                    Future<void>.value(),
                              );
                            },
                            child: Container(
                              constraints: BoxConstraints(
                                minHeight: minActionHeight,
                                minWidth: isMobile ? 40.0 : 28.0,
                              ),
                              padding: const EdgeInsets.symmetric(
                                horizontal: 8,
                              ),
                              alignment: Alignment.center,
                              decoration: BoxDecoration(
                                color: studioTheme.interactiveSurface,
                                borderRadius: BorderRadius.circular(5.0),
                              ),
                              child: Text(
                                statusLabel,
                                style: TextStyle(
                                  fontSize: 10.5,
                                  height: 1.0,
                                  fontWeight: FontWeight.w600,
                                  color:
                                      isInactive
                                          ? studioTheme.secondaryText
                                          : _activeCyan,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                            ),
                          ),
                          const SizedBox(width: 6),
                          InkWell(
                            key: Key('pref_remove_wasm_plugin_${plugin.id}'),
                            borderRadius: BorderRadius.circular(5.0),
                            onTap: () {
                              _setWasmPluginSessionMounted(
                                plugin.id,
                                mounted: false,
                              );
                              wasm_plugin_bridge
                                  .forwardWasmPluginUnloadToWorklet(plugin.id);
                              final updated = List<
                                WasmDspPluginDescriptor
                              >.unmodifiable(<WasmDspPluginDescriptor>[
                                for (final WasmDspPluginDescriptor p
                                    in audio.loadedWasmPlugins)
                                  if (p.id != plugin.id) p,
                              ]);
                              updateState(() {
                                _prefs = _prefs.copyWith(
                                  audio: audio.copyWith(
                                    loadedWasmPlugins: updated,
                                  ),
                                );
                              });
                              unawaited(
                                widget.controller?.preferencesVm
                                        .configureAudioEngine(
                                          loadedWasmPlugins: updated,
                                        ) ??
                                    Future<void>.value(),
                              );
                            },
                            child: Container(
                              constraints: BoxConstraints(
                                minHeight: minActionHeight,
                                minWidth: minActionHeight,
                              ),
                              alignment: Alignment.center,
                              decoration: BoxDecoration(
                                color: studioTheme.interactiveSurface,
                                borderRadius: BorderRadius.circular(5.0),
                              ),
                              child: TonaSvgIcon(
                                TonaIcon.close,
                                size: 12,
                                color: studioTheme.secondaryText,
                              ),
                            ),
                          ),
                        ],
                      ),
                    ),
                  );
                },
              ),
          ],
        ],
      ),
    );
  }
}

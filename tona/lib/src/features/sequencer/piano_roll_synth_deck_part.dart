part of 'piano_roll_and_drums_panel.dart';

final Expando<Map<String, Duration>> _deckTapTimestampsByState =
    Expando<Map<String, Duration>>('piano_roll_deck_tap_timestamps');
final Expando<Duration> _deckLastPointerDownByState = Expando<Duration>(
  'piano_roll_deck_last_pointer_down',
);

extension _PianoRollSynthDeckExt on _PianoRollLiveKeyboardAndSynthDeckState {
  bool _consumeDeckDoubleTap(String tapId) {
    final pointerTs = _deckLastPointerDownByState[this];
    final now =
        (pointerTs != null && pointerTs > Duration.zero)
            ? pointerTs
            : SchedulerBinding.instance.currentSystemFrameTimeStamp;
    final map = _deckTapTimestampsByState[this] ??= <String, Duration>{};
    final prev = map[tapId];
    if (prev != null &&
        now > prev &&
        (now - prev) <= const Duration(milliseconds: 300)) {
      map.remove(tapId);
      return true;
    }
    map[tapId] = now;
    return false;
  }

  Widget _buildDeckTapPill({
    required Key key,
    required String tapId,
    required VoidCallback onTap,
    required VoidCallback onDoubleTap,
    required Widget child,
  }) => Listener(
    behavior: HitTestBehavior.translucent,
    onPointerDown:
        (PointerDownEvent e) => _deckLastPointerDownByState[this] = e.timeStamp,
    child: InkWell(
      key: key,
      borderRadius: BorderRadius.circular(5.0),
      onTap: () {
        if (_consumeDeckDoubleTap(tapId)) {
          onDoubleTap();
          return;
        }
        onTap();
      },
      child: child,
    ),
  );

  StudioThemeData _effectivePianoRollTheme(BuildContext context) {
    final scope = StudioThemeScope.maybeOf(context);
    final scopeMgrTheme = scope?.themeManager?.theme;
    final scoped = scope?.theme;
    final mgrTheme = widget.controller.themeManager.theme;
    if (scopeMgrTheme != null &&
        (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
            scopeMgrTheme.background.computeLuminance() > 0.45 ||
            (scoped != null &&
                scoped.background.computeLuminance() <= 0.45 &&
                mgrTheme.background.computeLuminance() <= 0.45))) {
      return scopeMgrTheme;
    }
    if (scoped != null &&
        (scoped.mode == StudioThemeMode.abletonLight ||
            scoped.background.computeLuminance() > 0.45 ||
            scoped.mode != mgrTheme.mode) &&
        mgrTheme.background.computeLuminance() <= 0.45) {
      return scoped;
    }
    return mgrTheme;
  }

  void _selectSynthWaveform(String waveformId) {
    final instId = widget.sequence.instrumentId;
    widget.controller.selectInstrument(instId);
    widget.controller.setSynthWaveform(waveformId, instrumentId: instId);
  }

  void _recordRestStep() {
    final seq = widget.sequence;
    if (seq.steps.isEmpty) return;
    final targetStep = _recordStepCursor.clamp(0, seq.steps.length - 1);
    widget.controller.updatePianoRollStep(
      seqIndex: seq.sequenceIndex,
      stepIndex: targetStep,
      noteNames: const <String>[],
      velocity: 0.0,
      durationSteps: 1.0,
      probability: 1.0,
    );
    _refreshDeckState(() {
      _recordStepCursor = (targetStep + 1) % seq.steps.length;
    });
  }

  void _setLiveOctave(int nextOctave) {
    _refreshDeckState(() => _baseOctave = nextOctave.clamp(1, 6));
  }

  KeyEventResult _handleQwertyKey(FocusNode node, KeyEvent event) {
    if (event is KeyUpEvent) {
      final semi =
          _PianoRollLiveKeyboardAndSynthDeckState._qwertySemitoneMap[event
              .logicalKey];
      if (semi != null) {
        final heldName = _heldQwertyNotesByKey.remove(event.logicalKey);
        final resolvedName =
            heldName ??
            _PianoRollLiveKeyboardAndSynthDeckState._midiToCanonicalName(
              ((_baseOctave + 1) * 12 + semi).clamp(12, 108),
            );
        widget.controller.webAudio.noteOff(resolvedName);
        return KeyEventResult.handled;
      }
      return KeyEventResult.ignored;
    }
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    if (HardwareKeyboard.instance.isControlPressed ||
        HardwareKeyboard.instance.isMetaPressed ||
        HardwareKeyboard.instance.isAltPressed ||
        TextFocusPolicy.isTextInputFocused()) {
      return KeyEventResult.ignored;
    }
    if (event.logicalKey == LogicalKeyboardKey.keyZ) {
      _setLiveOctave(_baseOctave - 1);
      return KeyEventResult.handled;
    }
    if (event.logicalKey == LogicalKeyboardKey.keyX) {
      _setLiveOctave(_baseOctave + 1);
      return KeyEventResult.handled;
    }
    final semi =
        _PianoRollLiveKeyboardAndSynthDeckState._qwertySemitoneMap[event
            .logicalKey];
    if (semi != null) {
      final midi = ((_baseOctave + 1) * 12 + semi).clamp(12, 108);
      final noteName =
          _PianoRollLiveKeyboardAndSynthDeckState._midiToCanonicalName(midi);
      _heldQwertyNotesByKey[event.logicalKey] = noteName;
      _triggerNotePlay(noteName, 0.88);
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  Widget _buildLiveSynthConfigStrip({
    required bool isShortDesktopTray,
    required bool isCompact,
    required double synthStripHeight,
    required String instId,
    required String activeWave,
    required double cutoffHz,
    required double resVal,
    required double driveVal,
    required double attackNorm,
  }) {
    final studioTheme = _effectivePianoRollTheme(context);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final activeAmber =
        isLightMode ? const Color(0xFF92400E) : AppConstants.accentAmber;
    final recColor =
        isLightMode ? const Color(0xFFB91C1C) : const Color(0xFFEF4444);
    final scopedThemeMgr = StudioThemeScope.maybeOf(context)?.themeManager;
    return StudioThemeScope(
      theme: studioTheme,
      themeManager: scopedThemeMgr ?? widget.controller.themeManager,
      child: LayoutBuilder(
        builder: (BuildContext context, BoxConstraints stripBox) {
          final isTightStrip = isShortDesktopTray || stripBox.maxWidth < 920.0;
          return Container(
            key: const Key('piano_roll_live_synth_config_strip'),
            height: synthStripHeight,
            padding: EdgeInsets.symmetric(horizontal: isTightStrip ? 4.0 : 8.0),
            color: studioTheme.surface,
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: <Widget>[
                  // Record Arm Pill
                  _buildDeckTapPill(
                    key: const Key('piano_roll_deck_record_toggle_btn'),
                    tapId: 'record_arm',
                    onTap: () {
                      widget.onToggleRecordArm();
                    },
                    onDoubleTap: () {
                      if (widget.recordArmed) {
                        widget.onToggleRecordArm();
                      }
                    },
                    child: Container(
                      key: const Key('piano_roll_deck_record_toggle_badge'),
                      height: 24.0,
                      padding: EdgeInsets.symmetric(
                        horizontal: isTightStrip ? 4.5 : 6.0,
                      ),
                      decoration: BoxDecoration(
                        color:
                            widget.recordArmed
                                ? recColor.withValues(
                                  alpha: isLightMode ? 0.16 : 0.24,
                                )
                                : studioTheme.interactiveSurface,
                        borderRadius: BorderRadius.circular(5.0),
                        border: Border.all(
                          color:
                              widget.recordArmed
                                  ? recColor
                                  : studioTheme.divider,
                          width: 0.8,
                        ),
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            TonaSvgIcon(
                              TonaIcon.circle,
                              size: 8.5,
                              color:
                                  widget.recordArmed
                                      ? recColor
                                      : studioTheme.secondaryText,
                            ),
                            SizedBox(width: isTightStrip ? 2.0 : 3.0),
                            Text(
                              widget.recordArmed ? 'Rec' : 'Play',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                fontWeight: FontWeight.w800,
                                color:
                                    widget.recordArmed
                                        ? recColor
                                        : studioTheme.primaryText,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                  SizedBox(width: isTightStrip ? 2.0 : 4.0),
                  // Waveform Selector Pills (#saw, #sine, #square, #triangle)
                  for (final wave
                      in _PianoRollLiveKeyboardAndSynthDeckState._waveforms)
                    Padding(
                      padding: EdgeInsets.only(right: isTightStrip ? 1.5 : 3.0),
                      child: InkWell(
                        key: Key('piano_roll_synth_wave_${wave.id}'),
                        onTap: () => _selectSynthWaveform(wave.id),
                        borderRadius: BorderRadius.circular(5.0),
                        child: Container(
                          key: Key('piano_roll_synth_wave_badge_${wave.id}'),
                          height: 24.0,
                          padding: EdgeInsets.symmetric(
                            horizontal: isTightStrip ? 3.5 : 5.5,
                          ),
                          decoration: BoxDecoration(
                            color:
                                activeWave == wave.id
                                    ? activeCyan.withValues(
                                      alpha: isLightMode ? 0.16 : 0.22,
                                    )
                                    : studioTheme.interactiveSurface,
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(
                              color:
                                  activeWave == wave.id
                                      ? activeCyan
                                      : studioTheme.divider,
                              width: 0.8,
                            ),
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: <Widget>[
                                TonaSvgIcon(
                                  wave.icon,
                                  size: isTightStrip ? 10.5 : 11.5,
                                  color:
                                      activeWave == wave.id
                                          ? activeCyan
                                          : studioTheme.secondaryText,
                                ),
                                if (stripBox.maxWidth >= 560.0) ...<Widget>[
                                  const SizedBox(width: 2.5),
                                  Text(
                                    wave.label,
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.0,
                                      height: 1.0,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                      fontWeight: FontWeight.w700,
                                      color:
                                          activeWave == wave.id
                                              ? activeCyan
                                              : studioTheme.secondaryText,
                                    ),
                                  ),
                                ],
                              ],
                            ),
                          ),
                        ),
                      ),
                    ),
                  SizedBox(width: isTightStrip ? 1.0 : 4.0),
                  // 4 Wired Synth Engine Rotary Knobs
                  Padding(
                    padding: EdgeInsets.only(right: isTightStrip ? 1.0 : 6.0),
                    child: TonaRotaryKnob(
                      key: const Key('piano_roll_synth_knob_cutoff'),
                      label: 'Cutoff',
                      normalizedValue: (math.log(
                                cutoffHz.clamp(20.0, 20000.0) / 20.0,
                              ) /
                              math.log(1000.0))
                          .clamp(0.0, 1.0),
                      formattedValue:
                          cutoffHz >= 1000.0
                              ? '${(cutoffHz / 1000.0).toStringAsFixed(1)}k'
                              : '${cutoffHz.round()}Hz',
                      formatDragValue: (double v) {
                        final hz = (20.0 * math.pow(1000.0, v.clamp(0.0, 1.0)))
                            .toDouble()
                            .clamp(20.0, 20000.0);
                        return hz >= 1000.0
                            ? '${(hz / 1000.0).toStringAsFixed(1)}k'
                            : '${hz.round()}Hz';
                      },
                      size: isTightStrip ? 18.0 : 22.0,
                      horizontalCompact: isTightStrip,
                      accentColor: AppConstants.accentCyan,
                      onResetToDefault: () {
                        widget.controller.selectInstrument(instId);
                        widget.controller.updateActiveTrackFilterCutoffHzLive(
                          1000.0,
                          trackId: instId,
                        );
                        widget.controller.updateActiveTrackFilterCutoffHz(
                          1000.0,
                          trackId: instId,
                        );
                      },
                      onChanged: (double norm) {
                        final hz = (20.0 *
                                math.pow(1000.0, norm.clamp(0.0, 1.0)))
                            .toDouble()
                            .clamp(20.0, 20000.0);
                        widget.controller.selectInstrument(instId);
                        widget.controller.updateActiveTrackFilterCutoffHzLive(
                          hz,
                          trackId: instId,
                        );
                        widget.controller.updateActiveTrackFilterCutoffHz(
                          hz,
                          trackId: instId,
                        );
                      },
                    ),
                  ),
                  Padding(
                    padding: EdgeInsets.only(right: isTightStrip ? 1.0 : 6.0),
                    child: TonaRotaryKnob(
                      key: const Key('piano_roll_synth_knob_resonance'),
                      label: 'Reso',
                      normalizedValue: resVal,
                      formattedValue: '${(resVal * 100).round()}%',
                      formatDragValue:
                          (double v) => '${(v.clamp(0.0, 1.0) * 100).round()}%',
                      size: isTightStrip ? 18.0 : 22.0,
                      horizontalCompact: isTightStrip,
                      accentColor: AppConstants.accentTeal,
                      onResetToDefault: () {
                        widget.controller.selectInstrument(instId);
                        widget.controller.updateActiveDeviceResonanceLive(
                          0.30,
                          trackId: instId,
                        );
                        widget.controller.updateActiveDeviceResonance(
                          0.30,
                          trackId: instId,
                        );
                      },
                      onChanged: (double v) {
                        widget.controller.selectInstrument(instId);
                        widget.controller.updateActiveDeviceResonanceLive(
                          v,
                          trackId: instId,
                        );
                        widget.controller.updateActiveDeviceResonance(
                          v,
                          trackId: instId,
                        );
                      },
                    ),
                  ),
                  Padding(
                    padding: EdgeInsets.only(right: isTightStrip ? 1.0 : 6.0),
                    child: TonaRotaryKnob(
                      key: const Key('piano_roll_synth_knob_drive'),
                      label: 'Drive',
                      normalizedValue: driveVal,
                      formattedValue: '${(driveVal * 100).round()}%',
                      formatDragValue:
                          (double v) => '${(v.clamp(0.0, 1.0) * 100).round()}%',
                      size: isTightStrip ? 18.0 : 22.0,
                      horizontalCompact: isTightStrip,
                      accentColor: AppConstants.accentAmber,
                      onResetToDefault: () {
                        widget.controller.selectInstrument(instId);
                        widget.controller.updateActiveDeviceDriveLive(
                          0.0,
                          trackId: instId,
                        );
                        widget.controller.updateActiveDeviceDrive(
                          0.0,
                          trackId: instId,
                        );
                      },
                      onChanged: (double v) {
                        widget.controller.selectInstrument(instId);
                        widget.controller.updateActiveDeviceDriveLive(
                          v,
                          trackId: instId,
                        );
                        widget.controller.updateActiveDeviceDrive(
                          v,
                          trackId: instId,
                        );
                      },
                    ),
                  ),
                  Padding(
                    padding: EdgeInsets.only(right: isTightStrip ? 1.0 : 6.0),
                    child: TonaRotaryKnob(
                      key: const Key('piano_roll_synth_knob_attack'),
                      label: 'Attack',
                      normalizedValue: attackNorm,
                      formattedValue: '${(1 + attackNorm * 499).round()}ms',
                      formatDragValue:
                          (double v) =>
                              '${(1 + v.clamp(0.0, 1.0) * 499).round()}ms',
                      size: isTightStrip ? 18.0 : 22.0,
                      horizontalCompact: isTightStrip,
                      accentColor: AppConstants.accentLavender,
                      onResetToDefault: () {
                        widget.controller.selectInstrument(instId);
                        widget.controller.updateActiveAdsrHandle(
                          0,
                          Offset(0.02 - attackNorm, 0.0),
                        );
                        widget.controller.setLiveNodeParameter(
                          instId,
                          'attack',
                          0.02,
                        );
                      },
                      onChanged: (double v) {
                        widget.controller.selectInstrument(instId);
                        widget.controller.setLiveNodeParameter(
                          instId,
                          'attack',
                          v,
                        );
                        widget.controller.updateActiveAdsrHandle(
                          0,
                          Offset((v - attackNorm) * 100.0, 0.0),
                        );
                      },
                    ),
                  ),
                  SizedBox(width: isTightStrip ? 1.5 : 4.0),
                  // 1-Octave / 2-Octave Key Span Toggle on Compact Screens
                  _buildDeckTapPill(
                    key: const Key('piano_roll_live_octave_span_btn'),
                    tapId: 'octave_span',
                    onTap: () {
                      _refreshDeckState(
                        () => _twoOctaveMobileMode = !_twoOctaveMobileMode,
                      );
                    },
                    onDoubleTap: () {
                      _refreshDeckState(() => _twoOctaveMobileMode = false);
                    },
                    child: Container(
                      key: const Key('piano_roll_live_octave_span_badge'),
                      height: 24.0,
                      padding: EdgeInsets.symmetric(
                        horizontal: isTightStrip ? 4.5 : 6.0,
                      ),
                      decoration: BoxDecoration(
                        color:
                            _twoOctaveMobileMode
                                ? studioTheme.card
                                : studioTheme.interactiveSurface,
                        borderRadius: BorderRadius.circular(5.0),
                        border: Border.all(
                          color:
                              _twoOctaveMobileMode
                                  ? activeCyan
                                  : studioTheme.divider,
                          width: 0.8,
                        ),
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          (!isCompact || _twoOctaveMobileMode)
                              ? '2 Oct'
                              : '1 Oct',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            fontWeight: FontWeight.w700,
                            color:
                                _twoOctaveMobileMode
                                    ? activeCyan
                                    : studioTheme.secondaryText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                  SizedBox(width: isTightStrip ? 2.0 : 4.0),
                  // Octave Down / Label / Octave Up
                  _buildDeckTapPill(
                    key: const Key('piano_roll_live_octave_down_btn'),
                    tapId: 'octave_down',
                    onTap: () => _setLiveOctave(_baseOctave - 1),
                    onDoubleTap: () => _setLiveOctave(3),
                    child: Container(
                      width: 24.0,
                      height: 24.0,
                      alignment: Alignment.center,
                      decoration: BoxDecoration(
                        color: studioTheme.interactiveSurface,
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      child: TonaSvgIcon(
                        TonaIcon.remove,
                        size: 10.0,
                        color: studioTheme.primaryText,
                      ),
                    ),
                  ),
                  GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap: () => _setLiveOctave(3),
                    child: Container(
                      key: const Key('piano_roll_live_octave_badge'),
                      height: 24.0,
                      margin: EdgeInsets.symmetric(
                        horizontal: isTightStrip ? 2.0 : 3.0,
                      ),
                      padding: EdgeInsets.symmetric(
                        horizontal: isTightStrip ? 4.5 : 5.5,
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
                          'C$_baseOctave',
                          key: const Key('piano_roll_live_octave_label'),
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w700,
                            color: activeAmber,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                  _buildDeckTapPill(
                    key: const Key('piano_roll_live_octave_up_btn'),
                    tapId: 'octave_up',
                    onTap: () => _setLiveOctave(_baseOctave + 1),
                    onDoubleTap: () => _setLiveOctave(3),
                    child: Container(
                      width: 24.0,
                      height: 24.0,
                      alignment: Alignment.center,
                      decoration: BoxDecoration(
                        color: studioTheme.interactiveSurface,
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      child: TonaSvgIcon(
                        TonaIcon.add,
                        size: 10.0,
                        color: studioTheme.primaryText,
                      ),
                    ),
                  ),
                  SizedBox(width: isTightStrip ? 2.0 : 4.0),
                  // Step Record Cursor & Rest (_) button
                  GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap: () {
                      _refreshDeckState(() => _recordStepCursor = 0);
                    },
                    child: Container(
                      key: const Key('piano_roll_live_step_cursor_badge'),
                      height: 24.0,
                      padding: EdgeInsets.symmetric(
                        horizontal: isTightStrip ? 4.5 : 5.5,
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
                          'S${(_recordStepCursor + 1).toString().padLeft(2, "0")}',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            fontWeight: FontWeight.w700,
                            color: activeCyan,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                  SizedBox(width: isTightStrip ? 2.0 : 3.0),
                  Tooltip(
                    message: 'Insert Rest (_) at Step',
                    child: InkWell(
                      key: const Key('piano_roll_live_step_rest_btn'),
                      onTap: _recordRestStep,
                      borderRadius: BorderRadius.circular(5.0),
                      child: Container(
                        height: 24.0,
                        padding: EdgeInsets.symmetric(
                          horizontal: isTightStrip ? 4.5 : 6.0,
                        ),
                        decoration: BoxDecoration(
                          color: studioTheme.interactiveSurface,
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(
                            color: studioTheme.divider,
                            width: 0.8,
                          ),
                        ),
                        child: Center(
                          widthFactor: 1.0,
                          child: Text(
                            '_',
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.5,
                              height: 1.0,
                              fontWeight: FontWeight.w800,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color: studioTheme.secondaryText,
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                  SizedBox(width: isTightStrip ? 2.0 : 6.0),
                  // MIDI / QWERTY Status Pill
                  GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap:
                        () => _refreshDeckState(() => _lastPlayedNote = null),
                    child: Container(
                      key: const Key('piano_roll_midi_in_badge'),
                      height: 24.0,
                      padding: EdgeInsets.symmetric(
                        horizontal: isTightStrip ? 4.5 : 6.0,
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
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            TonaSvgIcon(
                              TonaIcon.piano,
                              size: 11.0,
                              color:
                                  isLightMode
                                      ? const Color(0xFF0F766E)
                                      : AppConstants.accentTeal,
                            ),
                            SizedBox(width: isTightStrip ? 2.5 : 4.0),
                            Text(
                              _lastPlayedNote != null
                                  ? '$_lastPlayedNote · ${(_lastPlayedVelocity * 100).round()}%'
                                  : 'MIDI · A-K',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                fontWeight: FontWeight.w600,
                                color: studioTheme.secondaryText,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          );
        },
      ),
    );
  }

  Widget _buildLivePianoKeysStrip({required bool isCompact}) {
    final studioTheme = _effectivePianoRollTheme(context);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints keyBox) {
        final showSingleOctave = isCompact && !_twoOctaveMobileMode;
        final whiteKeyCount =
            showSingleOctave
                ? 8
                : _PianoRollLiveKeyboardAndSynthDeckState
                    ._whiteKeyOffsets
                    .length;
        final activeBlackSpecs =
            showSingleOctave
                ? _PianoRollLiveKeyboardAndSynthDeckState._blackKeySpecs
                    .take(5)
                    .toList(growable: false)
                : _PianoRollLiveKeyboardAndSynthDeckState._blackKeySpecs;
        final whiteKeyWidth = keyBox.maxWidth / whiteKeyCount;
        final blackKeyWidth = (whiteKeyWidth * 0.66).clamp(22.0, 38.0);
        final blackKeyHeight = math.max(18.0, keyBox.maxHeight * 0.60);
        final baseMidi = (_baseOctave + 1) * 12;

        void handleGlissandoPointer(
          int pointer,
          Offset localPos, {
          required bool isInitialDown,
        }) {
          final dx = localPos.dx.clamp(0.0, keyBox.maxWidth - 0.1);
          final dy = localPos.dy.clamp(0.0, keyBox.maxHeight);
          String? hitNote;
          double hitVel =
              0.45 +
              (dy / math.max(1.0, keyBox.maxHeight)).clamp(0.0, 1.0) * 0.55;

          if (dy <= blackKeyHeight) {
            for (final spec in activeBlackSpecs) {
              final left =
                  (spec.whiteSlotAfter + 1) * whiteKeyWidth -
                  blackKeyWidth * 0.5;
              if (dx >= left && dx <= left + blackKeyWidth) {
                final midi = (baseMidi + spec.semitoneOffset).clamp(12, 108);
                hitNote =
                    _PianoRollLiveKeyboardAndSynthDeckState._midiToCanonicalName(
                      midi,
                    );
                hitVel =
                    0.50 +
                    (dy / math.max(1.0, blackKeyHeight)).clamp(0.0, 1.0) * 0.50;
                break;
              }
            }
          }
          if (hitNote == null) {
            final slot = (dx / whiteKeyWidth).floor().clamp(
              0,
              whiteKeyCount - 1,
            );
            final midi = (baseMidi +
                    _PianoRollLiveKeyboardAndSynthDeckState
                        ._whiteKeyOffsets[slot])
                .clamp(12, 108);
            hitNote =
                _PianoRollLiveKeyboardAndSynthDeckState._midiToCanonicalName(
                  midi,
                );
          }

          final prevNote = _activeGlissandoNotesByPointer[pointer];
          if (isInitialDown || hitNote != prevNote) {
            _activeGlissandoNotesByPointer[pointer] = hitNote;
            if (!isInitialDown &&
                prevNote != null &&
                prevNote != hitNote &&
                !_activeGlissandoNotesByPointer.containsValue(prevNote) &&
                !_heldQwertyNotesByKey.containsValue(prevNote)) {
              widget.controller.webAudio.noteOff(prevNote);
            }
            _triggerNotePlay(hitNote, hitVel);
          }
        }

        void releaseGlissandoPointer(int pointer) {
          final prevNote = _activeGlissandoNotesByPointer.remove(pointer);
          if (prevNote != null &&
              !_activeGlissandoNotesByPointer.containsValue(prevNote) &&
              !_heldQwertyNotesByKey.containsValue(prevNote)) {
            widget.controller.webAudio.noteOff(prevNote);
          }
        }

        return Listener(
          onPointerDown:
              (PointerDownEvent e) => handleGlissandoPointer(
                e.pointer,
                e.localPosition,
                isInitialDown: true,
              ),
          onPointerMove: (PointerMoveEvent e) {
            if (e.down &&
                _activeGlissandoNotesByPointer.containsKey(e.pointer)) {
              handleGlissandoPointer(
                e.pointer,
                e.localPosition,
                isInitialDown: false,
              );
            }
          },
          onPointerUp: (PointerUpEvent e) => releaseGlissandoPointer(e.pointer),
          onPointerCancel:
              (PointerCancelEvent e) => releaseGlissandoPointer(e.pointer),
          child: Stack(
            key: const Key('piano_roll_live_keys_strip'),
            children: <Widget>[
              Row(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  for (int i = 0; i < whiteKeyCount; i++)
                    Expanded(
                      child: Builder(
                        builder: (BuildContext context) {
                          final midi = (baseMidi +
                                  _PianoRollLiveKeyboardAndSynthDeckState
                                      ._whiteKeyOffsets[i])
                              .clamp(12, 108);
                          final noteName =
                              _PianoRollLiveKeyboardAndSynthDeckState._midiToCanonicalName(
                                midi,
                              );
                          final isPressed = _lastPlayedNote == noteName;
                          final isRootC = midi % 12 == 0;
                          return GestureDetector(
                            key: Key('piano_roll_live_key_$noteName'),
                            behavior: HitTestBehavior.translucent,
                            child: Container(
                              margin: const EdgeInsets.symmetric(
                                horizontal: 1.5,
                                vertical: 2.0,
                              ),
                              padding: EdgeInsets.only(
                                bottom: keyBox.maxHeight < 65.0 ? 2.5 : 6.0,
                              ),
                              alignment: Alignment.bottomCenter,
                              decoration: BoxDecoration(
                                gradient: LinearGradient(
                                  begin: Alignment.topCenter,
                                  end: Alignment.bottomCenter,
                                  colors:
                                      isPressed
                                          ? (isLightMode
                                              ? const <Color>[
                                                Color(0xFF0284C7),
                                                Color(0xFF0369A1),
                                              ]
                                              : const <Color>[
                                                AppConstants.accentCyan,
                                                AppConstants.accentTeal,
                                              ])
                                          : (isLightMode
                                              ? const <Color>[
                                                Colors.white,
                                                Color(0xFFF1F5F9),
                                              ]
                                              : const <Color>[
                                                Color(0xFFEAEFF8),
                                                Color(0xFFCBD5E1),
                                              ]),
                                ),
                                borderRadius: const BorderRadius.only(
                                  bottomLeft: Radius.circular(5.0),
                                  bottomRight: Radius.circular(5.0),
                                  topLeft: Radius.circular(2.5),
                                  topRight: Radius.circular(2.5),
                                ),
                                border: Border.all(
                                  color:
                                      isPressed
                                          ? (isLightMode
                                              ? const Color(0xFF0369A1)
                                              : AppConstants.accentCyan)
                                          : (isLightMode
                                              ? const Color(0xFFCBD5E1)
                                              : const Color(0xFF94A3B8)),
                                  width: 0.8,
                                ),
                              ),
                              child: Container(
                                key: Key(
                                  'piano_roll_live_key_note_badge_$noteName',
                                ),
                                height: 14.0,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 3.5,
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
                                    noteName,
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.0,
                                      height: 1.0,
                                      fontWeight:
                                          isRootC
                                              ? FontWeight.w800
                                              : FontWeight.w700,
                                      color:
                                          isPressed && isLightMode
                                              ? Colors.white
                                              : const Color(0xFF0F172A),
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                    ),
                                  ),
                                ),
                              ),
                            ),
                          );
                        },
                      ),
                    ),
                ],
              ),
              for (final spec in activeBlackSpecs)
                Positioned(
                  left:
                      (spec.whiteSlotAfter + 1) * whiteKeyWidth -
                      blackKeyWidth * 0.5,
                  top: 0,
                  width: blackKeyWidth,
                  height: blackKeyHeight,
                  child: Builder(
                    builder: (BuildContext context) {
                      final midi = (baseMidi + spec.semitoneOffset).clamp(
                        12,
                        108,
                      );
                      final noteName =
                          _PianoRollLiveKeyboardAndSynthDeckState._midiToCanonicalName(
                            midi,
                          );
                      final isPressed = _lastPlayedNote == noteName;
                      return GestureDetector(
                        key: Key('piano_roll_live_key_$noteName'),
                        behavior: HitTestBehavior.translucent,
                        child: Container(
                          padding: EdgeInsets.only(
                            bottom: keyBox.maxHeight < 65.0 ? 2.0 : 5.0,
                          ),
                          alignment: Alignment.bottomCenter,
                          decoration: BoxDecoration(
                            gradient: LinearGradient(
                              begin: Alignment.topCenter,
                              end: Alignment.bottomCenter,
                              colors:
                                  isPressed
                                      ? (isLightMode
                                          ? const <Color>[
                                            Color(0xFFB45309),
                                            Color(0xFF92400E),
                                          ]
                                          : const <Color>[
                                            AppConstants.accentAmber,
                                            Color(0xFFD97706),
                                          ])
                                      : (isLightMode
                                          ? const <Color>[
                                            Color(0xFF1E293B),
                                            Color(0xFF0F172A),
                                          ]
                                          : const <Color>[
                                            Color(0xFF1E293B),
                                            Color(0xFF090D16),
                                          ]),
                            ),
                            borderRadius: const BorderRadius.only(
                              bottomLeft: Radius.circular(5.0),
                              bottomRight: Radius.circular(5.0),
                            ),
                            border: Border.all(
                              color:
                                  isPressed
                                      ? (isLightMode
                                          ? const Color(0xFFB45309)
                                          : AppConstants.accentAmber)
                                      : const Color(0xFF334155),
                              width: 0.8,
                            ),
                            boxShadow: <BoxShadow>[
                              BoxShadow(
                                color: Colors.black.withValues(
                                  alpha: isLightMode ? 0.16 : 0.45,
                                ),
                                blurRadius: 3.0,
                                offset: const Offset(0, 2),
                              ),
                            ],
                          ),
                          child: Container(
                            key: Key(
                              'piano_roll_live_key_note_badge_$noteName',
                            ),
                            height: 14.0,
                            padding: EdgeInsets.symmetric(
                              horizontal: blackKeyWidth < 28.0 ? 1.0 : 3.0,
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
                                noteName,
                                maxLines: 1,
                                softWrap: false,
                                overflow: TextOverflow.visible,
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  height: 1.0,
                                  letterSpacing:
                                      blackKeyWidth < 28.0 ? -0.4 : 0.0,
                                  fontWeight: FontWeight.w700,
                                  color:
                                      isPressed
                                          ? (isLightMode
                                              ? Colors.white
                                              : const Color(0xFF090D16))
                                          : (isLightMode
                                              ? const Color(0xFFE2E8F0)
                                              : AppConstants.secondaryText),
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                            ),
                          ),
                        ),
                      );
                    },
                  ),
                ),
            ],
          ),
        );
      },
    );
  }
}

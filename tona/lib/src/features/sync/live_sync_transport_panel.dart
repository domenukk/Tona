import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../preferences/theme_manager.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

/// Legacy 2-state synchronization transport mode kept for backwards compatibility.
enum SyncTransportMode {
  globalLockstep(
    'Global Lockstep',
    'Transport playhead, tempo, and scene changes are shared synchronously with all peers',
    TonaIcon.hub,
  ),
  localCueSolo(
    'Local Cue Solo',
    'Transport and soloed edits are auditioned privately without affecting the live master jam',
    TonaIcon.headphones,
  );

  const SyncTransportMode(this.label, this.description, this.icon);

  final String label;
  final String description;
  final TonaIcon icon;
}

/// Canonical 3-mode transport participation selector (`Track AE.2`).
enum SyncParticipationMode {
  globalLockstep(
    'global_lockstep',
    'Global Lockstep',
    'Lockstep',
    'Outputs 1/2',
    'Locks playhead, tempo, and scene launches across peers',
    TonaIcon.hub,
    AppConstants.accentCyan,
  ),
  quantizedBarSync(
    'quantized_bar_sync',
    'Quantized Bar Sync',
    'Bar Sync',
    'Outputs 1/2',
    'Shared BPM and 4-beat quantum phase stay locked while sections loop locally',
    TonaIcon.link,
    AppConstants.accentTeal,
  ),
  freeCueSolo(
    'free_cue_solo',
    'Cue Solo',
    'Cue Solo',
    'Outputs 3/4',
    'Local playhead, seeks, soloed tracks, and @Agent A/B auditions route privately to Cue Monitor Bus (Outputs 3/4)',
    TonaIcon.headphones,
    AppConstants.accentLavender,
  );

  const SyncParticipationMode(
    this.wireValue,
    this.label,
    this.shortLabel,
    this.outputBusLabel,
    this.description,
    this.icon,
    this.accentColor,
  );

  final String wireValue;
  final String label;
  final String shortLabel;
  final String outputBusLabel;
  final String description;
  final TonaIcon icon;
  final Color accentColor;

  static const SyncParticipationMode midiClockOut = quantizedBarSync;
  static const SyncParticipationMode abletonLink = globalLockstep;
  static const SyncParticipationMode cueSolo = freeCueSolo;
}

/// Alias for [SyncParticipationMode] supporting protocol mode callers.
typedef SyncProtocolMode = SyncParticipationMode;

extension LiveSyncControllerAliases on TonaStudioController {
  bool get abletonLinkEnabled => isLinkEnabled;
  int get abletonLinkPeers => syncTelemetry.peerCount;
  SyncParticipationMode get activeSyncMode => syncParticipationMode;

  void toggleAbletonLink([bool? enabled]) => toggleLinkSync(enabled);

  void setActiveSyncMode(SyncParticipationMode mode) =>
      setSyncParticipationMode(mode);

  void toggleCueBus([bool? enabled]) {
    final next = enabled ?? !cueBusEnabled;
    setAgentAuditionCueActive(next);
    if (!next && syncParticipationMode == SyncParticipationMode.freeCueSolo) {
      setSyncParticipationMode(SyncParticipationMode.globalLockstep);
    }
  }
}

/// Telemetry state snapshot for Ableton Link, WAN PLL, and Cue Solo transport (`Track AE.2`).
@immutable
class LinkSyncTelemetry {
  const LinkSyncTelemetry({
    required this.isLinkEnabled,
    required this.peerCount,
    required this.tempo,
    required this.quantum,
    required this.phase,
    required this.beat,
    required this.transportMode,
    required this.activePeers,
    this.participationMode = SyncParticipationMode.globalLockstep,
    this.cueBusEnabled = false,
    this.masterLockstepBeat = 1.0,
    this.cueSoloBeat = 1.0,
  });

  final bool isLinkEnabled;
  final int peerCount;
  final double tempo;
  final double quantum;
  final double phase; // 0.0 to 1.0
  final double beat;
  final SyncTransportMode transportMode;
  final List<RemotePeerPresence> activePeers;
  final SyncParticipationMode participationMode;
  final bool cueBusEnabled;
  final double masterLockstepBeat;
  final double cueSoloBeat;

  /// Active hardware output bus label (`Outputs 3/4` when private cue solo is active).
  String get outputBusLabel =>
      cueBusEnabled || participationMode == SyncParticipationMode.freeCueSolo
          ? 'Outputs 3/4'
          : 'Outputs 1/2';

  /// Default idle telemetry state.
  static const LinkSyncTelemetry initial = LinkSyncTelemetry(
    isLinkEnabled: false,
    peerCount: 0,
    tempo: 120.0,
    quantum: 4.0,
    phase: 0.0,
    beat: 1.0,
    transportMode: SyncTransportMode.globalLockstep,
    participationMode: SyncParticipationMode.globalLockstep,
    cueBusEnabled: false,
    masterLockstepBeat: 1.0,
    cueSoloBeat: 1.0,
    activePeers: <RemotePeerPresence>[],
  );
}

/// Presence and focus descriptor for a connected peer.
@immutable
class RemotePeerPresence {
  const RemotePeerPresence({
    required this.peerId,
    required this.name,
    required this.color,
    required this.activeTrack,
    required this.isCueSolo,
    required this.pingMs,
  });

  final String peerId;
  final String name;
  final Color color;
  final String activeTrack;
  final bool isCueSolo;
  final int pingMs;
}

/// Live HUD Panel for Ableton Link clock sync, 3-mode `SyncParticipationMode` selector,
/// and private Cue Monitor Bus (`Outputs 3/4`) transport management (`Track AE.2`).
class LiveSyncTransportPanel extends StatelessWidget {
  const LiveSyncTransportPanel({
    super.key,
    this.controller,
    this.telemetry = LinkSyncTelemetry.initial,
    this.compact = false,
    this.onToggleLink,
    this.onTempoChanged,
    this.onTransportModeChanged,
    this.onParticipationModeChanged,
    this.onCueSoloSeek,
  });

  final TonaStudioController? controller;
  final LinkSyncTelemetry telemetry;
  final bool compact;
  final ValueChanged<bool>? onToggleLink;
  final ValueChanged<double>? onTempoChanged;
  final ValueChanged<SyncTransportMode>? onTransportModeChanged;
  final ValueChanged<SyncParticipationMode>? onParticipationModeChanged;
  final ValueChanged<double>? onCueSoloSeek;

  static double _resolveSyncBeatsPerBar(TonaStudioController c) {
    var rawSig =
        c.transport.timeSignature.trim().isNotEmpty
            ? c.transport.timeSignature.trim()
            : '4/4';
    if (rawSig == '4/4' && c.sourceCode.isNotEmpty) {
      for (final rawLine in c.sourceCode.split('\n')) {
        final line = rawLine.trim();
        if (line.startsWith('meter:') || line.startsWith('time_signature:')) {
          final colonIdx = line.indexOf(':');
          final candidate = line.substring(colonIdx + 1).trim();
          if (candidate.contains('/')) {
            rawSig = candidate;
            break;
          }
        }
      }
    }
    final parts = rawSig.split('/');
    final numVal =
        parts.isNotEmpty ? (double.tryParse(parts[0].trim()) ?? 4.0) : 4.0;
    final denVal =
        parts.length > 1 ? (double.tryParse(parts[1].trim()) ?? 4.0) : 4.0;
    if (numVal <= 0.0 || denVal <= 0.0) return 4.0;
    return numVal * (4.0 / denVal);
  }

  /// Resolved sync telemetry with divide-by-zero phase guard and time-signature quantum fallback.
  LinkSyncTelemetry get effectiveTelemetry => _effectiveTelemetry;

  /// Resolved radial beat tick count rendered on the quantum phase arc.
  int get effectiveQuantumTickCount {
    final q = _effectiveTelemetry.quantum;
    return (q.isFinite && q > 0.0 ? q.round() : 4).clamp(1, 16);
  }

  LinkSyncTelemetry get _effectiveTelemetry {
    final c = controller;
    if (c == null) {
      if (telemetry.quantum > 0.0 && telemetry.phase.isFinite) {
        return telemetry;
      }
      final fallbackQuantum = telemetry.quantum > 0.0 ? telemetry.quantum : 4.0;
      final fallbackPhase =
          telemetry.phase.isFinite
              ? telemetry.phase.clamp(0.0, 1.0)
              : ((telemetry.beat % fallbackQuantum) / fallbackQuantum).clamp(
                0.0,
                1.0,
              );
      return LinkSyncTelemetry(
        isLinkEnabled: telemetry.isLinkEnabled,
        peerCount: telemetry.peerCount,
        tempo: telemetry.tempo,
        quantum: fallbackQuantum,
        phase: fallbackPhase,
        beat: telemetry.beat,
        transportMode: telemetry.transportMode,
        activePeers: telemetry.activePeers,
        participationMode: telemetry.participationMode,
        cueBusEnabled: telemetry.cueBusEnabled,
        masterLockstepBeat: telemetry.masterLockstepBeat,
        cueSoloBeat: telemetry.cueSoloBeat,
      );
    }
    final sync = c.syncTelemetry;
    final bpb = _resolveSyncBeatsPerBar(c);
    final safeQuantum =
        (sync.quantum <= 0.0 ||
                !sync.quantum.isFinite ||
                (bpb - 4.0).abs() > 1e-4)
            ? bpb
            : sync.quantum;
    final liveFrame = c.telemetryNotifier.value;
    final hasLiveOverride = !identical(liveFrame, c.telemetry);
    final _ = c.isPlaying;
    final effectiveTempo =
        hasLiveOverride
            ? liveFrame.bpm
            : ((c.bpm - sync.tempo).abs() > 1e-4 ? c.bpm : sync.tempo);
    final useSyncBeat =
        !hasLiveOverride || (liveFrame.currentBeat == 0.0 && sync.beat > 0.0);
    final effectiveBeat = useSyncBeat ? sync.beat : liveFrame.currentBeat;
    final effectiveMasterBeat =
        !useSyncBeat &&
                (c.activeSyncMode != SyncParticipationMode.freeCueSolo ||
                    sync.masterLockstepBeat == 0.0)
            ? liveFrame.currentBeat
            : sync.masterLockstepBeat;
    return LinkSyncTelemetry(
      isLinkEnabled: c.abletonLinkEnabled,
      peerCount:
          c.abletonLinkPeers > 0
              ? c.abletonLinkPeers
              : (telemetry.peerCount > 0
                  ? telemetry.peerCount
                  : telemetry.activePeers.length),
      tempo: effectiveTempo,
      quantum: safeQuantum,
      phase: ((effectiveBeat % safeQuantum) / safeQuantum).clamp(0.0, 1.0),
      beat: effectiveBeat,
      transportMode:
          c.activeSyncMode == SyncParticipationMode.freeCueSolo
              ? SyncTransportMode.localCueSolo
              : SyncTransportMode.globalLockstep,
      activePeers:
          telemetry.activePeers.isNotEmpty
              ? telemetry.activePeers
              : sync.activePeers,
      participationMode: c.activeSyncMode,
      cueBusEnabled: c.cueBusEnabled,
      masterLockstepBeat: effectiveMasterBeat,
      cueSoloBeat: sync.cueSoloBeat,
    );
  }

  void _handleToggleLink(bool enabled) {
    controller?.toggleLinkSync(enabled);
    onToggleLink?.call(enabled);
  }

  void _handleTempoChanged(double newBpm) {
    final clamped = newBpm.clamp(40.0, 300.0);
    if (controller != null) {
      final bpmLens =
          controller!.lens.inCodeValues
              .where((v) => v.paramName == 'bpm')
              .firstOrNull;
      if (bpmLens != null) {
        controller!.scrubInCodeValue(bpmLens, clamped);
      }
      controller!.setBpm(clamped);
      controller!.telemetryNotifier.value = controller!.telemetry.copyWith(
        bpm: clamped,
      );
    }
    onTempoChanged?.call(clamped);
  }

  void _handleSelectParticipationMode(SyncParticipationMode mode) {
    controller?.setSyncParticipationMode(mode);
    onParticipationModeChanged?.call(mode);
    final mappedLegacy =
        mode == SyncParticipationMode.freeCueSolo
            ? SyncTransportMode.localCueSolo
            : SyncTransportMode.globalLockstep;
    onTransportModeChanged?.call(mappedLegacy);
  }

  void _handleCycleLegacyTransportMode() {
    final eff = _effectiveTelemetry;
    final isCueSolo =
        eff.transportMode == SyncTransportMode.localCueSolo ||
        eff.participationMode == SyncParticipationMode.freeCueSolo;
    final nextLegacy =
        isCueSolo
            ? SyncTransportMode.globalLockstep
            : SyncTransportMode.localCueSolo;
    final nextParticipation =
        isCueSolo
            ? SyncParticipationMode.globalLockstep
            : SyncParticipationMode.freeCueSolo;
    controller?.setSyncParticipationMode(nextParticipation);
    onParticipationModeChanged?.call(nextParticipation);
    onTransportModeChanged?.call(nextLegacy);
  }

  void _handleCueSeek(double targetBeat) {
    controller?.seekCueSolo(targetBeat);
    onCueSoloSeek?.call(targetBeat);
  }

  @override
  Widget build(BuildContext context) {
    final StudioThemeScope? outerScope = StudioThemeScope.maybeOf(context);
    final listenable = Listenable.merge(<Listenable?>[
      controller,
      controller?.telemetryNotifier,
      controller?.transport,
      controller?.collab,
      controller?.themeManager,
      outerScope?.themeManager,
    ]);
    return ListenableBuilder(
      listenable: listenable,
      builder: (BuildContext context, _) {
        final scopeTheme = outerScope?.theme;
        final scopeMgrTheme = outerScope?.themeManager?.theme;
        final mgrTheme = controller?.themeManager.theme;
        final studioTheme =
            (scopeMgrTheme != null &&
                    (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
                        scopeMgrTheme.background.computeLuminance() > 0.45 ||
                        ((scopeTheme == null ||
                                scopeTheme.background.computeLuminance() <=
                                    0.45) &&
                            (mgrTheme == null ||
                                mgrTheme.background.computeLuminance() <=
                                    0.45))))
                ? scopeMgrTheme
                : (scopeTheme != null &&
                    (scopeTheme.mode == StudioThemeMode.abletonLight ||
                        scopeTheme.background.computeLuminance() > 0.45 ||
                        (mgrTheme != null &&
                            scopeTheme.mode != mgrTheme.mode)) &&
                    (mgrTheme == null ||
                        mgrTheme.background.computeLuminance() <= 0.45))
                ? scopeTheme
                : (mgrTheme != null &&
                    (mgrTheme.mode == StudioThemeMode.abletonLight ||
                        mgrTheme.background.computeLuminance() > 0.45))
                ? mgrTheme
                : (scopeTheme ?? mgrTheme ?? StudioThemeData.nordicObsidian);
        final isLightTheme =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final eff = _effectiveTelemetry;
        return StudioThemeScope(
          theme: studioTheme,
          themeManager: outerScope?.themeManager ?? controller?.themeManager,
          child: Container(
            key: const Key('live_sync_transport_panel'),
            padding: EdgeInsets.symmetric(
              horizontal: compact ? 6 : 10,
              vertical: compact ? 3 : 6,
            ),
            decoration: BoxDecoration(
              color: studioTheme.surface,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: studioTheme.divider, width: 0.8),
            ),
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  _buildLinkStatusPill(eff, studioTheme, isLightTheme),
                  if (!compact) ...<Widget>[
                    const SizedBox(width: 8),
                    _buildQuantumPhaseArc(eff, studioTheme, isLightTheme),
                  ],
                  SizedBox(width: compact ? 4 : 8),
                  _buildTempoNudgeControls(eff, studioTheme, isLightTheme),
                  if (!compact) ...<Widget>[
                    const SizedBox(width: 10),
                    _buildTransportModeToggle(eff, studioTheme, isLightTheme),
                  ],
                  SizedBox(width: compact ? 4 : 6),
                  _buildThreeModeParticipationStrip(
                    eff,
                    studioTheme,
                    isLightTheme,
                  ),
                  SizedBox(width: compact ? 4 : 8),
                  _buildCueMonitorBusBadge(eff, studioTheme, isLightTheme),
                  if (!compact) ...<Widget>[
                    const SizedBox(width: 8),
                    _buildPeerPresenceAvatars(eff, isLightTheme),
                  ],
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _buildLinkStatusPill(
    LinkSyncTelemetry eff,
    StudioThemeData studioTheme,
    bool isLightTheme,
  ) {
    final isLinked = eff.isLinkEnabled;
    final hasPeers = eff.peerCount > 0;
    final activeCyan =
        isLightTheme ? const Color(0xFF0369A1) : AppConstants.accentCyan;

    return Semantics(
      key: const Key('sync_link_toggle_btn'),
      button: true,
      child: TonaZeroLatencyTap.ink(
        gestureKey: const Key('sync_link_toggle_pill'),
        onTap: () => _handleToggleLink(!isLinked),
        onDoubleTap: () => _handleToggleLink(false),
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          key: const Key('sync_link_toggle_badge'),
          height: 24.0,
          padding: const EdgeInsets.symmetric(horizontal: 8.0),
          decoration: BoxDecoration(
            color:
                isLinked
                    ? (hasPeers
                        ? (isLightTheme
                            ? activeCyan.withValues(alpha: 0.14)
                            : const Color(0xFF0F3A48))
                        : studioTheme.interactiveSurface)
                    : studioTheme.card,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(
              color:
                  isLinked
                      ? (hasPeers ? activeCyan : studioTheme.border)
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
                  TonaIcon.link,
                  size: 13,
                  color:
                      isLinked
                          ? (hasPeers ? activeCyan : studioTheme.secondaryText)
                          : studioTheme.mutedText,
                ),
                const SizedBox(width: 5),
                Text(
                  isLinked
                      ? '${eff.peerCount} Link ${eff.peerCount == 1 ? "Peer" : "Peers"}'
                      : 'Link Off',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.5,
                    height: 1.0,
                    fontWeight: FontWeight.w600,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color:
                        isLinked
                            ? studioTheme.primaryText
                            : studioTheme.mutedText,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildQuantumPhaseArc(
    LinkSyncTelemetry eff,
    StudioThemeData studioTheme,
    bool isLightTheme,
  ) {
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onDoubleTap: () => _handleCueSeek(0.0),
      child: Container(
        key: const Key('sync_quantum_phase_badge'),
        width: 24.0,
        height: 24.0,
        alignment: Alignment.center,
        decoration: BoxDecoration(
          color: Colors.transparent,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(color: Colors.transparent, width: 0.8),
        ),
        child: CustomPaint(
          size: const Size(16, 16),
          painter: _PhaseArcPainter(
            phase: eff.phase,
            quantum: eff.quantum,
            color:
                isLightTheme
                    ? const Color(0xFF0369A1)
                    : AppConstants.accentCyan,
            trackColor: studioTheme.divider,
            isLightMode: isLightTheme,
          ),
        ),
      ),
    );
  }

  Widget _buildTempoNudgeControls(
    LinkSyncTelemetry eff,
    StudioThemeData studioTheme,
    bool isLightTheme,
  ) {
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        _buildNudgeButton(
          const Key('sync_tempo_nudge_down_btn'),
          '-0.1',
          () => _handleTempoChanged(eff.tempo - 0.1),
          studioTheme,
        ),
        const SizedBox(width: 2),
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: () => _handleTempoChanged(120.0),
          child: Container(
            key: const Key('sync_tempo_readout_badge'),
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 6.5),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: Colors.transparent, width: 0.8),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Text(
                '${eff.tempo.toStringAsFixed(1)} BPM',
                style: TextStyle(
                  fontSize: 10.5,
                  height: 1.0,
                  fontWeight: FontWeight.w700,
                  fontFamily: AppConstants.monoFontFamily,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color:
                      isLightTheme
                          ? const Color(0xFF92400E)
                          : AppConstants.accentAmber,
                ),
              ),
            ),
          ),
        ),
        const SizedBox(width: 2),
        _buildNudgeButton(
          const Key('sync_tempo_nudge_up_btn'),
          '+0.1',
          () => _handleTempoChanged(eff.tempo + 0.1),
          studioTheme,
        ),
      ],
    );
  }

  Widget _buildNudgeButton(
    Key key,
    String label,
    VoidCallback onPressed,
    StudioThemeData studioTheme,
  ) {
    return TonaZeroLatencyTap.ink(
      gestureKey: key,
      onTap: onPressed,
      onDoubleTap: () => _handleTempoChanged(120.0),
      borderRadius: BorderRadius.circular(5.0),
      child: Container(
        key: Key('sync_tempo_nudge_badge_$label'),
        height: 24.0,
        padding: const EdgeInsets.symmetric(horizontal: 6.0),
        decoration: BoxDecoration(
          color: studioTheme.interactiveSurface,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(color: studioTheme.divider, width: 0.8),
        ),
        child: Center(
          widthFactor: 1.0,
          child: Text(
            label,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.0,
              height: 1.0,
              fontWeight: FontWeight.w600,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              color: studioTheme.secondaryText,
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildTransportModeToggle(
    LinkSyncTelemetry eff,
    StudioThemeData studioTheme,
    bool isLightTheme,
  ) {
    final isCueSolo =
        eff.transportMode == SyncTransportMode.localCueSolo ||
        eff.participationMode == SyncParticipationMode.freeCueSolo;
    final activeLavender =
        isLightTheme ? const Color(0xFF6D28D9) : AppConstants.accentLavender;

    return TonaZeroLatencyTap.ink(
      gestureKey: const Key('sync_legacy_transport_mode_toggle'),
      onTap: _handleCycleLegacyTransportMode,
      onDoubleTap:
          () => _handleSelectParticipationMode(
            SyncParticipationMode.globalLockstep,
          ),
      borderRadius: BorderRadius.circular(5.0),
      child: Container(
        key: const Key('sync_legacy_transport_mode_badge'),
        height: 24.0,
        padding: const EdgeInsets.symmetric(horizontal: 8.0),
        decoration: BoxDecoration(
          color:
              isCueSolo
                  ? (isLightTheme
                      ? activeLavender.withValues(alpha: 0.16)
                      : const Color(0xFF4C1D95))
                  : studioTheme.interactiveSurface,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(
            color: isCueSolo ? activeLavender : studioTheme.divider,
            width: 0.8,
          ),
        ),
        child: Center(
          widthFactor: 1.0,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              TonaSvgIcon(
                eff.transportMode.icon,
                size: 13,
                color: isCueSolo ? activeLavender : studioTheme.secondaryText,
              ),
              const SizedBox(width: 5),
              Text(
                eff.transportMode.label,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.5,
                  height: 1.0,
                  fontWeight: FontWeight.w600,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color:
                      isCueSolo
                          ? (isLightTheme ? activeLavender : Colors.white)
                          : studioTheme.secondaryText,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildThreeModeParticipationStrip(
    LinkSyncTelemetry eff,
    StudioThemeData studioTheme,
    bool isLightTheme,
  ) {
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: SyncParticipationMode.values
          .map((SyncParticipationMode mode) {
            final selected = eff.participationMode == mode;
            final activeColor =
                isLightTheme
                    ? switch (mode) {
                      SyncParticipationMode.globalLockstep => const Color(
                        0xFF0369A1,
                      ),
                      SyncParticipationMode.quantizedBarSync => const Color(
                        0xFF0F766E,
                      ),
                      SyncParticipationMode.freeCueSolo => const Color(
                        0xFF6D28D9,
                      ),
                    }
                    : mode.accentColor;
            return Padding(
              padding: const EdgeInsets.only(right: 4),
              child: TonaZeroLatencyTap.ink(
                gestureKey: Key('sync_mode_pill_${mode.name}'),
                onTap: () => _handleSelectParticipationMode(mode),
                onDoubleTap:
                    () => _handleSelectParticipationMode(
                      SyncParticipationMode.globalLockstep,
                    ),
                borderRadius: BorderRadius.circular(5.0),
                child: Container(
                  key: Key('sync_mode_badge_${mode.name}'),
                  height: 24.0,
                  padding: const EdgeInsets.symmetric(horizontal: 7.5),
                  decoration: BoxDecoration(
                    color:
                        selected
                            ? (isLightTheme
                                ? activeColor.withValues(alpha: 0.16)
                                : mode.accentColor.withValues(alpha: 0.22))
                            : studioTheme.card,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(
                      color: selected ? activeColor : studioTheme.divider,
                      width: 0.8,
                    ),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      mode.shortLabel,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10,
                        height: 1.0,
                        fontWeight:
                            selected ? FontWeight.w700 : FontWeight.w500,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color:
                            selected ? activeColor : studioTheme.secondaryText,
                      ),
                    ),
                  ),
                ),
              ),
            );
          })
          .toList(growable: false),
    );
  }

  Widget _buildCueMonitorBusBadge(
    LinkSyncTelemetry eff,
    StudioThemeData studioTheme,
    bool isLightTheme,
  ) {
    final isCueActive =
        eff.cueBusEnabled ||
        eff.participationMode == SyncParticipationMode.freeCueSolo;
    final activeCyan =
        isLightTheme ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final activeLavender =
        isLightTheme ? const Color(0xFF6D28D9) : AppConstants.accentLavender;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: () {
            controller?.toggleCueBus(false);
            _handleSelectParticipationMode(
              SyncParticipationMode.globalLockstep,
            );
          },
          child: Container(
            key: const Key('sync_cue_bus_badge'),
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 7.5),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: Colors.transparent, width: 0.8),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Text(
                '${eff.outputBusLabel} · M:${eff.masterLockstepBeat.toStringAsFixed(1)}b · C:${eff.cueSoloBeat.toStringAsFixed(1)}b',
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: FontWeight.w600,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color: isCueActive ? activeLavender : studioTheme.mutedText,
                ),
              ),
            ),
          ),
        ),
        if (isCueActive) ...<Widget>[
          const SizedBox(width: 4),
          TonaZeroLatencyTap.ink(
            gestureKey: const Key('sync_cue_seek_bar5_btn'),
            onTap: () => _handleCueSeek(16.0),
            onDoubleTap: () => _handleCueSeek(0.0),
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              key: const Key('sync_cue_seek_bar5_badge'),
              height: 24.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.5),
              decoration: BoxDecoration(
                color: studioTheme.interactiveSurface,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(
                  color:
                      isLightTheme
                          ? activeCyan
                          : AppConstants.accentCyan.withValues(alpha: 0.55),
                  width: 0.8,
                ),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  'Cue 16.0b',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: activeCyan,
                  ),
                ),
              ),
            ),
          ),
        ],
      ],
    );
  }

  Widget _buildPeerPresenceAvatars(LinkSyncTelemetry eff, bool isLightTheme) {
    return Row(
      mainAxisSize: MainAxisSize.min,
      children:
          eff.activePeers.map((RemotePeerPresence peer) {
            final peerColor =
                (isLightTheme && peer.color.computeLuminance() > 0.22)
                    ? Color.lerp(peer.color, const Color(0xFF0F172A), 0.58)!
                    : peer.color;
            return Padding(
              padding: const EdgeInsets.only(right: 6),
              child: Tooltip(
                message:
                    '${peer.name}\nTrack: ${peer.activeTrack}\nLatency: ${peer.pingMs}ms\nMode: ${peer.isCueSolo ? "Cue Solo" : "Lockstep"}',
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () {
                    if (peer.activeTrack.isNotEmpty) {
                      controller?.selectInstrument(peer.activeTrack);
                    }
                    if (peer.isCueSolo || peer.activeTrack.isEmpty) {
                      _handleSelectParticipationMode(
                        SyncParticipationMode.globalLockstep,
                      );
                    }
                  },
                  child: Container(
                    key: Key('sync_peer_avatar_${peer.peerId}'),
                    width: 24.0,
                    height: 24.0,
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        peer.name.trim().isNotEmpty
                            ? peer.name.trim().characters.first.toUpperCase()
                            : '?',
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10,
                          height: 1.0,
                          fontWeight: FontWeight.bold,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: peerColor,
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            );
          }).toList(),
    );
  }
}

typedef _PhaseArcPainter = PhaseArcPainter;

class PhaseArcPainter extends CustomPainter {
  const PhaseArcPainter({
    required this.phase,
    required this.quantum,
    required this.color,
    this.trackColor = const Color(0xFF1E293B),
    this.isLightMode = false,
  });

  final double phase;
  final double quantum;
  final Color color;
  final Color trackColor;
  final bool isLightMode;

  Color get effectiveArcColor =>
      (isLightMode && color.computeLuminance() > 0.35)
          ? Color.lerp(color, const Color(0xFF0F172A), 0.38)!
          : color;

  Color get effectiveTrackColor =>
      (isLightMode && trackColor.computeLuminance() < 0.25)
          ? const Color(0xFFCBD5E1)
          : trackColor;

  int get quantumTickCount =>
      (quantum.isFinite && quantum > 0.0 ? quantum.round() : 4).clamp(1, 16);

  @override
  void paint(Canvas canvas, Size size) {
    final center = Offset(size.width / 2, size.height / 2);
    final radius = size.width / 2 - 2;

    final backgroundPaint =
        Paint()
          ..color = effectiveTrackColor
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2.5;

    final tickPaint =
        Paint()
          ..color = effectiveArcColor.withValues(alpha: 0.45)
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1.0;

    final arcPaint =
        Paint()
          ..color = effectiveArcColor
          ..style = PaintingStyle.stroke
          ..strokeCap = StrokeCap.round
          ..strokeWidth = 2.5;

    canvas.drawCircle(center, radius, backgroundPaint);

    final ticks = quantumTickCount;
    for (int i = 0; i < ticks; i++) {
      final angle = -math.pi / 2 + (2 * math.pi * i / ticks);
      final inner = Offset(
        center.dx + (radius - 2.2) * math.cos(angle),
        center.dy + (radius - 2.2) * math.sin(angle),
      );
      final outer = Offset(
        center.dx + (radius + 1.2) * math.cos(angle),
        center.dy + (radius + 1.2) * math.sin(angle),
      );
      canvas.drawLine(inner, outer, tickPaint);
    }

    final sweepAngle = 2 * math.pi * phase.clamp(0.0, 1.0);
    canvas.drawArc(
      Rect.fromCircle(center: center, radius: radius),
      -math.pi / 2,
      sweepAngle,
      false,
      arcPaint,
    );
  }

  @override
  bool shouldRepaint(covariant PhaseArcPainter oldDelegate) {
    return oldDelegate.phase != phase ||
        oldDelegate.quantum != quantum ||
        oldDelegate.color != color ||
        oldDelegate.trackColor != trackColor ||
        oldDelegate.isLightMode != isLightMode;
  }
}

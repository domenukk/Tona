import 'dart:math' as math;

import 'package:flutter/gestures.dart' show kDoubleTapTimeout;
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart' show SchedulerBinding;

import '../../core/bridge/studio_bridge_web.dart'
    show stripEmbedParamFromBrowserUrl;
import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../preferences/theme_manager.dart';
import '../arranger/in_place_arrangement_mixer.dart';
import '../editor/tona_code_editor_panel.dart' show TonaSyntaxTextController;

part 'web_embed_deep_link_part.dart';
part 'web_embed_player_arrangement_part.dart';

final Map<String, Duration> _kEmbedTapStamps = <String, Duration>{};

void _embedZeroTap(String id, VoidCallback onSingle, [VoidCallback? onDouble]) {
  if (onDouble == null) return onSingle();
  if (_kEmbedTapStamps.length > 256) _kEmbedTapStamps.clear();
  final now = SchedulerBinding.instance.currentSystemFrameTimeStamp;
  final prev = _kEmbedTapStamps[id];
  if (prev != null && now > prev && now - prev <= kDoubleTapTimeout) {
    _kEmbedTapStamps.remove(id);
    return onDouble();
  }
  _kEmbedTapStamps[id] = now;
  SchedulerBinding.instance.ensureVisualUpdate();
  onSingle();
}

const BoxDecoration _kEmbedTransparentBadgeDeco = BoxDecoration(
  color: Colors.transparent,
  borderRadius: BorderRadius.all(Radius.circular(5.0)),
  border: Border.fromBorderSide(
    BorderSide(color: Colors.transparent, width: 0.8),
  ),
);

bool _isLightEmbedTheme(StudioThemeData t) =>
    t.mode == StudioThemeMode.abletonLight ||
    t.background.computeLuminance() > 0.45;

StudioThemeData _resolveEmbedTheme(
  BuildContext context, [
  TonaStudioController? c,
]) {
  final scope = StudioThemeScope.maybeOf(context);
  final scopeMgrTheme = scope?.themeManager?.theme;
  final scoped = scope?.theme;
  final mgrTheme = c?.themeManager.theme;
  if (scopeMgrTheme != null &&
      (_isLightEmbedTheme(scopeMgrTheme) ||
          (scoped != null &&
              !_isLightEmbedTheme(scoped) &&
              (mgrTheme == null || !_isLightEmbedTheme(mgrTheme))))) {
    return scopeMgrTheme;
  }
  if (c == null) return scoped ?? StudioThemeData.nordicObsidian;
  if (scoped != null &&
      !_isLightEmbedTheme(mgrTheme!) &&
      (_isLightEmbedTheme(scoped) || scoped.mode != mgrTheme.mode)) {
    return scoped;
  }
  return mgrTheme!;
}

/// Compact Interactive `<iframe>` Web Embed Player Card (`?embed=1`, `Track AO.3`).
class WebEmbedPlayerCard extends StatefulWidget {
  const WebEmbedPlayerCard({required this.controller, super.key});

  final TonaStudioController controller;

  @override
  State<WebEmbedPlayerCard> createState() => _WebEmbedPlayerCardState();
}

class _WebEmbedPlayerCardState extends State<WebEmbedPlayerCard> {
  bool _inspectingCode = false;
  final TonaSyntaxTextController _syntaxController = TonaSyntaxTextController();

  Color _embedAccent(Color raw, bool isLight) =>
      (isLight && raw.computeLuminance() > 0.25)
          ? Color.lerp(raw, const Color(0xFF0F172A), 0.52)!
          : raw;

  @override
  void dispose() {
    _syntaxController.dispose();
    super.dispose();
  }

  double _resolveEmbedBeatsPerBar(TonaStudioController c) {
    final ts = c.transport.timeSignature.trim();
    final slashIdx = ts.indexOf('/');
    if (slashIdx > 0 && slashIdx + 1 < ts.length) {
      final numVal = int.tryParse(ts.substring(0, slashIdx).trim()) ?? 4;
      final denVal = int.tryParse(ts.substring(slashIdx + 1).trim()) ?? 4;
      if (numVal > 0 && denVal > 0) return numVal * (4.0 / denVal);
    }
    return 4.0;
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      widget.controller,
      widget.controller.telemetryNotifier,
      widget.controller.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) {
      final c = widget.controller;
      if (_inspectingCode) {
        final isMainFile =
            c.activeTrackFile.isEmpty || c.activeTrackFile == 'main.tona';
        final activeCode = c.activeFileSourceCode;
        _syntaxController.text = activeCode;
        _syntaxController.updateSyntaxMetadata(
          tokens:
              isMainFile
                  ? c.lens.semanticTokens
                  : TonaSyntaxTextController.tokenizeSource(activeCode),
          diagnostics:
              isMainFile ? c.lens.diagnostics : const <TonaDiagnostic>[],
        );
      }
      final videoTrackIds = <String>{
        for (final inst in c.lens.instruments)
          if (inst.moduleType.toLowerCase().contains('video') ||
              inst.instrumentId.toLowerCase() == 'stage')
            inst.instrumentId.toLowerCase(),
        'stage',
      };
      final strips = c.arrangementTrackStrips
          .where(
            (ArrangementTrackStrip s) =>
                !videoTrackIds.contains(s.trackId.toLowerCase()) &&
                !videoTrackIds.contains(s.name.toLowerCase()),
          )
          .toList(growable: false);
      final theme = _resolveEmbedTheme(context, c);
      final isLight = _isLightEmbedTheme(theme);
      return StudioThemeScope(
        theme: theme,
        themeManager:
            StudioThemeScope.maybeOf(context)?.themeManager ?? c.themeManager,
        child: Scaffold(
          backgroundColor: theme.background,
          body: Container(
            key: const Key('web_embed_player_card'),
            margin: const EdgeInsets.all(8),
            padding: const EdgeInsets.all(12),
            decoration: BoxDecoration(
              color: theme.surface,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: theme.divider, width: 0.8),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                _buildTopHeaderRow(c, theme, isLight),
                const SizedBox(height: 8),
                Expanded(
                  child:
                      _inspectingCode
                          ? Container(
                            key: const Key('embed_code_preview_box'),
                            padding: const EdgeInsets.all(8),
                            decoration: _kEmbedTransparentBadgeDeco,
                            child: SingleChildScrollView(
                              child: Text.rich(
                                _syntaxController.buildTextSpan(
                                  context: context,
                                  style: TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 10.5,
                                    height: 1.38,
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                    color: theme.primaryText,
                                  ),
                                  withComposing: false,
                                ),
                                key: const Key('embed_code_syntax_rich_text'),
                              ),
                            ),
                          )
                          : _buildVisualizerAndStemStrip(
                            c,
                            strips,
                            theme,
                            isLight,
                          ),
                ),
              ],
            ),
          ),
        ),
      );
    },
  );

  Widget _buildTopHeaderRow(
    TonaStudioController c,
    StudioThemeData theme,
    bool isLight,
  ) {
    final cleanScale = c.lens.scale.replaceAll('#', '').trim();
    final cyanAccent = _embedAccent(theme.accentCyan, isLight);
    final tealAccent = _embedAccent(theme.accentTeal, isLight);
    final amberAccent = _embedAccent(theme.accentAmber, isLight);
    final playBg = c.isPlaying ? tealAccent : cyanAccent;
    final playFg = isLight ? Colors.white : Colors.black;
    final isNarrow = MediaQuery.sizeOf(context).width < 580.0;

    final actionButtons = <Widget>[
      InkWell(
        key: const Key('embed_inspect_code_btn'),
        onTap:
            () => _embedZeroTap(
              '${identityHashCode(c)}:inspect',
              () => setState(() => _inspectingCode = !_inspectingCode),
              () => setState(() => _inspectingCode = false),
            ),
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          key: const Key('embed_inspect_code_badge'),
          height: 26.0,
          padding: const EdgeInsets.symmetric(horizontal: 7.0),
          decoration: BoxDecoration(
            color: theme.card,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(color: cyanAccent, width: 0.8),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                TonaSvgIcon(TonaIcon.code, size: 12, color: cyanAccent),
                const SizedBox(width: 4),
                Text(
                  _inspectingCode ? 'Hide Code' : 'Inspect Code',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const [FontFeature.tabularFigures()],
                    color: cyanAccent,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
      const SizedBox(width: 6),
      InkWell(
        key: const Key('embed_fork_remix_btn'),
        onTap:
            () => _embedZeroTap(
              '${identityHashCode(c)}:fork',
              c.forkProjectCopyOnWrite,
              () => c.seekToBeat(0.0),
            ),
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          key: const Key('embed_fork_remix_badge'),
          height: 26.0,
          padding: const EdgeInsets.symmetric(horizontal: 7.0),
          decoration: BoxDecoration(
            color: amberAccent.withValues(alpha: 0.14),
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(color: amberAccent, width: 0.8),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                TonaSvgIcon(TonaIcon.gitFork, size: 12, color: amberAccent),
                const SizedBox(width: 4),
                Text(
                  'Fork & Remix',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const [FontFeature.tabularFigures()],
                    color: amberAccent,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
      const SizedBox(width: 6),
      InkWell(
        key: const Key('embed_open_in_tona_btn'),
        onTap:
            () => _embedZeroTap('${identityHashCode(c)}:open_full', () {
              stripEmbedParamFromBrowserUrl();
              c.setEmbedMode(false);
            }),
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          key: const Key('embed_open_in_tona_badge'),
          height: 26.0,
          padding: const EdgeInsets.symmetric(horizontal: 7.0),
          decoration: BoxDecoration(
            color: tealAccent.withValues(alpha: 0.14),
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(color: tealAccent, width: 0.8),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                TonaSvgIcon(TonaIcon.openInNew, size: 12, color: tealAccent),
                const SizedBox(width: 4),
                Text(
                  'Open in Tona',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const [FontFeature.tabularFigures()],
                    color: tealAccent,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    ];

    final mainRow = Row(
      children: <Widget>[
        const TonaBrandMark(key: Key('embed_tona_brand_mark'), size: 24.0),
        const SizedBox(width: 6),
        InkWell(
          key: const Key('embed_play_pause_btn'),
          onTap:
              () => _embedZeroTap(
                '${identityHashCode(c)}:play',
                c.togglePlayPause,
                () {
                  if (c.isPlaying) c.togglePlayPause();
                  c.seekToBeat(0.0);
                },
              ),
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            key: const Key('embed_play_pause_badge'),
            height: 28.0,
            padding: const EdgeInsets.symmetric(horizontal: 8.0),
            decoration: BoxDecoration(
              color: playBg,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: playBg, width: 0.8),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  TonaSvgIcon(
                    c.isPlaying ? TonaIcon.pause : TonaIcon.play,
                    size: 14,
                    color: playFg,
                  ),
                  const SizedBox(width: 4),
                  Text(
                    c.isPlaying ? 'Pause' : 'Play',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.5,
                      height: 1.0,
                      fontWeight: FontWeight.w800,
                      fontFeatures: const [FontFeature.tabularFigures()],
                      color: playFg,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
        const SizedBox(width: 6),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () => c.seekToBeat(0.0),
                child: Container(
                  key: const Key('embed_session_title_badge'),
                  height: 18.0,
                  padding: const EdgeInsets.symmetric(horizontal: 4.0),
                  alignment: Alignment.centerLeft,
                  decoration: _kEmbedTransparentBadgeDeco,
                  child: Text(
                    '${c.sessionTitle.replaceFirst("Untitled ", "").replaceFirst("Live ", "")} · ${c.lens.bpm.toStringAsFixed(0)} BPM · ${c.lens.root} ${cleanScale.isEmpty ? "minor" : cleanScale}',
                    key: const Key('embed_session_title_label'),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: isNarrow ? 10.0 : 10.5,
                      letterSpacing: isNarrow ? -0.35 : 0.0,
                      fontWeight: FontWeight.w700,
                      fontFeatures: const [FontFeature.tabularFigures()],
                      color: theme.primaryText,
                    ),
                  ),
                ),
              ),
              const SizedBox(height: 2.0),
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () => c.seekToBeat(0.0),
                child: Container(
                  key: const Key('embed_session_subtitle_badge'),
                  height: 18.0,
                  padding: const EdgeInsets.symmetric(horizontal: 4.0),
                  alignment: Alignment.centerLeft,
                  decoration: _kEmbedTransparentBadgeDeco,
                  child: Text(
                    c.jjWorkingCopyChangeId.isNotEmpty
                        ? 'Rev ${c.jjWorkingCopyChangeId}${c.forkCount > 0 ? ' · ${c.forkCount} ${c.forkCount == 1 ? 'fork' : 'forks'}' : ''}'
                        : (c.forkCount > 0
                            ? '${c.forkCount} ${c.forkCount == 1 ? 'fork' : 'forks'}'
                            : '${c.arrangementTrackStrips.length} ${c.arrangementTrackStrips.length == 1 ? 'stem' : 'stems'}'),
                    key: const Key('embed_session_subtitle_label'),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      letterSpacing: isNarrow ? -0.3 : 0.0,
                      fontFeatures: const [FontFeature.tabularFigures()],
                      color: theme.secondaryText,
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
        if (!isNarrow) ...<Widget>[const SizedBox(width: 8), ...actionButtons],
      ],
    );
    if (!isNarrow) return mainRow;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        mainRow,
        const SizedBox(height: 6),
        Row(children: actionButtons),
      ],
    );
  }

  Widget _buildVisualizerAndStemStrip(
    TonaStudioController c,
    List<ArrangementTrackStrip> strips,
    StudioThemeData theme,
    bool isLight,
  ) {
    final cyanAccent = _embedAccent(theme.accentCyan, isLight);
    final tealAccent = _embedAccent(theme.accentTeal, isLight);
    final amberAccent = _embedAccent(theme.accentAmber, isLight);
    final roseAccent = _embedAccent(theme.accentRose, isLight);
    void clearAllMuteSolo() {
      for (final st in strips) {
        if (st.isMuted) c.toggleTrackMute(st.trackId);
        if (st.isSoloed) c.toggleTrackSolo(st.trackId);
      }
    }

    final notifierTele = c.telemetryNotifier.value;
    final tele =
        (notifierTele.currentBeat > 0.0 ||
                notifierTele.peakL > 0.0001 ||
                notifierTele.peakR > 0.0001 ||
                notifierTele.rmsL > 0.0001 ||
                notifierTele.rmsR > 0.0001 ||
                notifierTele.integratedLufs > -69.9 ||
                notifierTele.spectrumBins.isNotEmpty)
            ? notifierTele
            : c.telemetry;
    final fft = tele.spectrumBins;
    final beat = math.max(tele.currentBeat, c.transport.playheadBeat);
    final rawRms = (tele.rmsL + tele.rmsR) * 0.5;
    final rawPeak = math.max(tele.peakL, tele.peakR);
    final hasSignal =
        c.isPlaying &&
        (rawRms > 0.0001 || rawPeak > 0.0001 || tele.integratedLufs > -69.9);
    final lufsVal =
        tele.integratedLufs > -69.9
            ? tele.integratedLufs
            : (rawRms > 0.0001
                ? (20.0 * (math.log(rawRms) / math.ln10) - 0.691)
                : -70.0);
    final dbtpVal =
        rawPeak > 0.0001 ? (20.0 * (math.log(rawPeak) / math.ln10)) : -70.0;
    final bpb = _resolveEmbedBeatsPerBar(c);
    final loopLen =
        tele.loopLengthBeats > 0.0 ? tele.loopLengthBeats : 4.0 * bpb;
    double totalArrangementBeats = loopLen;
    for (final sec in c.lens.sections) {
      final end = sec.startBeat + sec.durationBeats;
      if (end > totalArrangementBeats) totalArrangementBeats = end;
    }
    final clipsByTrack = <String, List<ArrangementClipBlock>>{
      for (final st in strips) st.trackId: c.clipsForTrack(st.trackId),
    };
    for (final clipList in clipsByTrack.values) {
      for (final cl in clipList) {
        final end = cl.startBeat + cl.lengthBeats;
        if (end > totalArrangementBeats) totalArrangementBeats = end;
      }
    }
    final totalBars = math.max(1, (totalArrangementBeats / bpb).round());
    final meteringReadout =
        hasSignal
            ? '${lufsVal.toStringAsFixed(1)} LUFS · ${dbtpVal.toStringAsFixed(1)} dBTP'
            : '${strips.length} ${strips.length == 1 ? 'track' : 'tracks'} · $totalBars ${totalBars == 1 ? 'bar' : 'bars'}';
    final progressValue =
        (!c.isPlaying && beat <= 0.0)
            ? 0.0
            : ((beat > 0.0 && beat % loopLen == 0.0)
                ? 1.0
                : ((beat % loopLen) / loopLen).clamp(0.0, 1.0));
    final activeSec =
        tele.activeSection ??
        c.lens.sections
            .where(
              (s) =>
                  beat >= s.startBeat && beat < s.startBeat + s.durationBeats,
            )
            .firstOrNull
            ?.name ??
        (c.lens.sections.isNotEmpty ? c.lens.sections.first.name : 'intro');

    final Widget spectrumStrip = Row(
      crossAxisAlignment: CrossAxisAlignment.end,
      children: List<Widget>.generate(fft.isNotEmpty ? fft.length : 24, (
        int i,
      ) {
        final barCount = fft.isNotEmpty ? fft.length : 24;
        final raw = i < fft.length ? fft[i] : rawRms;
        final isSilentLinear = raw >= 0.0 && raw <= 1e-6;
        final isSilentDb = raw < 0.0 && raw <= -79.9;
        final double v;
        if (isSilentLinear || isSilentDb || (!c.isPlaying && fft.isEmpty)) {
          v = 0.02;
        } else if (raw < 0.0) {
          v = ((raw + 80.0) / 80.0).clamp(0.02, 0.96);
        } else {
          final tiltBoostDb = 3.5 * (math.log(i + 1.0) / math.ln2);
          final db =
              20.0 * (math.log(math.max(raw, 1e-5)) / math.ln10) + tiltBoostDb;
          v = ((db + 72.0) / 66.0).clamp(0.02, 0.96);
        }
        final third = barCount ~/ 3;
        final lowAccent =
            isLight ? const Color(0xFFC2410C) : const Color(0xFFFF6D00);
        final barColor =
            i < third ? lowAccent : (i < third * 2 ? tealAccent : cyanAccent);
        return Expanded(
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 1),
            child: FractionallySizedBox(
              heightFactor: v,
              child: Container(
                key: Key('embed_fft_bar_$i'),
                decoration: BoxDecoration(
                  color: barColor.withValues(alpha: 0.55),
                  borderRadius: BorderRadius.circular(1.5),
                  border: Border.all(color: barColor, width: 0.8),
                ),
              ),
            ),
          ),
        );
      }),
    );

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Expanded(
          child: Container(
            key: const Key('embed_visualizer_box'),
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
            decoration: _kEmbedTransparentBadgeDeco,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    KeyedSubtree(
                      key: const Key('embed_bar_section_badge'),
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: () => c.seekToBeat(0.0),
                        child: Container(
                          key: const Key('embed_position_badge'),
                          height: 18.0,
                          constraints: const BoxConstraints(minWidth: 112.0),
                          padding: const EdgeInsets.symmetric(horizontal: 6.0),
                          decoration: _kEmbedTransparentBadgeDeco,
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              'Bar ${(beat / bpb).floor() + 1}.${(beat % bpb).floor() + 1} · #${activeSec.replaceFirst("#", "")}',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                fontWeight: FontWeight.w700,
                                fontFeatures: const [
                                  FontFeature.tabularFigures(),
                                ],
                                color: cyanAccent,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(width: 10),
                    Expanded(
                      child: LayoutBuilder(
                        builder: (BuildContext context, BoxConstraints box) {
                          final barW =
                              box.maxWidth > 1.0 ? box.maxWidth : 200.0;
                          void seekDx(double dx) => c.seekToBeat(
                            (((dx / barW).clamp(0.0, 1.0) * loopLen) * 4.0)
                                    .round() /
                                4.0,
                          );
                          return Listener(
                            behavior: HitTestBehavior.opaque,
                            onPointerDown: (d) => seekDx(d.localPosition.dx),
                            onPointerMove: (d) => seekDx(d.localPosition.dx),
                            child: GestureDetector(
                              behavior: HitTestBehavior.opaque,
                              onHorizontalDragUpdate:
                                  (d) => seekDx(d.localPosition.dx),
                              onDoubleTap: () => c.seekToBeat(0.0),
                              child: Container(
                                key: const Key('embed_progress_bar_box'),
                                height: 6.0,
                                decoration: BoxDecoration(
                                  color: theme.card,
                                  borderRadius: BorderRadius.circular(5.0),
                                  border: Border.all(
                                    color: theme.divider,
                                    width: 0.8,
                                  ),
                                ),
                                child: ClipRRect(
                                  borderRadius: BorderRadius.circular(5.0),
                                  child: LinearProgressIndicator(
                                    value: progressValue,
                                    minHeight: 4.4,
                                    backgroundColor: theme.card,
                                    valueColor: AlwaysStoppedAnimation<Color>(
                                      cyanAccent,
                                    ),
                                  ),
                                ),
                              ),
                            ),
                          );
                        },
                      ),
                    ),
                    const SizedBox(width: 10),
                    KeyedSubtree(
                      key: const Key('embed_metering_readout_badge'),
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: () => c.setMasterVolumeDb(0.0),
                        child: Container(
                          key: const Key('embed_loudness_badge'),
                          height: 18.0,
                          width: 158.0,
                          padding: const EdgeInsets.symmetric(horizontal: 6.0),
                          decoration: _kEmbedTransparentBadgeDeco,
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              meteringReadout,
                              maxLines: 1,
                              softWrap: false,
                              textAlign: TextAlign.center,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                fontWeight: FontWeight.w600,
                                fontFeatures: const [
                                  FontFeature.tabularFigures(),
                                ],
                                color:
                                    hasSignal
                                        ? tealAccent
                                        : theme.secondaryText,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 6),
                Expanded(
                  child: _buildEmbedMiniArrangementSection(
                    c: c,
                    strips: strips,
                    clipsByTrack: clipsByTrack,
                    totalArrangementBeats: totalArrangementBeats,
                    bpb: bpb,
                    beat: beat,
                    theme: theme,
                    isLight: isLight,
                    cyanAccent: cyanAccent,
                    spectrumStrip: spectrumStrip,
                  ),
                ),
              ],
            ),
          ),
        ),
        const SizedBox(height: 8),
        _buildEmbedStemStrip(
          c: c,
          strips: strips,
          theme: theme,
          isLight: isLight,
          roseAccent: roseAccent,
          amberAccent: amberAccent,
          clearAllMuteSolo: clearAllMuteSolo,
        ),
      ],
    );
  }
}

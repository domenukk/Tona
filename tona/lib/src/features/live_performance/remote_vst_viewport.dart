import 'dart:async';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/material.dart';

import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../../core/widgets/tactile_rotary_knob.dart';
import '../../core/widgets/tona_zero_latency_tap.dart';
import '../preferences/theme_manager.dart';
import 'tona_rack_web_iframe.dart';

/// 3-Tier Hybrid Remote VST Streaming status (`Track Group AF`).
enum RemoteVstTier {
  tier1LiveHost('Live Plugin Host', AppConstants.statusGreen),
  tier2FrozenVstem('Frozen Audio Stem', AppConstants.accentCyan),
  tier3SynthTwinFallback('Built-In Synth Twin', AppConstants.accentAmber);

  const RemoteVstTier(this.label, this.badgeColor);
  final String label;
  final Color badgeColor;
}

/// Display mode for Remote VST3 / CLAP plugin (`Track AF.3`).
enum RemoteVstDisplayMode {
  modeAVectorRack('Vector Controls'),
  modeBPixelStream('Live Plugin Window');

  const RemoteVstDisplayMode(this.label);
  final String label;
}

/// Reversible `YCoCg-R` screen-content tile packet (`GuiFramePacket`, `Track AF.3`).
@immutable
class GuiFramePacket {
  const GuiFramePacket({
    required this.frameNumber,
    required this.width,
    required this.height,
    required this.ycocgTriplets,
  });

  final int frameNumber;
  final int width;
  final int height;
  final List<({int y, int co, int cg})> ycocgTriplets;
}

/// Lossless `YCoCg-R` screen-content decoder and content-addressed `.vstem` SHA-256 computer (`Track AF.3`).
abstract final class GuiStreamDecoder {
  /// Reversibly decodes `YCoCg-R` triplets `(Y, Co, Cg)` into packed RGBA bytes `[R, G, B, 255]`.
  ///
  /// Inverse transform:
  /// `t = Y - (Cg >> 1)`, `G = Cg + t`, `B = t - (Co >> 1)`, `R = B + Co`.
  static Uint8List decodeYCoCgRFrame(GuiFramePacket packet) {
    final out = Uint8List(packet.ycocgTriplets.length * 4);
    for (int i = 0; i < packet.ycocgTriplets.length; i++) {
      final p = packet.ycocgTriplets[i];
      final t = p.y - (p.cg >> 1);
      final g = (p.cg + t).clamp(0, 255);
      final b = (t - (p.co >> 1)).clamp(0, 255);
      final r = (b + p.co).clamp(0, 255);
      final base = i * 4;
      out[base] = r;
      out[base + 1] = g;
      out[base + 2] = b;
      out[base + 3] = 255;
    }
    return out;
  }

  /// Computes a deterministic 64-hex-char SHA-256 content hash (`sha256:<64 hex>`)
  /// over an audio/frame payload buffer (`Track AF.1 & AF.3`).
  static String computePayloadSha256(List<int> payloadBytes) {
    final digest = sha256.convert(payloadBytes);
    return 'sha256:$digest';
  }
}

/// Monochrome-at-rest header pill button for launching a hosted VST3/CLAP GUI modal.
class RemoteVstOpenGuiPillButton extends StatelessWidget {
  const RemoteVstOpenGuiPillButton({
    super.key,
    required this.pluginId,
    required this.theme,
    required this.onTap,
  });

  final String pluginId;
  final StudioThemeData theme;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return TonaZeroLatencyTap.ink(
      gestureKey: Key('device_open_plugin_gui_$pluginId'),
      onTap: onTap,
      borderRadius: BorderRadius.circular(5.0),
      child: Container(
        key: Key('device_open_plugin_gui_badge_$pluginId'),
        height: 18.0,
        padding: const EdgeInsets.symmetric(horizontal: 5.5),
        decoration: BoxDecoration(
          color: theme.interactiveSurface,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(color: theme.divider, width: 0.8),
        ),
        child: Center(
          widthFactor: 1.0,
          child: Text(
            'GUI',
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.0,
              height: 1.0,
              fontWeight: FontWeight.w600,
              color: theme.secondaryText,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        ),
      ),
    );
  }
}

/// Remote VST3 / CLAP Plugin Viewport (`Track AF.3`).
///
/// Supports Mode A (Schema-Reflected `TactileRotaryKnob` Vector Rack) and Mode B
/// (60 FPS `YCoCg-R` screen-content pixel stream viewport with `GuiStreamDecoder`
/// RGBA tile rendering and pointer coordinate forwarding) plus Tier 1 / Tier 2 `.vstem` /
/// Tier 3 Fallback status badges.
class RemoteVstPluginViewport extends StatefulWidget {
  const RemoteVstPluginViewport({
    super.key,
    this.pluginId,
    this.pluginName = 'Plug-In Window',
    this.initialTier = RemoteVstTier.tier1LiveHost,
    this.initialMode = RemoteVstDisplayMode.modeAVectorRack,
    this.isWebPlatform = kIsWeb,
    this.isEmbeddedTonaRack = false,
    this.initialPatchJson,
    this.isPlaying = false,
    this.bpm = 120.0,
    this.beat = 0.0,
    this.onPatchChanged,
    this.cutoff,
    this.resonance,
    this.drive,
    this.mix,
    this.framePacket,
    this.onPointerForwarded,
    this.onParameterChanged,
    this.onParameterChangeEnd,
    this.onClose,
  });

  final String? pluginId;
  final String pluginName;
  final RemoteVstTier initialTier;
  final RemoteVstDisplayMode initialMode;
  final bool isWebPlatform;
  final bool isEmbeddedTonaRack;
  final String? initialPatchJson;
  final bool isPlaying;
  final double bpm;
  final double beat;
  final ValueChanged<String>? onPatchChanged;
  final double? cutoff;
  final double? resonance;
  final double? drive;
  final double? mix;
  final GuiFramePacket? framePacket;
  final void Function(Offset normalizedPos)? onPointerForwarded;
  final void Function(String paramId, double value)? onParameterChanged;
  final void Function(String paramId, double value)? onParameterChangeEnd;
  final VoidCallback? onClose;

  static Future<void> showModalDialog(
    BuildContext context, {
    required String pluginId,
    required String pluginName,
    required StudioThemeData theme,
    StudioThemeManager? themeManager,
    bool isWebPlatform = kIsWeb,
    bool isEmbeddedTonaRack = false,
    String? initialPatchJson,
    bool isPlaying = false,
    double bpm = 120.0,
    double beat = 0.0,
    ValueChanged<String>? onPatchChanged,
    double? cutoff,
    double? resonance,
    double? drive,
    double? mix,
    void Function(String paramId, double value)? onParameterChanged,
    void Function(String paramId, double value)? onParameterChangeEnd,
  }) {
    if (Navigator.maybeOf(context) == null) {
      return Future<void>.value();
    }
    final useExpandedWebRack = isEmbeddedTonaRack && isWebPlatform;
    final viewportSize = MediaQuery.sizeOf(context);
    final dialogW =
        useExpandedWebRack
            ? (viewportSize.width * 0.90).clamp(520.0, 1080.0)
            : 500.0;
    final dialogH =
        useExpandedWebRack
            ? (viewportSize.height * 0.84).clamp(360.0, 660.0)
            : 240.0;
    return showDialog<void>(
      context: context,
      builder: (BuildContext dialogCtx) {
        return StudioThemeScope(
          theme: theme,
          themeManager: themeManager,
          child: Dialog(
            key: Key('remote_vst_plugin_dialog_$pluginId'),
            backgroundColor: theme.surface,
            surfaceTintColor: Colors.transparent,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(10.0),
              side: BorderSide(color: theme.border, width: 0.8),
            ),
            child: SizedBox(
              width: dialogW,
              height: dialogH,
              child: Padding(
                padding: const EdgeInsets.all(8.0),
                child: RemoteVstPluginViewport(
                  pluginId: pluginId,
                  pluginName: pluginName,
                  initialMode:
                      useExpandedWebRack
                          ? RemoteVstDisplayMode.modeBPixelStream
                          : RemoteVstDisplayMode.modeAVectorRack,
                  isWebPlatform: isWebPlatform,
                  isEmbeddedTonaRack: isEmbeddedTonaRack,
                  initialPatchJson: initialPatchJson,
                  isPlaying: isPlaying,
                  bpm: bpm,
                  beat: beat,
                  onPatchChanged: onPatchChanged,
                  cutoff: cutoff,
                  resonance: resonance,
                  drive: drive,
                  mix: mix,
                  onClose: () => Navigator.maybeOf(dialogCtx)?.maybePop(),
                  onParameterChanged: onParameterChanged,
                  onParameterChangeEnd: onParameterChangeEnd,
                ),
              ),
            ),
          ),
        );
      },
    );
  }

  @override
  State<RemoteVstPluginViewport> createState() =>
      _RemoteVstPluginViewportState();
}

class _RemoteVstPluginViewportState extends State<RemoteVstPluginViewport> {
  late RemoteVstTier _tier;
  late RemoteVstDisplayMode _mode;
  late double _cutoff = widget.cutoff ?? 1200.0;
  late double _resonance = widget.resonance ?? 0.42;
  late double _drive = widget.drive ?? 0.25;
  late double _mix = widget.mix ?? 0.80;
  Offset _lastPointer = const Offset(0.5, 0.5);
  Timer? _tierDoubleTapTimer;
  Timer? _modeDoubleTapTimer;

  @override
  void initState() {
    super.initState();
    _tier = widget.initialTier;
    _mode = widget.initialMode;
  }

  @override
  void dispose() {
    _tierDoubleTapTimer?.cancel();
    _modeDoubleTapTimer?.cancel();
    super.dispose();
  }

  @override
  void didUpdateWidget(covariant RemoteVstPluginViewport oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.initialTier != oldWidget.initialTier) {
      _tier = widget.initialTier;
    }
    if (widget.initialMode != oldWidget.initialMode) {
      _mode = widget.initialMode;
    }
    if (widget.cutoff != null && widget.cutoff != oldWidget.cutoff) {
      _cutoff = widget.cutoff!;
    }
    if (widget.resonance != null && widget.resonance != oldWidget.resonance) {
      _resonance = widget.resonance!;
    }
    if (widget.drive != null && widget.drive != oldWidget.drive) {
      _drive = widget.drive!;
    }
    if (widget.mix != null && widget.mix != oldWidget.mix) {
      _mix = widget.mix!;
    }
  }

  void _resetPointerToCenter() {
    const center = Offset(0.5, 0.5);
    setState(() => _lastPointer = center);
    widget.onPointerForwarded?.call(center);
  }

  void _resetAllParametersToDefault() {
    setState(() {
      _cutoff = 1200.0;
      _resonance = 0.42;
      _drive = 0.25;
      _mix = 0.80;
      _tier = RemoteVstTier.tier1LiveHost;
      _mode = RemoteVstDisplayMode.modeAVectorRack;
    });
    for (final (String id, double val) in const <(String, double)>[
      ('cutoff', 1200.0),
      ('resonance', 0.42),
      ('drive', 0.25),
      ('mix', 0.80),
    ]) {
      widget.onParameterChanged?.call(id, val);
      widget.onParameterChangeEnd?.call(id, val);
    }
  }

  @override
  Widget build(BuildContext context) {
    final StudioThemeScope? scoped = StudioThemeScope.maybeOf(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[scoped?.themeManager]),
      builder: (BuildContext context, _) {
        final StudioThemeData studioTheme =
            (scoped?.themeManager != null &&
                    (scoped!.themeManager!.theme.mode ==
                            StudioThemeMode.abletonLight ||
                        scoped.themeManager!.theme.background
                                .computeLuminance() >
                            0.45 ||
                        scoped.theme.background.computeLuminance() <= 0.45))
                ? scoped.themeManager!.theme
                : (scoped?.theme ?? StudioThemeData.nordicObsidian);
        final bool isLightMode =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final Color activeCyan =
            isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
        final Color tierFgColor =
            isLightMode
                ? switch (_tier) {
                  RemoteVstTier.tier1LiveHost => const Color(0xFF15803D),
                  RemoteVstTier.tier2FrozenVstem => const Color(0xFF0369A1),
                  RemoteVstTier.tier3SynthTwinFallback => const Color(
                    0xFFB45309,
                  ),
                }
                : _tier.badgeColor;
        if (widget.isWebPlatform && !widget.isEmbeddedTonaRack) {
          return StudioThemeScope(
            theme: studioTheme,
            themeManager: scoped?.themeManager,
            child: Container(
              key: const Key('remote_vst_web_unsupported_notice'),
              padding: const EdgeInsets.all(14.0),
              decoration: BoxDecoration(
                color: studioTheme.card,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: studioTheme.divider, width: 0.8),
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisAlignment: MainAxisAlignment.center,
                children: <Widget>[
                  Row(
                    children: <Widget>[
                      TonaSvgIcon(
                        TonaIcon.widgets,
                        size: 14.0,
                        color: studioTheme.secondaryText,
                      ),
                      const SizedBox(width: 6.0),
                      Expanded(
                        child: Text(
                          '${widget.pluginName} · Desktop Host Required',
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 11.5,
                            fontWeight: FontWeight.w700,
                            color: studioTheme.primaryText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                      if (widget.onClose != null)
                        TonaZeroLatencyTap.ink(
                          gestureKey: const Key('remote_vst_plugin_close_btn'),
                          onTap: widget.onClose,
                          borderRadius: BorderRadius.circular(5.0),
                          child: Container(
                            width: 24.0,
                            height: 24.0,
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color: studioTheme.interactiveSurface,
                              borderRadius: BorderRadius.circular(5.0),
                              border: Border.all(
                                color: studioTheme.divider,
                                width: 0.8,
                              ),
                            ),
                            child: TonaSvgIcon(
                              TonaIcon.close,
                              size: 12.0,
                              color: studioTheme.secondaryText,
                            ),
                          ),
                        ),
                    ],
                  ),
                  const SizedBox(height: 10.0),
                  Text(
                    'Native VST3/CLAP plugin hosting and native GUI pixel streaming are only available in Tona Desktop. Use built-in WebAssembly DSP synths and effects in the browser.',
                    style: TextStyle(
                      fontSize: 11.0,
                      height: 1.4,
                      color: studioTheme.secondaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          );
        }
        return StudioThemeScope(
          theme: studioTheme,
          themeManager: scoped?.themeManager,
          child: Container(
            key: const Key('remote_vst_plugin_viewport'),
            padding: const EdgeInsets.all(10),
            decoration: BoxDecoration(
              color: studioTheme.card,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: studioTheme.divider, width: 0.8),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  child: Row(
                    children: <Widget>[
                      GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: _resetAllParametersToDefault,
                        child: Container(
                          key: const Key('remote_vst_plugin_title_badge'),
                          height: 24.0,
                          padding: const EdgeInsets.symmetric(horizontal: 6.5),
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
                                  TonaIcon.widgets,
                                  size: 13,
                                  color: activeCyan,
                                ),
                                const SizedBox(width: 4.5),
                                Text(
                                  widget.pluginName,
                                  style: TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 10.5,
                                    height: 1.0,
                                    fontWeight: FontWeight.w700,
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                    color: studioTheme.primaryText,
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 5),
                      InkWell(
                        key: const Key('remote_vst_tier_cycle_btn'),
                        borderRadius: BorderRadius.circular(5.0),
                        onTap: () {
                          if (_tierDoubleTapTimer?.isActive ?? false) {
                            _tierDoubleTapTimer?.cancel();
                            _tierDoubleTapTimer = null;
                            setState(() => _tier = RemoteVstTier.tier1LiveHost);
                            return;
                          }
                          _tierDoubleTapTimer = Timer(
                            const Duration(milliseconds: 85),
                            () {},
                          );
                          setState(() {
                            final nextIdx =
                                (_tier.index + 1) % RemoteVstTier.values.length;
                            _tier = RemoteVstTier.values[nextIdx];
                          });
                        },
                        child: Container(
                          key: const Key('remote_vst_tier_cycle_badge'),
                          height: 24.0,
                          padding: const EdgeInsets.symmetric(horizontal: 6.5),
                          decoration: BoxDecoration(
                            color: tierFgColor.withValues(
                              alpha: isLightMode ? 0.14 : 0.18,
                            ),
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(color: tierFgColor, width: 0.8),
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              _tier.label,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight: FontWeight.w700,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: tierFgColor,
                              ),
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 5),
                      InkWell(
                        key: const Key('remote_vst_mode_toggle_btn'),
                        borderRadius: BorderRadius.circular(5.0),
                        onTap: () {
                          if (_modeDoubleTapTimer?.isActive ?? false) {
                            _modeDoubleTapTimer?.cancel();
                            _modeDoubleTapTimer = null;
                            setState(
                              () =>
                                  _mode = RemoteVstDisplayMode.modeAVectorRack,
                            );
                            return;
                          }
                          _modeDoubleTapTimer = Timer(
                            const Duration(milliseconds: 85),
                            () {},
                          );
                          setState(() {
                            _mode =
                                _mode == RemoteVstDisplayMode.modeAVectorRack
                                    ? RemoteVstDisplayMode.modeBPixelStream
                                    : RemoteVstDisplayMode.modeAVectorRack;
                          });
                        },
                        child: Container(
                          key: const Key('remote_vst_mode_toggle_badge'),
                          height: 24.0,
                          padding: const EdgeInsets.symmetric(horizontal: 6.5),
                          decoration: BoxDecoration(
                            color: studioTheme.interactiveSurface,
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(color: activeCyan, width: 0.8),
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              _mode.label,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight: FontWeight.w700,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: activeCyan,
                              ),
                            ),
                          ),
                        ),
                      ),
                      if (widget.onClose != null) ...<Widget>[
                        const SizedBox(width: 5),
                        TonaZeroLatencyTap.ink(
                          gestureKey: const Key('remote_vst_plugin_close_btn'),
                          onTap: widget.onClose,
                          borderRadius: BorderRadius.circular(5.0),
                          child: Container(
                            width: 24.0,
                            height: 24.0,
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color: studioTheme.interactiveSurface,
                              borderRadius: BorderRadius.circular(5.0),
                              border: Border.all(
                                color: studioTheme.divider,
                                width: 0.8,
                              ),
                            ),
                            child: TonaSvgIcon(
                              TonaIcon.close,
                              size: 12.0,
                              color: studioTheme.secondaryText,
                            ),
                          ),
                        ),
                      ],
                    ],
                  ),
                ),
                const SizedBox(height: 8),
                Expanded(
                  child:
                      _mode == RemoteVstDisplayMode.modeAVectorRack
                          ? _buildModeAVectorRack()
                          : _buildModeBPixelStream(
                            studioTheme: studioTheme,
                            activeCyan: activeCyan,
                            isLightMode: isLightMode,
                          ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _buildModeAVectorRack() {
    return SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: Row(
        children: <Widget>[
          TactileRotaryKnob(
            key: const Key('remote_vst_knob_cutoff'),
            label: 'Cutoff',
            value: _cutoff,
            min: 20.0,
            max: 20000.0,
            defaultValue: 1200.0,
            unit: 'Hz',
            isLogarithmic: true,
            size: 42,
            onChanged: (double v) {
              setState(() => _cutoff = v);
              widget.onParameterChanged?.call('cutoff', v);
            },
            onChangeEnd:
                (double v) => widget.onParameterChangeEnd?.call('cutoff', v),
          ),
          const SizedBox(width: 12),
          TactileRotaryKnob(
            key: const Key('remote_vst_knob_resonance'),
            label: 'Resonance',
            value: _resonance,
            min: 0.0,
            max: 1.0,
            defaultValue: 0.42,
            size: 42,
            accentColor: AppConstants.accentAmber,
            onChanged: (double v) {
              setState(() => _resonance = v);
              widget.onParameterChanged?.call('resonance', v);
            },
            onChangeEnd:
                (double v) => widget.onParameterChangeEnd?.call('resonance', v),
          ),
          const SizedBox(width: 12),
          TactileRotaryKnob(
            key: const Key('remote_vst_knob_drive'),
            label: 'Drive',
            value: _drive,
            min: 0.0,
            max: 1.0,
            defaultValue: 0.25,
            size: 42,
            accentColor: AppConstants.accentRose,
            onChanged: (double v) {
              setState(() => _drive = v);
              widget.onParameterChanged?.call('drive', v);
            },
            onChangeEnd:
                (double v) => widget.onParameterChangeEnd?.call('drive', v),
          ),
          const SizedBox(width: 12),
          TactileRotaryKnob(
            key: const Key('remote_vst_knob_mix'),
            label: 'Mix',
            value: _mix,
            min: 0.0,
            max: 1.0,
            defaultValue: 0.80,
            size: 42,
            accentColor: AppConstants.accentTeal,
            onChanged: (double v) {
              setState(() => _mix = v);
              widget.onParameterChanged?.call('mix', v);
            },
            onChangeEnd:
                (double v) => widget.onParameterChangeEnd?.call('mix', v),
          ),
        ],
      ),
    );
  }

  Widget _buildModeBPixelStream({
    required StudioThemeData studioTheme,
    required Color activeCyan,
    required bool isLightMode,
  }) {
    if (widget.isEmbeddedTonaRack && widget.isWebPlatform) {
      return buildEmbeddedTonaRackSurface(
        pluginId: widget.pluginId ?? widget.pluginName,
        pluginName: widget.pluginName,
        backgroundColor: studioTheme.background,
        foregroundColor: studioTheme.primaryText,
        accentColor: activeCyan,
        initialPatchJson: widget.initialPatchJson,
        isPlaying: widget.isPlaying,
        bpm: widget.bpm,
        beat: widget.beat,
        onPatchChanged: widget.onPatchChanged,
      );
    }
    final packet = widget.framePacket;
    if (packet == null || packet.ycocgTriplets.isEmpty) {
      return Container(
        key: const Key('remote_vst_pixel_stream_empty'),
        decoration: BoxDecoration(
          color: Colors.transparent,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(color: Colors.transparent, width: 0.8),
        ),
        alignment: Alignment.center,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap:
              () =>
                  setState(() => _mode = RemoteVstDisplayMode.modeAVectorRack),
          child: Container(
            key: const Key('remote_vst_pixel_stream_empty_badge'),
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 10.0),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: Colors.transparent, width: 0.8),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Text(
                'Waiting for VST GUI video stream...',
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color: studioTheme.secondaryText,
                ),
              ),
            ),
          ),
        ),
      );
    }
    final decodedRgba = GuiStreamDecoder.decodeYCoCgRFrame(packet);

    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints constraints) {
        return GestureDetector(
          key: const Key('remote_vst_pixel_stream_surface'),
          behavior: HitTestBehavior.opaque,
          onDoubleTap: _resetPointerToCenter,
          onPanDown: (DragDownDetails d) {
            final nx = (d.localPosition.dx /
                    constraints.maxWidth.clamp(1.0, 4000.0))
                .clamp(0.0, 1.0);
            final ny = (d.localPosition.dy /
                    constraints.maxHeight.clamp(1.0, 4000.0))
                .clamp(0.0, 1.0);
            final pos = Offset(nx, ny);
            setState(() => _lastPointer = pos);
            widget.onPointerForwarded?.call(pos);
          },
          onPanUpdate: (DragUpdateDetails d) {
            final nx = (d.localPosition.dx /
                    constraints.maxWidth.clamp(1.0, 4000.0))
                .clamp(0.0, 1.0);
            final ny = (d.localPosition.dy /
                    constraints.maxHeight.clamp(1.0, 4000.0))
                .clamp(0.0, 1.0);
            final pos = Offset(nx, ny);
            setState(() => _lastPointer = pos);
            widget.onPointerForwarded?.call(pos);
          },
          child: Container(
            key: const Key('remote_vst_pixel_stream_card'),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: Colors.transparent, width: 0.8),
            ),
            padding: const EdgeInsets.all(6),
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: <Widget>[
                Expanded(
                  child: Row(
                    children: List<Widget>.generate(
                      (decodedRgba.length ~/ 4).clamp(1, 8),
                      (int idx) {
                        final b = idx * 4;
                        final c = Color.fromARGB(
                          decodedRgba[b + 3],
                          decodedRgba[b],
                          decodedRgba[b + 1],
                          decodedRgba[b + 2],
                        );
                        final tileBorderColor =
                            (isLightMode && c.computeLuminance() > 0.35)
                                ? Color.lerp(c, const Color(0xFF0F172A), 0.42)!
                                : c;
                        return Expanded(
                          child: Container(
                            key: Key('remote_vst_pixel_tile_$idx'),
                            margin: const EdgeInsets.symmetric(horizontal: 2),
                            decoration: BoxDecoration(
                              color: (isLightMode ? tileBorderColor : c)
                                  .withValues(alpha: 0.45),
                              borderRadius: BorderRadius.circular(5.0),
                              border: Border.all(
                                color: tileBorderColor.withValues(alpha: 0.75),
                                width: 0.8,
                              ),
                            ),
                          ),
                        );
                      },
                    ),
                  ),
                ),
                const SizedBox(height: 4),
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: _resetPointerToCenter,
                  child: Container(
                    key: const Key('remote_vst_pixel_stream_telemetry_badge'),
                    height: 18.0,
                    padding: const EdgeInsets.symmetric(horizontal: 6.0),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Tooltip(
                        message:
                            'Pointer (${_lastPointer.dx.toStringAsFixed(2)}, ${_lastPointer.dy.toStringAsFixed(2)})',
                        child: Text(
                          '60 FPS',
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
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
                ),
              ],
            ),
          ),
        );
      },
    );
  }
}

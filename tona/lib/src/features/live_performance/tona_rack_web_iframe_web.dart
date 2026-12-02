import 'dart:convert';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';
import 'dart:ui_web' as ui_web;

import 'package:flutter/material.dart';

import '../../core/protocol/studio_protocol.g.dart';
import 'tona_rack_web_iframe.dart';

@JS('document.createElement')
external JSObject _domCreateElement(JSString tagName);

@JS('window.addEventListener')
external void _windowAddEventListener(JSString type, JSFunction listener);

@JS('window.removeEventListener')
external void _windowRemoveEventListener(JSString type, JSFunction listener);

@JS('window.location.origin')
external JSString get _windowOrigin;

final Set<String> _registeredTonaRackViewTypes = <String>{};
final Map<String, JSObject> _activeIframeElements = <String, JSObject>{};

const String _kDomTagIframe = 'iframe';
const String _kDomAttrSrc = 'src';
const String _kDomAttrTitle = 'title';
const String _kDomAttrAllow = 'allow';
const String _kDomAttrStyle = 'style';
const String _kDomPropContentWindow = 'contentWindow';
const String _kDomMethodPostMessage = 'postMessage';
const String _kDomEventMessage = 'message';
const String _kDomPropOrigin = 'origin';
const String _kDomPropData = 'data';
const String _kIframeAllowPolicy =
    'autoplay; midi; clipboard-read; clipboard-write; cross-origin-isolated';
const String _kStyleWidth = 'width';
const String _kStyleHeight = 'height';
const String _kStyleBorder = 'border';
const String _kStyleBorderRadius = 'borderRadius';
const String _kStyleDisplay = 'display';
const String _kStyleBackgroundColor = 'backgroundColor';
const String _kCssFullExtent = '100%';
const String _kCssBorderNone = '0';
const String _kCssRadiusPx = '6px';
const String _kCssDisplayBlock = 'block';
const String _kCssRackBackdropHex = StudioEmbeddedPluginKeys.darkBackdropHex;
const String _kViewTypePrefix = 'tonarack-plugin-iframe-';
const double _kDarkLuminanceThreshold = 0.5;

void _postEnvelopeToIframe(String pluginId, Map<String, Object> fields) {
  final iframe = _activeIframeElements[pluginId];
  if (iframe == null) return;
  final rawWin = iframe.getProperty<JSAny?>(_kDomPropContentWindow.toJS);
  if (rawWin == null || !rawWin.isA<JSObject>()) return;
  final origin = _windowOrigin.toDart;
  if (origin.isEmpty || origin == 'null') return;
  final payload = <String, Object>{
    StudioEmbeddedPluginKeys.msgFieldChannel:
        StudioEmbeddedPluginKeys.embedChannel,
    StudioEmbeddedPluginKeys.msgFieldPluginId: pluginId,
    ...fields,
  };
  final encoded = jsonEncode(payload);
  try {
    (rawWin as JSObject).callMethod<JSAny?>(
      _kDomMethodPostMessage.toJS,
      encoded.toJS,
      origin.toJS,
    );
  } on Object catch (err) {
    debugPrint(
      '[tona_rack_web_iframe] postMessage failed for "$pluginId": $err',
    );
  }
}

/// Mirrors a live parameter value into an open embedded `TonaRack` iframe.
void postEmbeddedTonaRackParamImpl(
  String pluginId,
  String param,
  double value,
) {
  if (!value.isFinite) return;
  _postEnvelopeToIframe(pluginId, <String, Object>{
    StudioEmbeddedPluginKeys.msgFieldType:
        StudioEmbeddedPluginKeys.msgTypeSetParam,
    StudioEmbeddedPluginKeys.msgFieldParam: param,
    StudioEmbeddedPluginKeys.msgFieldValue: value,
  });
}

/// Mirrors a live host theme mode change into an open embedded `TonaRack` iframe.
void postEmbeddedTonaRackThemeImpl(String pluginId, {required bool isDark}) {
  _postEnvelopeToIframe(pluginId, <String, Object>{
    StudioEmbeddedPluginKeys.msgFieldType:
        StudioEmbeddedPluginKeys.msgTypeTheme,
    StudioEmbeddedPluginKeys.msgFieldIsDark: isDark,
  });
}

/// Embeds the same-origin Bevy WebGL2 TonaRack modular synthesizer (`modular_synth.html?embed=1`)
/// inside an `HtmlElementView` iframe with bidirectional same-origin `postMessage` sync.
Widget buildEmbeddedTonaRackSurfaceImpl({
  required String pluginId,
  required String pluginName,
  required Color backgroundColor,
  required Color foregroundColor,
  required Color accentColor,
  String? customSrc,
  String? initialPatchJson,
  bool isPlaying = false,
  double bpm = 120.0,
  double beat = 0.0,
  ValueChanged<String>? onPatchChanged,
}) => _EmbeddedTonaRackWebHost(
  pluginId: pluginId,
  pluginName: pluginName,
  backgroundColor: backgroundColor,
  customSrc: customSrc,
  initialPatchJson: initialPatchJson,
  isPlaying: isPlaying,
  bpm: bpm,
  beat: beat,
  onPatchChanged: onPatchChanged,
);

class _EmbeddedTonaRackWebHost extends StatefulWidget {
  const _EmbeddedTonaRackWebHost({
    required this.pluginId,
    required this.pluginName,
    required this.backgroundColor,
    this.customSrc,
    this.initialPatchJson,
    this.isPlaying = false,
    this.bpm = 120.0,
    this.beat = 0.0,
    this.onPatchChanged,
  });

  final String pluginId;
  final String pluginName;
  final Color backgroundColor;
  final String? customSrc;
  final String? initialPatchJson;
  final bool isPlaying;
  final double bpm;
  final double beat;
  final ValueChanged<String>? onPatchChanged;

  @override
  State<_EmbeddedTonaRackWebHost> createState() =>
      _EmbeddedTonaRackWebHostState();
}

class _EmbeddedTonaRackWebHostState extends State<_EmbeddedTonaRackWebHost> {
  JSFunction? _messageListener;
  late String _viewType;
  String? _lastSentPatchJson;
  bool _iframeReady = false;

  @override
  void initState() {
    super.initState();
    _ensureViewRegistered();
    _attachMessageListener();
  }

  void _ensureViewRegistered() {
    final pluginId = widget.pluginId;
    final isDark =
        widget.backgroundColor.computeLuminance() < _kDarkLuminanceThreshold;
    final iframeSrc = resolveTonaRackEmbedUrl(
      pluginId,
      customSrc: widget.customSrc,
      isDark: isDark,
    );
    _viewType = '$_kViewTypePrefix$pluginId';
    if (_registeredTonaRackViewTypes.add(_viewType)) {
      ui_web.platformViewRegistry.registerViewFactory(_viewType, (int _) {
        final iframe = _domCreateElement(_kDomTagIframe.toJS);
        iframe.setProperty(_kDomAttrSrc.toJS, iframeSrc.toJS);
        iframe.setProperty(
          _kDomAttrTitle.toJS,
          '${widget.pluginName} (TonaRack Modular)'.toJS,
        );
        iframe.setProperty(_kDomAttrAllow.toJS, _kIframeAllowPolicy.toJS);
        final style = iframe.getProperty<JSObject>(_kDomAttrStyle.toJS);
        style.setProperty(_kStyleWidth.toJS, _kCssFullExtent.toJS);
        style.setProperty(_kStyleHeight.toJS, _kCssFullExtent.toJS);
        style.setProperty(_kStyleBorder.toJS, _kCssBorderNone.toJS);
        style.setProperty(_kStyleBorderRadius.toJS, _kCssRadiusPx.toJS);
        style.setProperty(_kStyleDisplay.toJS, _kCssDisplayBlock.toJS);
        style.setProperty(
          _kStyleBackgroundColor.toJS,
          _kCssRackBackdropHex.toJS,
        );
        _activeIframeElements[pluginId] = iframe;
        return iframe;
      });
    }
  }

  void _attachMessageListener() {
    final expectedOrigin = _windowOrigin.toDart;
    final listener =
        ((JSObject rawEvent) {
          final originVal = rawEvent.getProperty<JSAny?>(_kDomPropOrigin.toJS);
          if (originVal == null ||
              !originVal.isA<JSString>() ||
              (originVal as JSString).toDart != expectedOrigin) {
            return;
          }
          final dataVal = rawEvent.getProperty<JSAny?>(_kDomPropData.toJS);
          if (dataVal == null || !dataVal.isA<JSString>()) return;
          final rawStr = (dataVal as JSString).toDart;
          Object? decoded;
          try {
            decoded = jsonDecode(rawStr);
          } on FormatException catch (err) {
            debugPrint('[tona_rack_web_iframe] Ignored non-JSON message: $err');
            return;
          }
          if (decoded is! Map<String, Object?>) return;
          if (decoded[StudioEmbeddedPluginKeys.msgFieldChannel] !=
              StudioEmbeddedPluginKeys.embedChannel) {
            return;
          }
          if (decoded[StudioEmbeddedPluginKeys.msgFieldPluginId] !=
              widget.pluginId) {
            return;
          }
          final msgType = decoded[StudioEmbeddedPluginKeys.msgFieldType];
          if (msgType == StudioEmbeddedPluginKeys.msgTypeReady) {
            _iframeReady = true;
            _sendTheme();
            _sendInitialPatchIfPresent();
            _sendTransport();
          } else if (msgType == StudioEmbeddedPluginKeys.msgTypePatchChanged) {
            final patchJson =
                decoded[StudioEmbeddedPluginKeys.msgFieldPatchJson];
            if (patchJson is String && patchJson.isNotEmpty) {
              _lastSentPatchJson = patchJson;
              widget.onPatchChanged?.call(patchJson);
            }
          }
        }).toJS;
    _messageListener = listener;
    _windowAddEventListener(_kDomEventMessage.toJS, listener);
  }

  void _sendInitialPatchIfPresent() {
    final patch = widget.initialPatchJson;
    if (patch == null || patch.isEmpty || patch == _lastSentPatchJson) return;
    _lastSentPatchJson = patch;
    _postEnvelopeToIframe(widget.pluginId, <String, Object>{
      StudioEmbeddedPluginKeys.msgFieldType:
          StudioEmbeddedPluginKeys.msgTypeLoadPatch,
      StudioEmbeddedPluginKeys.msgFieldPatchJson: patch,
    });
  }

  void _sendTheme() {
    postEmbeddedTonaRackThemeImpl(
      widget.pluginId,
      isDark:
          widget.backgroundColor.computeLuminance() < _kDarkLuminanceThreshold,
    );
  }

  void _sendTransport() {
    _postEnvelopeToIframe(widget.pluginId, <String, Object>{
      StudioEmbeddedPluginKeys.msgFieldType:
          StudioEmbeddedPluginKeys.msgTypeTransport,
      StudioEmbeddedPluginKeys.msgFieldPlaying: widget.isPlaying,
      StudioEmbeddedPluginKeys.msgFieldBpm: widget.bpm,
      StudioEmbeddedPluginKeys.msgFieldBeat: widget.beat,
    });
  }

  @override
  void didUpdateWidget(covariant _EmbeddedTonaRackWebHost oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!_iframeReady) return;
    final wasDark =
        oldWidget.backgroundColor.computeLuminance() < _kDarkLuminanceThreshold;
    final isDark =
        widget.backgroundColor.computeLuminance() < _kDarkLuminanceThreshold;
    if (isDark != wasDark) {
      _sendTheme();
    }
    if (widget.initialPatchJson != oldWidget.initialPatchJson) {
      _sendInitialPatchIfPresent();
    }
    if (widget.isPlaying != oldWidget.isPlaying ||
        (widget.bpm - oldWidget.bpm).abs() > 1e-3) {
      _sendTransport();
    }
  }

  @override
  void dispose() {
    final listener = _messageListener;
    if (listener != null) {
      _windowRemoveEventListener(_kDomEventMessage.toJS, listener);
      _messageListener = null;
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return ClipRRect(
      key: Key('$kTonaRackEmbeddedSurfaceKeyPrefix${widget.pluginId}'),
      borderRadius: BorderRadius.circular(kTonaRackEmbeddedSurfaceRadius),
      child: ColoredBox(
        color: widget.backgroundColor,
        child: HtmlElementView(viewType: _viewType),
      ),
    );
  }
}

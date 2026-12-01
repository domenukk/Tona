import 'package:web_socket_channel/web_socket_channel.dart';

/// Opens a platform [WebSocketChannel] for [uri].
WebSocketChannel connectPlatformWebSocketChannel(Uri uri) =>
    WebSocketChannel.connect(uri);

/// Returns `true` when [channel] has already transitioned into a closing or closed state.
bool isWebSocketChannelClosed(WebSocketChannel channel) =>
    channel.closeCode != null;

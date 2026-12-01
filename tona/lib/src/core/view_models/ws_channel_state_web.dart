import 'package:web_socket_channel/html.dart';
import 'package:web_socket_channel/web_socket_channel.dart';

const int _kWebSocketReadyStateClosing = 2;
const int _kWebSocketReadyStateClosed = 3;

/// Opens a browser [HtmlWebSocketChannel] for [uri] so queued outbound frames are only drained
/// after `onOpen` (avoiding `BrowserWebSocket`'s `onClose`-before-`onOpen` send-after-close race)
/// and [isWebSocketChannelClosed] can inspect the live `readyState` synchronously.
WebSocketChannel connectPlatformWebSocketChannel(Uri uri) =>
    HtmlWebSocketChannel.connect(uri);

/// Returns `true` when [channel] has already transitioned into a closing or closed state on Web.
bool isWebSocketChannelClosed(WebSocketChannel channel) {
  if (channel.closeCode != null) return true;
  if (channel is HtmlWebSocketChannel) {
    final state = channel.innerWebSocket.readyState;
    return state == _kWebSocketReadyStateClosing ||
        state == _kWebSocketReadyStateClosed;
  }
  return false;
}

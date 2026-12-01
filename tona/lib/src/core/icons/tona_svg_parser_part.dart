part of 'tona_icons.dart';

/// Blazing fast SVG path parser converting standard SVG `d` path strings
/// into a native Flutter [ui.Path].
class _TonaSvgParser {
  static ui.Path parse(String d) {
    final path = ui.Path();
    int i = 0;

    bool isWhitespace(int c) =>
        c == 0x20 || c == 0x2C || c == 0x09 || c == 0x0A || c == 0x0D;

    bool isCommand(int c) {
      const cmds = 'MmLlHhVvCcSsQqAaZz';
      return cmds.codeUnits.contains(c);
    }

    void skipWhitespace() {
      while (i < d.length && isWhitespace(d.codeUnitAt(i))) {
        i++;
      }
    }

    double? readNumber() {
      skipWhitespace();
      if (i >= d.length) return null;
      final start = i;
      if (d[i] == '+' || d[i] == '-') i++;
      bool hasDigits = false;
      while (i < d.length &&
          d.codeUnitAt(i) >= 0x30 &&
          d.codeUnitAt(i) <= 0x39) {
        i++;
        hasDigits = true;
      }
      if (i < d.length && d[i] == '.') {
        i++;
        while (i < d.length &&
            d.codeUnitAt(i) >= 0x30 &&
            d.codeUnitAt(i) <= 0x39) {
          i++;
          hasDigits = true;
        }
      }
      if (i < d.length && (d[i] == 'e' || d[i] == 'E')) {
        i++;
        if (i < d.length && (d[i] == '+' || d[i] == '-')) i++;
        while (i < d.length &&
            d.codeUnitAt(i) >= 0x30 &&
            d.codeUnitAt(i) <= 0x39) {
          i++;
        }
      }
      if (!hasDigits) {
        i = start;
        return null;
      }
      return double.tryParse(d.substring(start, i));
    }

    bool? readFlag() {
      skipWhitespace();
      if (i >= d.length) return null;
      final c = d[i];
      if (c == '0' || c == '1') {
        i++;
        return c == '1';
      }
      return null;
    }

    double curX = 0.0;
    double curY = 0.0;
    double startX = 0.0;
    double startY = 0.0;
    double lastCpX = 0.0;
    double lastCpY = 0.0;
    String curCmd = '';

    while (i < d.length) {
      skipWhitespace();
      if (i >= d.length) break;
      final code = d.codeUnitAt(i);
      if (isCommand(code)) {
        curCmd = d[i];
        i++;
        if (curCmd == 'Z' || curCmd == 'z') {
          path.close();
          curX = startX;
          curY = startY;
          continue;
        }
      }

      switch (curCmd) {
        case 'M':
          final x = readNumber();
          final y = readNumber();
          if (x == null || y == null) break;
          curX = x;
          curY = y;
          startX = curX;
          startY = curY;
          path.moveTo(curX, curY);
          curCmd = 'L';
        case 'm':
          final x = readNumber();
          final y = readNumber();
          if (x == null || y == null) break;
          curX += x;
          curY += y;
          startX = curX;
          startY = curY;
          path.moveTo(curX, curY);
          curCmd = 'l';
        case 'L':
          final x = readNumber();
          final y = readNumber();
          if (x == null || y == null) break;
          curX = x;
          curY = y;
          path.lineTo(curX, curY);
        case 'l':
          final x = readNumber();
          final y = readNumber();
          if (x == null || y == null) break;
          curX += x;
          curY += y;
          path.lineTo(curX, curY);
        case 'H':
          final x = readNumber();
          if (x == null) break;
          curX = x;
          path.lineTo(curX, curY);
        case 'h':
          final x = readNumber();
          if (x == null) break;
          curX += x;
          path.lineTo(curX, curY);
        case 'V':
          final y = readNumber();
          if (y == null) break;
          curY = y;
          path.lineTo(curX, curY);
        case 'v':
          final y = readNumber();
          if (y == null) break;
          curY += y;
          path.lineTo(curX, curY);
        case 'C':
          final x1 = readNumber();
          final y1 = readNumber();
          final x2 = readNumber();
          final y2 = readNumber();
          final x = readNumber();
          final y = readNumber();
          if (x == null ||
              y == null ||
              x1 == null ||
              y1 == null ||
              x2 == null ||
              y2 == null) {
            break;
          }
          lastCpX = x2;
          lastCpY = y2;
          curX = x;
          curY = y;
          path.cubicTo(x1, y1, x2, y2, curX, curY);
        case 'c':
          final x1 = readNumber();
          final y1 = readNumber();
          final x2 = readNumber();
          final y2 = readNumber();
          final x = readNumber();
          final y = readNumber();
          if (x == null ||
              y == null ||
              x1 == null ||
              y1 == null ||
              x2 == null ||
              y2 == null) {
            break;
          }
          lastCpX = curX + x2;
          lastCpY = curY + y2;
          path.cubicTo(
            curX + x1,
            curY + y1,
            curX + x2,
            curY + y2,
            curX + x,
            curY + y,
          );
          curX += x;
          curY += y;
        case 'S':
          final x2 = readNumber();
          final y2 = readNumber();
          final x = readNumber();
          final y = readNumber();
          if (x == null || y == null || x2 == null || y2 == null) break;
          final x1 = 2.0 * curX - lastCpX;
          final y1 = 2.0 * curY - lastCpY;
          lastCpX = x2;
          lastCpY = y2;
          curX = x;
          curY = y;
          path.cubicTo(x1, y1, x2, y2, curX, curY);
        case 's':
          final x2 = readNumber();
          final y2 = readNumber();
          final x = readNumber();
          final y = readNumber();
          if (x == null || y == null || x2 == null || y2 == null) break;
          final x1 = 2.0 * curX - lastCpX;
          final y1 = 2.0 * curY - lastCpY;
          lastCpX = curX + x2;
          lastCpY = curY + y2;
          path.cubicTo(x1, y1, curX + x2, curY + y2, curX + x, curY + y);
          curX += x;
          curY += y;
        case 'A':
          final rx = readNumber();
          final ry = readNumber();
          final rot = readNumber();
          final largeArc = readFlag();
          final sweep = readFlag();
          final x = readNumber();
          final y = readNumber();
          if (rx == null ||
              ry == null ||
              rot == null ||
              largeArc == null ||
              sweep == null ||
              x == null ||
              y == null) {
            break;
          }
          _drawArc(
            path,
            curX,
            curY,
            x,
            y,
            rx.abs(),
            ry.abs(),
            rot * math.pi / 180.0,
            largeArc,
            sweep,
          );
          curX = x;
          curY = y;
        case 'a':
          final rx = readNumber();
          final ry = readNumber();
          final rot = readNumber();
          final largeArc = readFlag();
          final sweep = readFlag();
          final x = readNumber();
          final y = readNumber();
          if (rx == null ||
              ry == null ||
              rot == null ||
              largeArc == null ||
              sweep == null ||
              x == null ||
              y == null) {
            break;
          }
          final targetX = curX + x;
          final targetY = curY + y;
          _drawArc(
            path,
            curX,
            curY,
            targetX,
            targetY,
            rx.abs(),
            ry.abs(),
            rot * math.pi / 180.0,
            largeArc,
            sweep,
          );
          curX = targetX;
          curY = targetY;
        default:
          i++;
      }
    }
    return path;
  }

  static void _drawArc(
    ui.Path path,
    double x0,
    double y0,
    double x1,
    double y1,
    double rx,
    double ry,
    double rot,
    bool largeArc,
    bool sweep,
  ) {
    if (x0 == x1 && y0 == y1) return;
    if (rx == 0.0 || ry == 0.0) {
      path.lineTo(x1, y1);
      return;
    }

    path.arcToPoint(
      Offset(x1, y1),
      radius: Radius.elliptical(rx, ry),
      rotation: rot,
      largeArc: largeArc,
      clockwise: sweep,
    );
  }
}

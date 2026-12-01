/// Result of executing a live console command.
class LiveExecutionResult {
  const LiveExecutionResult({
    required this.success,
    required this.feedback,
    required this.commandType,
  });

  final bool success;
  final String feedback;
  final String commandType;

  @override
  String toString() => '[$commandType] $feedback';
}

/// Tokenizer for live console commands that respects double quotes (`SPEC.md` §16.2).
List<String> tokenizeLiveCommand(String input) {
  final tokens = <String>[];
  final trimmed = input.trim();
  if (trimmed.isEmpty) return tokens;

  final chars = trimmed.split('');
  var i = 0;
  while (i < chars.length) {
    // Skip whitespace
    if (chars[i].trim().isEmpty) {
      i++;
      continue;
    }

    // Quoted string (e.g. "Last chorus")
    if (chars[i] == '"') {
      i++; // consume opening quote
      final buffer = StringBuffer();
      while (i < chars.length) {
        if (chars[i] == '"') {
          i++; // consume closing quote
          break;
        }
        buffer.write(chars[i]);
        i++;
      }
      tokens.add('"${buffer.toString()}"');
      continue;
    }

    // Regular token
    final buffer = StringBuffer();
    while (i < chars.length && chars[i].trim().isNotEmpty && chars[i] != '"') {
      buffer.write(chars[i]);
      i++;
    }
    if (buffer.isNotEmpty) {
      tokens.add(buffer.toString());
    }
  }

  return tokens;
}

/// Maps the raw `AnyhowException(...)` strings the SDK surfaces into
/// short, user-friendly messages. Falls back to a single-line summary
/// of the exception when no pattern matches.
///
/// Stack backtraces and Rust source paths never reach the UI through
/// this helper — they're cut at the first newline so the wallet
/// shows one actionable sentence, not a wall of text.
String friendlyError(Object error) {
  final raw = error.toString();
  final text = _stripWrapper(raw);
  final lower = text.toLowerCase();

  if (lower.contains('decryption failed') ||
      lower.contains('wrong password')) {
    return 'Wrong password.';
  }
  if (lower.contains('keystore') && lower.contains('not found')) {
    return 'Keystore file not found.';
  }
  if (lower.contains('keystore') && lower.contains('already exists')) {
    return 'A keystore with this name already exists.';
  }
  if (lower.contains('built-in preset')) {
    return 'That name belongs to a built-in network preset. Pick another.';
  }
  if (lower.contains('connection refused') ||
      lower.contains('os error 111')) {
    return 'Cannot reach the node. Is the harness or the network up?';
  }
  if (lower.contains('connection reset') ||
      lower.contains('connection closed')) {
    return 'Connection dropped. Check your network and retry.';
  }
  if (lower.contains('timed out') || lower.contains('timeout')) {
    return 'Request timed out. The endpoint is slow or unreachable.';
  }
  if (lower.contains('failed to lookup address') ||
      lower.contains('dns')) {
    return 'Cannot resolve the endpoint URL. Check the address.';
  }
  if (lower.contains('certificate') || lower.contains('tls')) {
    return 'TLS certificate error. The endpoint may be misconfigured.';
  }
  if (lower.contains('graphql error')) {
    // Surface the indexer's own message but keep it short.
    final after = text.indexOf('GraphQL error');
    if (after >= 0) {
      final tail = text.substring(after).split('\n').first;
      return tail.length > 200 ? '${tail.substring(0, 197)}…' : tail;
    }
  }
  if (lower.contains('parsing recipient bech32') ||
      lower.contains('invalid checksum')) {
    return 'Recipient address is invalid.';
  }
  if (lower.contains('insufficient funds') ||
      lower.contains('could not balance')) {
    return 'Insufficient funds for this transfer.';
  }
  if (lower.contains('mnemonic')) {
    return 'Seed phrase is invalid (BIP39 wordlist or checksum).';
  }
  if (lower.contains('bip39 word count')) {
    return 'Invalid mnemonic word count. Use 12, 15, 18, 21, or 24 words.';
  }
  if (lower.contains('wallet is offline')) {
    return 'Wallet is offline — connect to a network first.';
  }

  // Fallback: take the first line of the message, cap at 200 chars.
  final firstLine = text.split('\n').first.trim();
  if (firstLine.isEmpty) {
    return 'Something went wrong. Try again.';
  }
  return firstLine.length > 200
      ? '${firstLine.substring(0, 197)}…'
      : firstLine;
}

String _stripWrapper(String s) {
  // frb wraps every Rust error in `AnyhowException(<message>)`. Peel
  // the wrapper so the underlying message is what we match on.
  if (s.startsWith('AnyhowException(') && s.endsWith(')')) {
    return s.substring('AnyhowException('.length, s.length - 1);
  }
  return s;
}

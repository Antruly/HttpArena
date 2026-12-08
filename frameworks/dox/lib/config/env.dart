import 'dart:io';

/// The environment keys the HttpArena runner sets.
class Env {
  const Env(this._values);

  final Map<String, String> _values;

  String get databaseUrl => _values['DATABASE_URL'] ?? '';

  /// The certificate chain and its key (PEM) that the runner mounts.
  String get tlsCert => _values['TLS_CERT'] ?? '/certs/server.crt';
  String get tlsKey => _values['TLS_KEY'] ?? '/certs/server.key';

  /// The pool size for the whole app.
  int get databaseMaxConn =>
      int.tryParse(_values['DATABASE_MAX_CONN'] ?? '') ?? 256;
}

Env env = Env(Platform.environment);

class HttpPorts {
  static const int http1 = 8080;
  static const int h2c = 8082;

  /// HTTPS with HTTP/1.1 only.
  static const int tlsHttp1 = 8081;

  /// HTTPS with HTTP/2 (and HTTP/1.1).
  static const int tlsHttp2 = 8443;
}

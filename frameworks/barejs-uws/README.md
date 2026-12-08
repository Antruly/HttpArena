# barejs-uws

[BareJS](https://github.com/xarhang/bareJS) running on Node.js via its built-in `uWebSockets.js` driver (`engine: "uws"`), with one cluster worker per available CPU core.

- **HTTP/1.1 + WebSocket**: `:8080` via `app.listen(8080, "0.0.0.0", true, { engine: "uws" })`
- **HTTP/1.1 over TLS**: `:8081` via `uWebSockets.js` `SSLApp` when `/certs/server.crt` and `/certs/server.key` are mounted
- **Compression & Static**: built-in BareJS `compress()` middleware and `staticFile()` handler
- **Database**: `pg` connection pool sized per worker from `DATABASE_MAX_CONN`

# naati

[naati](https://github.com/malotho/naati) is a high-performance, drop-in replacement for NGINX written in [Goose](https://github.com/aardappel/goose), compiled with `-O3 -march=native` and ThinLTO.

## Stack

- **Language:** Goose
- **Engine:** naati `v0.1.0`
- **I/O:** Native Linux 6.0+ `io_uring` (provided buffer rings, sparse fixed files, hardlinked corked `SEND+CLOSE`) with automatic `epoll` fallback
- **TLS / QUIC:** Pure-Goose TLS 1.3 record framing over `libcrypto` AEAD (OpenSSL 3.x handshake) and pure-Goose QUIC v1 / HTTP/3 with automatic Linux `UDP_SEGMENT` (UDP GSO)
- **Build:** Debian Trixie, compiles pinned `naati v0.1.0` + Goose HttpArena handler module (`harena.goose`) with Clang + ThinLTO

## Listeners

| Port | Protocols | Profiles |
|------|-----------|----------|
| `8080` | HTTP/1.1 | `baseline`, `pipelined`, `limited-conn`, `json-comp` |
| `8081` | HTTP/1.1 + TLS 1.3 | `json-tls`, `static-tls`, `8gbit` |
| `8082` | HTTP/2 cleartext (`h2c`) | `baseline-h2c`, `json-h2c` |
| `8443` | HTTP/2 (TCP) + HTTP/3 (QUIC/UDP) | `baseline-h2`, `static-h2`, `baseline-h3`, `static-h3` |

## Endpoints

| Endpoint | Method | Handler |
|----------|--------|---------|
| `/pipeline` | `GET` | Native `naati` `return 200 "ok"` fast path |
| `/static/{filename}` | `GET` | Native `naati` static file handler + `brotli_static on` |
| `/baseline11` | `GET`, `POST` | Compiled-in Goose `httparena` module (sums query params + request body) |
| `/baseline2` | `GET` | Compiled-in Goose `httparena` module (sums query params over H2/h2c/H3) |
| `/json/{count}?m={multiplier}` | `GET` | Compiled-in Goose `httparena` module (uses Goose `stdlib/json.goose` `json::reader` at startup and `json::format_*` per request; on-the-fly `gzip` via `naati`) |
| `/echo` | `POST` | Compiled-in Goose `httparena` module (echoes request body verbatim) |

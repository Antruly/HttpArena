# Bootgly

A dependency-free PHP 8.4+ framework with its own non-blocking HTTP server (HTTP Server CLI),
router, middlewares and async PostgreSQL driver — all in pure PHP, no extensions required.

https://github.com/bootgly/bootgly
https://bootgly.com

## Stack

- **Language:** PHP 8.4
- **Engine:** Bootgly HTTP Server CLI (one worker per core)
- **Image:** the official `bootgly/bootgly.kit` image, with this entry's project baked into `projects/`

## Endpoints

| Endpoint | Method | Description |
|----------|--------|-------------|
| `/pipeline` | GET | Returns `ok` (plain text) |
| `/baseline11` | GET | Sums the query parameter values |
| `/baseline11` | POST | Sums the query parameters + the request body (Content-Length or chunked) |
| `/json/{count}?m=N` | GET | First `count` dataset items with `total = price × quantity × m`; gzip through the `Compression` middleware when asked |
| `/async-db?min=X&max=Y&limit=N` | GET | Price-range query on PostgreSQL through the async `Database` response resource |
| `/echo` | POST | Returns the request body verbatim (`application/octet-stream`) |

The project lives in `projects/HttpArena/`: `HttpArena.Project.php` boots the server,
`router/HttpArena.SAPI.php` holds the routes (the same router serves :8080 and the HTTPS
instance on :8081, which the plain one launches as a daemon when `/certs` is mounted) and `configs/database/` maps `DATABASE_URL` and
`DATABASE_MAX_CONN` (split across the workers' pools).

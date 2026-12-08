mod fortunes;
mod grpc;
mod h3_server;
mod ktls;
mod park;
mod static_files;
mod timer;
mod ws;

use std::{
    cell::RefCell,
    convert::Infallible,
    env,
    fs::File,
    future::poll_fn,
    io::{self, BufReader},
    net::SocketAddr,
    pin::Pin,
    sync::{Arc, LazyLock},
    task::{Context, Poll, ready},
    time::Duration,
};

use arrayvec::ArrayVec;
use axum::{
    Router,
    body::{Body, Bytes},
    extract::{Path, Query, Request},
    http::{
        HeaderMap, HeaderValue, StatusCode, Uri,
        header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_TYPE},
    },
    response::{IntoResponse, Response},
    routing::{get, post},
};
use deadpool_postgres::{
    Manager, Pool,
    tokio_postgres::{Config, NoTls},
};
use http_body::{Body as HttpBody, Frame, SizeHint};
use http_body_util::BodyExt as _;
use hyper::server::conn::{http1, http2};
use hyper_util::{
    rt::{TokioExecutor, TokioIo},
    service::TowerToHyperService,
};
use libdeflater::{CompressionLvl, Compressor};
use proa::{WebContext, WebRenderSync};
use rustls::ServerConfig;
use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::{
    io::{AsyncRead, ReadBuf},
    net::{TcpListener, TcpStream},
};
use tokio_rustls::TlsAcceptor;

use crate::fortunes::{Fortune, Fortunes};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

const FORTUNE_COUNT: usize = 201;
const ADDITIONAL_FORTUNE: &str = "Additional fortune added at request time.";
const MAX_ECHO_BODY: usize = 25 * 1024 * 1024;
const DATASET_STACK_CAP: usize = 50;
const ASYNC_DB_SQL: &str = "SELECT id, name, category, price, quantity, active, tags, rating_score, \
                            rating_count FROM items WHERE price BETWEEN $1 AND $2 LIMIT $3";

const TEXT_PLAIN: HeaderValue = HeaderValue::from_static("text/plain");
const TEXT_HTML: HeaderValue = HeaderValue::from_static("text/html; charset=utf-8");
const APP_JSON: HeaderValue = HeaderValue::from_static("application/json");
const APP_OCTET: HeaderValue = HeaderValue::from_static("application/octet-stream");
const ENC_GZIP: HeaderValue = HeaderValue::from_static("gzip");

static DATASET: LazyLock<Vec<DatasetItem>> = LazyLock::new(|| {
    let path = env::var("DATASET_PATH").unwrap_or_else(|_| "/data/dataset.json".to_string());
    std::fs::read_to_string(path)
        .ok()
        .and_then(|data| serde_json::from_str(&data).ok())
        .unwrap_or_default()
});

struct CompressScratch {
    json_buf: Vec<u8>,
    gz_buf: Vec<u8>,
    compressor: Compressor,
}

impl CompressScratch {
    fn new() -> Self {
        Self {
            json_buf: Vec::with_capacity(16 * 1024),
            gz_buf: vec![0u8; 16 * 1024],
            compressor: Compressor::new(
                CompressionLvl::new(1).expect("level 1 is a valid libdeflate level"),
            ),
        }
    }
}

thread_local! {
    static PG_POOL: RefCell<Option<Pool>> = const { RefCell::new(None) };
    static COMP_SCRATCH: RefCell<CompressScratch> = RefCell::new(CompressScratch::new());
}

#[derive(Deserialize)]
struct BaselineQuery {
    a: i64,
    b: i64,
}

#[derive(Deserialize)]
struct JsonQuery {
    m: Option<i64>,
}

#[derive(Deserialize)]
struct PriceQuery {
    min: Option<i32>,
    max: Option<i32>,
    limit: Option<i32>,
}

#[derive(Deserialize)]
struct Rating {
    score: i64,
    count: i64,
}

#[derive(Deserialize)]
struct DatasetItem {
    id: i64,
    name: String,
    category: String,
    price: i64,
    quantity: i64,
    active: bool,
    tags: Vec<String>,
    rating: Rating,
}

// The dataset responses (JSON TLS, JSON compressed, JSON over h2c) are written by
// simd-json-derive, whose generated code emits the keys as literals: about twice
// as fast as going through serde for this shape, byte for byte the same output.
#[derive(simd_json_derive::Serialize)]
struct RatingOut {
    score: i64,
    count: i64,
}

#[derive(simd_json_derive::Serialize)]
struct ProcessedItem<'a> {
    id: i64,
    name: &'a str,
    category: &'a str,
    price: i64,
    quantity: i64,
    active: bool,
    tags: &'a [String],
    rating: RatingOut,
    total: i64,
}

#[derive(simd_json_derive::Serialize)]
struct JsonResponse<'a> {
    items: &'a [ProcessedItem<'a>],
    count: usize,
}

#[derive(Serialize)]
struct DbRating {
    score: i32,
    count: i32,
}

#[derive(Serialize)]
struct DbItem<'a> {
    id: i32,
    name: &'a str,
    category: &'a str,
    price: i32,
    quantity: i32,
    active: bool,
    tags: serde_json::Value,
    rating: DbRating,
}

#[derive(Serialize)]
struct DbList<'a> {
    items: Vec<DbItem<'a>>,
    count: usize,
}

#[allow(clippy::large_enum_variant)]
enum SmallChunks {
    Inline(ArrayVec<Bytes, 8>),
    Heap(Vec<Bytes>),
}

impl SmallChunks {
    fn new() -> Self {
        Self::Inline(ArrayVec::new())
    }

    fn push(&mut self, chunk: Bytes) {
        match self {
            Self::Inline(inline) => {
                if let Err(err) = inline.try_push(chunk) {
                    let mut heap = Vec::with_capacity(16);
                    heap.extend(inline.drain(..));
                    heap.push(err.element());
                    *self = Self::Heap(heap);
                }
            }
            Self::Heap(heap) => heap.push(chunk),
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Inline(v) => v.len(),
            Self::Heap(v) => v.len(),
        }
    }

    fn take_at(&mut self, idx: usize) -> Option<Bytes> {
        match self {
            Self::Inline(v) => v.get_mut(idx).map(std::mem::take),
            Self::Heap(v) => v.get_mut(idx).map(std::mem::take),
        }
    }
}

struct EchoBody {
    chunks: SmallChunks,
    idx: usize,
    remaining: usize,
}

impl HttpBody for EchoBody {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let idx = self.idx;
        if let Some(chunk) = self.chunks.take_at(idx) {
            self.idx += 1;
            self.remaining -= chunk.len();
            Poll::Ready(Some(Ok(Frame::data(chunk))))
        } else {
            Poll::Ready(None)
        }
    }

    fn is_end_stream(&self) -> bool {
        self.idx >= self.chunks.len()
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.remaining as u64)
    }
}

const H2_PREFACE: &[u8; 4] = b"PRI ";

struct TlsBundle {
    h1: Arc<ServerConfig>,
    h2: Arc<ServerConfig>,
    h3: Option<quinn::ServerConfig>,
}

fn build_tls_config(
    certs: Vec<rustls::pki_types::CertificateDer<'static>>,
    key: rustls::pki_types::PrivateKeyDer<'static>,
    alpn: &[&[u8]],
) -> Option<ServerConfig> {
    // Prefer TLS_AES_128_GCM_SHA256 over AES-256-GCM for faster bulk AES-NI throughput
    // while enforcing TLS 1.3 AEAD-only posture.
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.cipher_suites = vec![
        rustls::crypto::aws_lc_rs::cipher_suite::TLS13_AES_128_GCM_SHA256,
        rustls::crypto::aws_lc_rs::cipher_suite::TLS13_AES_256_GCM_SHA384,
        rustls::crypto::aws_lc_rs::cipher_suite::TLS13_CHACHA20_POLY1305_SHA256,
    ];
    let mut config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .ok()?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .ok()?;
    config.ignore_client_order = true;
    config.send_half_rtt_data = true;
    config.send_tls13_tickets = 0;
    config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    Some(config)
}

fn load_tls_bundle() -> Option<TlsBundle> {
    let cert_path = env::var("TLS_CERT").unwrap_or_else(|_| "/certs/server.crt".to_string());
    let key_path = env::var("TLS_KEY").unwrap_or_else(|_| "/certs/server.key".to_string());
    let cert_file = File::open(cert_path).ok()?;
    let key_file = File::open(key_path).ok()?;
    let certs: Vec<_> = rustls_pemfile::certs(&mut BufReader::new(cert_file))
        .collect::<Result<_, _>>()
        .ok()?;
    let key = rustls_pemfile::private_key(&mut BufReader::new(key_file)).ok()??;

    let mut h1 = build_tls_config(certs.clone(), key.clone_key(), &[b"http/1.1"])?;
    // Lets the HTTP/1.1 port hand a session to kernel TLS after the handshake.
    h1.enable_secret_extraction = true;
    let h1 = Arc::new(h1);
    let h2 = Arc::new(build_tls_config(certs.clone(), key.clone_key(), &[b"h2"])?);
    let h3_tls = Arc::new(build_tls_config(certs, key, &[b"h3"])?);
    let h3 = h3_server::build_quinn_config(h3_tls);
    Some(TlsBundle { h1, h2, h3 })
}

fn reuseport_listener(addr: SocketAddr) -> io::Result<std::net::TcpListener> {
    let sock = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    sock.set_reuse_address(true)?;
    // Accepted sockets inherit TCP_NODELAY from the listener on Linux, which saves
    // a setsockopt on every connection.
    sock.set_tcp_nodelay(true)?;
    #[cfg(unix)]
    sock.set_reuse_port(true)?;
    sock.set_nonblocking(true)?;
    sock.bind(&addr.into())?;
    sock.listen(65535)?;
    Ok(sock.into())
}

fn build_h2() -> http2::Builder<TokioExecutor> {
    let mut h2 = http2::Builder::new(TokioExecutor::new());
    h2.max_concurrent_streams(256)
        .initial_stream_window_size(1024 * 1024)
        .initial_connection_window_size(4 * 1024 * 1024)
        .max_frame_size(65535)
        .adaptive_window(false);
    h2
}

/// HTTP/1.1 settings shared by every connection of a worker. `pipeline_flush`
/// stays off: a parked connection must have flushed everything it buffered.
fn build_h1() -> &'static http1::Builder {
    let mut h1 = http1::Builder::new();
    h1.keep_alive(true).pipeline_flush(false).writev(false);
    Box::leak(Box::new(h1))
}

thread_local! {
    static FIRST_READ: RefCell<Box<[u8]>> = RefCell::new(vec![0u8; 8 * 1024].into_boxed_slice());
}

/// Reads what the client sent first, enough to tell an HTTP/2 prior-knowledge
/// preface from an HTTP/1.1 request. The bytes are replayed into whichever
/// protocol serves the connection, so this read replaces hyper's own first read
/// rather than adding a peek in front of it.
async fn read_first(stream: &mut TcpStream) -> io::Result<Bytes> {
    let mut seen = Vec::new();
    loop {
        let chunk = poll_fn(|cx| {
            FIRST_READ.with_borrow_mut(|scratch| {
                let mut buf = ReadBuf::new(scratch);
                ready!(Pin::new(&mut *stream).poll_read(cx, &mut buf))?;
                Poll::Ready(Ok::<_, io::Error>(Bytes::copy_from_slice(buf.filled())))
            })
        })
        .await?;
        if chunk.is_empty() {
            return Ok(Bytes::from(seen));
        }
        if seen.is_empty() && (chunk.len() >= H2_PREFACE.len() || !H2_PREFACE.starts_with(&chunk)) {
            return Ok(chunk);
        }
        seen.extend_from_slice(&chunk);
        if seen.len() >= H2_PREFACE.len() || !H2_PREFACE.starts_with(&seen) {
            return Ok(Bytes::from(seen));
        }
    }
}

/// HTTP/1.1 over TLS 1.3. A worker already holding more than 1,024 connections
/// (`park::crowded`) hands each new session to kernel TLS after the handshake, which
/// leaves no rustls state or buffers behind it (about 10 KiB a connection). Below
/// that, sessions stay in rustls: on CPUs without VAES, aws-lc's AES-GCM in user
/// space is cheaper per request than the kernel's.
fn serve_tls_h1(listener: TcpListener, config: Arc<ServerConfig>, kernel_tls: bool, app: Router) {
    tokio::spawn(async move {
        let h1 = build_h1();
        let acceptor = TlsAcceptor::from(Arc::clone(&config));
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            let app = app.clone();
            if kernel_tls && park::crowded() {
                let config = Arc::clone(&config);
                tokio::spawn(async move {
                    let Ok(stream) = Box::pin(ktls::accept(stream, &config)).await else {
                        return;
                    };
                    park::serve(stream, Bytes::new(), h1, app).await;
                });
            } else {
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let Ok(stream) = Box::pin(acceptor.accept(stream)).await else {
                        return;
                    };
                    park::serve(stream, Bytes::new(), h1, app).await;
                });
            }
        }
    });
}

fn serve_h2c(listener: TcpListener, app: Router) {
    tokio::spawn(async move {
        let h2 = build_h2();
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            let service = TowerToHyperService::new(app.clone());
            tokio::spawn(h2.serve_connection(TokioIo::new(stream), service));
        }
    });
}

fn serve_tls_h2(listener: TcpListener, acceptor: TlsAcceptor, app: Router) {
    tokio::spawn(async move {
        let h2 = build_h2();
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            let acceptor = acceptor.clone();
            let service = TowerToHyperService::new(app.clone());
            let h2 = h2.clone();
            tokio::spawn(async move {
                let Ok(tls_stream) = acceptor.accept(stream).await else {
                    return;
                };
                let _ = h2.serve_connection(TokioIo::new(tls_stream), service).await;
            });
        }
    });
}

async fn serve_port_8080(
    listener: TcpListener,
    h1_app: Router,
    grpc_app: Router,
) -> io::Result<()> {
    let h1 = build_h1();
    let h2 = build_h2();
    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            continue;
        };
        let h2 = h2.clone();
        let h1_app = h1_app.clone();
        let grpc_app = grpc_app.clone();
        tokio::spawn(async move {
            let Ok(first) = read_first(&mut stream).await else {
                return;
            };
            if first.is_empty() {
                return;
            }
            if first.starts_with(H2_PREFACE) {
                let io = TokioIo::new(park::replaying(stream, first));
                let service = TowerToHyperService::new(grpc_app);
                let _ = Box::pin(h2.serve_connection(io, service)).await;
                return;
            }
            park::serve(stream, first, h1, h1_app).await;
        });
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get());
    let (db_config, per_worker) = match env::var("DATABASE_URL") {
        Ok(url) => {
            let max_connections: usize = match env::var("DATABASE_MAX_CONN") {
                Ok(limit) => limit.parse()?,
                Err(env::VarError::NotPresent) => 256,
                Err(error) => return Err(error.into()),
            };
            (Some(url.parse::<Config>()?), (max_connections / workers).max(1))
        }
        Err(env::VarError::NotPresent) => (None, 0),
        Err(error) => return Err(error.into()),
    };

    LazyLock::force(&DATASET);
    let tls_bundle = load_tls_bundle();
    let kernel_tls = tls_bundle.is_some() && ktls::supported();
    if !kernel_tls {
        eprintln!("kernel TLS unavailable: every HTTP/1.1 TLS session stays in rustls");
    }
    let http_addr: SocketAddr = "0.0.0.0:8080".parse()?;
    let tls_h1_addr: SocketAddr = "0.0.0.0:8081".parse()?;
    let h2c_addr: SocketAddr = "0.0.0.0:8082".parse()?;
    let h2_h3_addr: SocketAddr = "0.0.0.0:8443".parse()?;

    let mut handles = Vec::with_capacity(workers);
    for _ in 0..workers {
        let db_config = db_config.clone();
        let tls_h1_cfg = tls_bundle.as_ref().map(|b| b.h1.clone());
        let tls_h2_cfg = tls_bundle.as_ref().map(|b| b.h2.clone());
        let quinn_cfg = tls_bundle.as_ref().and_then(|b| b.h3.clone());

        let std_http = reuseport_listener(http_addr)?;
        let std_h2c = reuseport_listener(h2c_addr)?;
        let std_tls_h1 = tls_h1_cfg
            .as_ref()
            .map(|_| reuseport_listener(tls_h1_addr))
            .transpose()?;
        let std_tls_h2 = tls_h2_cfg
            .as_ref()
            .map(|_| reuseport_listener(h2_h3_addr))
            .transpose()?;
        let std_h3_udp = quinn_cfg
            .as_ref()
            .map(|_| h3_server::reuseport_udp(h2_h3_addr))
            .transpose()?;

        handles.push(std::thread::spawn(move || -> io::Result<()> {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            rt.block_on(async move {
                timer::start()?;
                if let Some(config) = db_config {
                    let pool = Pool::builder(Manager::new(config, NoTls))
                        .max_size(per_worker)
                        .build()
                        .expect("failed to build deadpool-postgres pool");
                    PG_POOL.with(|slot| *slot.borrow_mut() = Some(pool));
                }

                // Port 8081: HTTP/1.1 + TLS 1.3 (json-tls, 8gbit, connections-1m-tls)
                if let (Some(tls_cfg), Some(std_tls)) = (tls_h1_cfg, std_tls_h1) {
                    let tls_app = Router::new()
                        .route("/baseline11", get(baseline_get).post(baseline_post))
                        .route("/json/{count}", get(json_items_plain))
                        .route("/echo", post(echo_body));
                    serve_tls_h1(
                        TcpListener::from_std(std_tls)?,
                        tls_cfg,
                        kernel_tls,
                        tls_app,
                    );
                }

                // Port 8082: cleartext HTTP/2 prior-knowledge (baseline-h2c, json-h2c)
                let h2c_app = Router::new()
                    .route("/baseline2", get(baseline_get))
                    .route("/json/{count}", get(json_items_plain));
                serve_h2c(TcpListener::from_std(std_h2c)?, h2c_app);

                // Port 8443 TCP: HTTP/2 + TLS 1.3 (baseline-h2, static-h2, unary-grpc-tls)
                if let (Some(tls_cfg), Some(std_tls)) = (tls_h2_cfg, std_tls_h2) {
                    let h2_app = Router::new()
                        .route("/baseline2", get(baseline_get))
                        .route("/static/{*path}", get(static_files::static_handler))
                        .route("/benchmark.BenchmarkService/GetSum", post(grpc::get_sum));
                    serve_tls_h2(
                        TcpListener::from_std(std_tls)?,
                        TlsAcceptor::from(tls_cfg),
                        h2_app,
                    );
                }

                // Port 8443 UDP: HTTP/3 + QUIC (baseline-h3, static-h3)
                if let (Some(q_cfg), Some(std_udp)) = (quinn_cfg, std_h3_udp) {
                    h3_server::spawn_h3_worker(std_udp, q_cfg)?;
                }

                // Port 8080: HTTP/1.1 + WebSocket (/ws) + cleartext gRPC (h2c)
                let h1_app = Router::new()
                    .route("/baseline11", get(baseline_get).post(baseline_post))
                    .route("/pipeline", get(pipeline))
                    .route("/delay/{ms}", get(delay))
                    .route("/json/{count}", get(json_items_comp))
                    .route("/echo", post(echo_body))
                    .route("/async-db", get(async_db))
                    .route("/fortunes", get(fortunes))
                    .route("/ws", get(ws::ws_handler));

                let grpc_app = Router::new()
                    .route("/benchmark.BenchmarkService/GetSum", post(grpc::get_sum));

                serve_port_8080(TcpListener::from_std(std_http)?, h1_app, grpc_app).await
            })
        }));
    }

    for handle in handles {
        handle.join().expect("worker thread panicked")?;
    }
    Ok(())
}

fn parse_baseline_query(uri: &Uri) -> Result<BaselineQuery, StatusCode> {
    let query = uri.query().ok_or(StatusCode::BAD_REQUEST)?;
    if !query.as_bytes().iter().any(|&b| b == b'%' || b == b'+') {
        let mut a = None;
        let mut b = None;
        for part in query.split('&') {
            if let Some(val) = part.strip_prefix("a=") {
                a = Some(val.parse::<i64>().map_err(|_| StatusCode::BAD_REQUEST)?);
            } else if let Some(val) = part.strip_prefix("b=") {
                b = Some(val.parse::<i64>().map_err(|_| StatusCode::BAD_REQUEST)?);
            }
        }
        return match (a, b) {
            (Some(a), Some(b)) => Ok(BaselineQuery { a, b }),
            _ => Err(StatusCode::BAD_REQUEST),
        };
    }
    Query::<BaselineQuery>::try_from_uri(uri)
        .map(|Query(q)| q)
        .map_err(|_| StatusCode::BAD_REQUEST)
}

fn parse_multiplier(uri: &Uri) -> i64 {
    let Some(query) = uri.query() else {
        return 1;
    };
    if !query.as_bytes().iter().any(|&b| b == b'%' || b == b'+') {
        for part in query.split('&') {
            if let Some(val) = part.strip_prefix("m=") {
                return val.parse::<i64>().unwrap_or(1);
            }
        }
        return 1;
    }
    Query::<JsonQuery>::try_from_uri(uri)
        .ok()
        .and_then(|Query(q)| q.m)
        .unwrap_or(1)
}

async fn pipeline() -> impl IntoResponse {
    ([(CONTENT_TYPE, TEXT_PLAIN)], Bytes::from_static(b"ok"))
}

pub(crate) fn baseline_get_bytes(uri: &Uri) -> Result<Bytes, StatusCode> {
    let query = parse_baseline_query(uri)?;
    let sum = query.a.checked_add(query.b).ok_or(StatusCode::BAD_REQUEST)?;
    let mut buffer = itoa::Buffer::new();
    Ok(Bytes::copy_from_slice(buffer.format(sum).as_bytes()))
}

async fn baseline_get(uri: Uri) -> Result<impl IntoResponse, StatusCode> {
    let query = parse_baseline_query(&uri)?;
    baseline_response(query, 0)
}

async fn baseline_post(uri: Uri, body: Bytes) -> Result<impl IntoResponse, StatusCode> {
    let query = parse_baseline_query(&uri)?;
    let body_value = std::str::from_utf8(&body)
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .ok_or(StatusCode::BAD_REQUEST)?;
    baseline_response(query, body_value)
}

fn baseline_response(
    query: BaselineQuery,
    body_value: i64,
) -> Result<impl IntoResponse, StatusCode> {
    let sum = query
        .a
        .checked_add(query.b)
        .and_then(|sum| sum.checked_add(body_value))
        .ok_or(StatusCode::BAD_REQUEST)?;
    Ok(text_number(sum))
}

fn text_number(value: impl itoa::Integer) -> impl IntoResponse {
    let mut buffer = itoa::Buffer::new();
    (
        [(CONTENT_TYPE, TEXT_PLAIN)],
        Bytes::copy_from_slice(buffer.format(value).as_bytes()),
    )
}

async fn delay(Path(milliseconds): Path<u64>) -> impl IntoResponse {
    if milliseconds != 0 {
        timer::delay(Duration::from_millis(milliseconds)).await;
    }
    text_number(milliseconds)
}

async fn echo_body(req: Request) -> Result<Response, StatusCode> {
    let mut body = req.into_body();
    let mut chunks = SmallChunks::new();
    let mut total = 0usize;

    while let Some(frame_res) = body.frame().await {
        let frame = frame_res.map_err(|_| StatusCode::BAD_REQUEST)?;
        if let Ok(data) = frame.into_data()
            && !data.is_empty()
        {
            total = total
                .checked_add(data.len())
                .ok_or(StatusCode::PAYLOAD_TOO_LARGE)?;
            if total > MAX_ECHO_BODY {
                return Err(StatusCode::PAYLOAD_TOO_LARGE);
            }
            chunks.push(data);
        }
    }

    match chunks.len() {
        0 => Ok(([(CONTENT_TYPE, APP_OCTET)], Bytes::new()).into_response()),
        1 => {
            let single = chunks.take_at(0).unwrap_or_default();
            Ok(([(CONTENT_TYPE, APP_OCTET)], single).into_response())
        }
        _ => Ok((
            [(CONTENT_TYPE, APP_OCTET)],
            Body::new(EchoBody {
                chunks,
                idx: 0,
                remaining: total,
            }),
        )
            .into_response()),
    }
}

fn write_dataset_json(out: &mut Vec<u8>, count: usize, multiplier: i64) -> Result<(), StatusCode> {
    let dataset = DATASET.as_slice();
    let count = count.min(dataset.len());
    if count <= DATASET_STACK_CAP {
        let mut items = ArrayVec::<ProcessedItem<'static>, DATASET_STACK_CAP>::new();
        for item in &dataset[..count] {
            items.push(ProcessedItem {
                id: item.id,
                name: &item.name,
                category: &item.category,
                price: item.price,
                quantity: item.quantity,
                active: item.active,
                tags: &item.tags,
                rating: RatingOut {
                    score: item.rating.score,
                    count: item.rating.count,
                },
                total: item.price * item.quantity * multiplier,
            });
        }
        simd_json_derive::Serialize::json_write(
            &JsonResponse {
                items: &items,
                count,
            },
            out,
        )
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    } else {
        let items: Vec<_> = dataset[..count]
            .iter()
            .map(|item| ProcessedItem {
                id: item.id,
                name: &item.name,
                category: &item.category,
                price: item.price,
                quantity: item.quantity,
                active: item.active,
                tags: &item.tags,
                rating: RatingOut {
                    score: item.rating.score,
                    count: item.rating.count,
                },
                total: item.price * item.quantity * multiplier,
            })
            .collect();
        simd_json_derive::Serialize::json_write(
            &JsonResponse {
                items: &items,
                count,
            },
            out,
        )
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    Ok(())
}

async fn json_items_plain(
    Path(count): Path<usize>,
    uri: Uri,
) -> Result<impl IntoResponse, StatusCode> {
    let multiplier = parse_multiplier(&uri);
    let mut out = Vec::with_capacity(count.min(DATASET.len()) * 180 + 32);
    write_dataset_json(&mut out, count, multiplier)?;
    Ok(([(CONTENT_TYPE, APP_JSON)], out))
}

async fn json_items_comp(
    headers: HeaderMap,
    Path(count): Path<usize>,
    uri: Uri,
) -> Result<Response, StatusCode> {
    let multiplier = parse_multiplier(&uri);
    let accepts_gzip = headers
        .get(ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("gzip"));

    COMP_SCRATCH.with(|cell| {
        let mut scratch = cell.borrow_mut();
        scratch.json_buf.clear();
        write_dataset_json(&mut scratch.json_buf, count, multiplier)?;

        if accepts_gzip {
            let raw_len = scratch.json_buf.len();
            let bound = scratch.compressor.gzip_compress_bound(raw_len);
            if scratch.gz_buf.len() < bound {
                scratch.gz_buf.resize(bound, 0);
            }
            let CompressScratch {
                json_buf,
                gz_buf,
                compressor,
            } = &mut *scratch;
            let n = compressor
                .gzip_compress(json_buf, gz_buf)
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            let body = Bytes::copy_from_slice(&gz_buf[..n]);
            Ok((
                [(CONTENT_TYPE, APP_JSON), (CONTENT_ENCODING, ENC_GZIP)],
                body,
            )
                .into_response())
        } else {
            let body = Bytes::copy_from_slice(&scratch.json_buf);
            Ok(([(CONTENT_TYPE, APP_JSON)], body).into_response())
        }
    })
}

fn worker_pool() -> Result<Pool, StatusCode> {
    PG_POOL.with(|slot| slot.borrow().clone().ok_or(StatusCode::SERVICE_UNAVAILABLE))
}

async fn async_db(Query(query): Query<PriceQuery>) -> Result<impl IntoResponse, StatusCode> {
    let pool = worker_pool()?;
    let min = query.min.unwrap_or(10);
    let max = query.max.unwrap_or(50);
    let limit = i64::from(query.limit.unwrap_or(50).clamp(1, 50));

    let rows = {
        let client = pool.get().await.map_err(database_error)?;
        let statement = client
            .prepare_cached(ASYNC_DB_SQL)
            .await
            .map_err(database_error)?;
        client
            .query(&statement, &[&min, &max, &limit])
            .await
            .map_err(database_error)?
    };

    let items: Vec<_> = rows
        .iter()
        .map(|row| DbItem {
            id: row.get(0),
            name: row.get(1),
            category: row.get(2),
            price: row.get(3),
            quantity: row.get(4),
            active: row.get(5),
            tags: row.get(6),
            rating: DbRating {
                score: row.get(7),
                count: row.get(8),
            },
        })
        .collect();
    let mut body = Vec::with_capacity(items.len() * 200 + 32);
    sonic_rs::to_writer(
        &mut body,
        &DbList {
            count: items.len(),
            items,
        },
    )
    .map_err(database_error)?;
    Ok(([(CONTENT_TYPE, APP_JSON)], body))
}

async fn fortunes() -> Result<impl IntoResponse, StatusCode> {
    let pool = worker_pool()?;
    let rows = {
        let client = pool.get().await.map_err(database_error)?;
        let statement = client
            .prepare_cached("SELECT id, message FROM fortune")
            .await
            .map_err(database_error)?;
        client
            .query(&statement, &[])
            .await
            .map_err(database_error)?
    };

    if rows.len() != FORTUNE_COUNT - 1 {
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }

    let mut fortunes = ArrayVec::<_, FORTUNE_COUNT>::new();
    for row in &rows {
        fortunes.push(Fortune {
            id: row.try_get(0).map_err(database_error)?,
            message: row.try_get(1).map_err(database_error)?,
        });
    }
    fortunes.push(Fortune {
        id: 0,
        message: ADDITIONAL_FORTUNE,
    });
    fortunes.sort_unstable_by(|left, right| left.message.cmp(right.message));

    let mut context = WebContext::with_buffer(Vec::with_capacity(32 * 1024));
    Fortunes(&fortunes).render(&mut context).map_err(|error| {
        eprintln!("could not render fortunes: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    Ok(([(CONTENT_TYPE, TEXT_HTML)], context.into_output()))
}

fn database_error(error: impl std::fmt::Display) -> StatusCode {
    eprintln!("could not load database rows: {error}");
    StatusCode::INTERNAL_SERVER_ERROR
}

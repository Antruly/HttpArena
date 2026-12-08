//! HTTP/1.1 connections that hold no buffers while they wait.
//!
//! hyper gives every connection an 8 KiB read buffer and an 8 KiB write buffer
//! and keeps both for as long as the connection lives. A keep-alive connection
//! waiting for its next request needs neither. Once a connection has answered
//! everything it was sent, flushed it, and is waiting for more, the hyper
//! connection is taken apart (`into_parts`) and dropped, and the socket waits for
//! readability with nothing allocated around it. The next request gets a fresh
//! hyper connection, and any bytes hyper had already read are replayed into it.
//!
//! Rebuilding the hyper connection costs a few allocations per request, about 2%
//! of throughput on a busy keep-alive connection, so a worker only parks once it
//! holds more than `PARK_ABOVE` connections: below that their buffers add up to
//! at most 16 MiB a worker, and keeping them is the faster trade.

use std::{
    cell::Cell,
    convert::Infallible,
    future::{Future, poll_fn},
    io,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
    },
    task::{Context, Poll, ready},
};

use axum::{
    Router,
    body::{Body, Bytes},
    extract::Request,
    response::Response,
};
use http_body::{Body as HttpBody, Frame, SizeHint};
use hyper::{body::Incoming, server::conn::http1};
use hyper_util::rt::TokioIo;
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
};
use tower_service::Service as _;

use crate::ktls::KtlsStream;

/// Connections a worker holds before it starts parking idle ones.
const PARK_ABOVE: usize = 1024;

thread_local! {
    /// HTTP/1.1 connections open on this worker.
    static OPEN: Cell<usize> = const { Cell::new(0) };
}

/// Whether this worker holds enough connections that memory per connection
/// matters more than the few allocations a request saves by keeping buffers.
pub fn crowded() -> bool {
    OPEN.get() > PARK_ABOVE
}

struct Open;

impl Open {
    fn new() -> Self {
        OPEN.set(OPEN.get() + 1);
        Self
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        OPEN.set(OPEN.get() - 1);
    }
}

/// A socket a parked connection can wait on without reading from it.
pub trait ParkSocket: AsyncRead + AsyncWrite + Unpin + Send + 'static {
    /// Resolves once the socket has bytes to read.
    fn poll_readable(&self, cx: &mut Context<'_>) -> Poll<io::Result<()>>;

    /// Whether socket readability is the only thing that can produce more input.
    /// Asked right after a read came back pending.
    fn input_waits_on_socket(&self) -> bool {
        true
    }
}

impl ParkSocket for TcpStream {
    fn poll_readable(&self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.poll_read_ready(cx)
    }
}

impl ParkSocket for KtlsStream {
    fn poll_readable(&self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.tcp().poll_read_ready(cx)
    }
}

impl ParkSocket for tokio_rustls::server::TlsStream<TcpStream> {
    fn poll_readable(&self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.get_ref().0.poll_read_ready(cx)
    }

    /// rustls wants to read only when it holds no decrypted bytes, so anything
    /// it still has is at most the start of a record that needs the socket.
    fn input_waits_on_socket(&self) -> bool {
        self.get_ref().1.wants_read()
    }
}

/// What the connection is doing, as seen from its socket and its service.
#[derive(Default)]
struct ConnState {
    /// The last read hyper attempted found nothing to read.
    read_pending: AtomicBool,
    /// The last write hyper attempted could not complete.
    write_blocked: AtomicBool,
    /// Requests handed to the service whose response body hyper still holds.
    in_flight: AtomicU32,
}

impl ConnState {
    fn idle(&self) -> bool {
        self.read_pending.load(Relaxed)
            && !self.write_blocked.load(Relaxed)
            && self.in_flight.load(Relaxed) == 0
    }

    fn reset(&self) {
        self.read_pending.store(false, Relaxed);
        self.write_blocked.store(false, Relaxed);
    }
}

/// The socket as hyper sees it: replays bytes read by an earlier hyper connection
/// (or by protocol detection), and records what each read and write did.
pub struct ParkIo<S> {
    socket: S,
    replay: Bytes,
    state: Arc<ConnState>,
    /// The peer has closed or reset its side. Closing the socket sends our FIN,
    /// so a separate `shutdown` would only cost a syscall.
    peer_closed: bool,
}

impl<S> ParkIo<S> {
    fn replay(&mut self, buf: &mut ReadBuf<'_>) {
        let n = self.replay.len().min(buf.remaining());
        buf.put_slice(&self.replay[..n]);
        self.replay = if n == self.replay.len() {
            Bytes::new()
        } else {
            self.replay.slice(n..)
        };
    }
}

impl<S: ParkSocket> AsyncRead for ParkIo<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if !this.replay.is_empty() {
            this.replay(buf);
            return Poll::Ready(Ok(()));
        }
        let before = buf.filled().len();
        let res = Pin::new(&mut this.socket).poll_read(cx, buf);
        let waiting = res.is_pending() && this.socket.input_waits_on_socket();
        this.state.read_pending.store(waiting, Relaxed);
        // EOF, or a reset: either way there is nobody left to send a FIN to.
        let ended = match &res {
            Poll::Ready(Ok(())) => buf.filled().len() == before && buf.remaining() > 0,
            Poll::Ready(Err(_)) => true,
            Poll::Pending => false,
        };
        if ended {
            this.peer_closed = true;
        }
        res
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for ParkIo<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let res = Pin::new(&mut this.socket).poll_write(cx, buf);
        this.state.write_blocked.store(res.is_pending(), Relaxed);
        res
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let res = Pin::new(&mut this.socket).poll_write_vectored(cx, bufs);
        this.state.write_blocked.store(res.is_pending(), Relaxed);
        res
    }

    fn is_write_vectored(&self) -> bool {
        self.socket.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        // TLS streams accept writes into their own buffer and push them out on
        // flush, so a pending flush also means bytes are still waiting to leave.
        let res = Pin::new(&mut this.socket).poll_flush(cx);
        if res.is_pending() {
            this.state.write_blocked.store(true, Relaxed);
        }
        res
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if this.peer_closed {
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut this.socket).poll_shutdown(cx)
    }
}

/// Counts a request as in flight until hyper drops its response body.
struct InFlight(Arc<ConnState>);

impl InFlight {
    fn new(state: &Arc<ConnState>) -> Self {
        state.in_flight.fetch_add(1, Relaxed);
        Self(Arc::clone(state))
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.in_flight.fetch_sub(1, Relaxed);
    }
}

/// The application router as a hyper service, with in-flight accounting.
struct ParkService {
    router: Router,
    state: Arc<ConnState>,
}

impl hyper::service::Service<Request<Incoming>> for ParkService {
    type Response = Response<TrackedBody>;
    type Error = Infallible;
    type Future = ParkFuture;

    fn call(&self, req: Request<Incoming>) -> Self::Future {
        let guard = InFlight::new(&self.state);
        // Router is always ready; this is what `oneshot` would do after polling it.
        let inner = self.router.clone().call(req);
        ParkFuture {
            inner,
            guard: Some(guard),
        }
    }
}

struct ParkFuture {
    inner: axum::routing::future::RouteFuture<Infallible>,
    guard: Option<InFlight>,
}

impl Future for ParkFuture {
    type Output = Result<Response<TrackedBody>, Infallible>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let Ok(response) = ready!(Pin::new(&mut this.inner).poll(cx));
        let guard = this.guard.take();
        Poll::Ready(Ok(response.map(|inner| TrackedBody {
            inner,
            _guard: guard,
        })))
    }
}

struct TrackedBody {
    inner: Body,
    _guard: Option<InFlight>,
}

impl HttpBody for TrackedBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        Pin::new(&mut self.get_mut().inner).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

/// Wraps a socket and the bytes already read from it, for protocol paths that do
/// not park (HTTP/2 prior knowledge on the plaintext port).
pub fn replaying<S>(socket: S, replay: Bytes) -> ParkIo<S> {
    ParkIo {
        socket,
        replay,
        state: Arc::default(),
        peer_closed: false,
    }
}

/// Serves HTTP/1.1 (and upgrades) on `socket` until the peer goes away, holding
/// a hyper connection only while there is something to do.
pub async fn serve<S: ParkSocket>(
    socket: S,
    replay: Bytes,
    h1: &'static http1::Builder,
    router: Router,
) {
    let _open = Open::new();
    let state = Arc::new(ConnState::default());
    let mut io = ParkIo {
        socket,
        replay,
        state: Arc::clone(&state),
        peer_closed: false,
    };
    // The first hyper connection starts straight away: the caller may have bytes
    // for it, and a TLS stream may already hold the first request, decrypted
    // during the handshake. After that, hyper only goes idle once it has asked
    // the socket for more and found nothing, so any bytes it leaves behind are
    // the start of a message that is still arriving: wait for the rest before
    // building the next connection around them.
    let mut wait = false;
    loop {
        if wait && poll_fn(|cx| io.socket.poll_readable(cx)).await.is_err() {
            return;
        }
        wait = true;
        state.reset();
        let service = ParkService {
            router: router.clone(),
            state: Arc::clone(&state),
        };
        let mut conn = Box::new(
            h1.serve_connection(TokioIo::new(io), service)
                .with_upgrades(),
        );
        let parked = poll_fn(|cx| match Pin::new(&mut *conn).poll(cx) {
            Poll::Ready(_) => Poll::Ready(false),
            Poll::Pending if state.idle() && crowded() => Poll::Ready(true),
            Poll::Pending => Poll::Pending,
        })
        .await;
        if !parked {
            return;
        }
        let Some(parts) = conn.into_parts() else {
            return;
        };
        io = parts.io.into_inner();
        if !parts.read_buf.is_empty() {
            io.replay = parts.read_buf;
        }
    }
}

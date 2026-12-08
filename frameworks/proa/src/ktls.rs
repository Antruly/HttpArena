//! Kernel TLS for the HTTP/1.1 TLS port, used once a worker holds enough
//! connections that memory per connection matters more than per-request cost.
//!
//! rustls runs the TLS 1.3 handshake. Its traffic secrets are then handed to the
//! kernel (`TCP_ULP` "tls"), which runs the record layer from there on, so the
//! connection is served as a plain socket: no per-connection rustls buffers, and
//! no user-space copy of every record on its way in and out.
//!
//! The handshake reads whole records, one at a time, so nothing past the client's
//! Finished is ever pulled into rustls: any application data the client sent
//! behind it is still in the socket when the kernel takes the receive side over.

use std::{
    io, mem,
    os::fd::{AsRawFd, RawFd},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};

use rustls::{ConnectionTrafficSecrets, ServerConfig, ServerConnection};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf},
    net::TcpStream,
};

const SOL_TCP: libc::c_int = 6;
const TCP_ULP: libc::c_int = 31;
const SOL_TLS: libc::c_int = 282;
const TLS_TX: libc::c_int = 1;
const TLS_RX: libc::c_int = 2;
const TLS_RX_EXPECT_NO_PAD: libc::c_int = 4;
const TLS_SET_RECORD_TYPE: libc::c_int = 1;
const TLS_GET_RECORD_TYPE: libc::c_int = 2;

const TLS_1_3_VERSION: u16 = 0x0304;
const TLS_CIPHER_AES_GCM_128: u16 = 51;

const RECORD_ALERT: u8 = 21;
const RECORD_HEADER_LEN: usize = 5;
/// TLS 1.3 ciphertext limit (RFC 8446 section 5.2).
const MAX_RECORD_PAYLOAD: usize = (1 << 14) + 256;

#[repr(C)]
struct AesGcm128 {
    version: u16,
    cipher_type: u16,
    iv: [u8; 8],
    key: [u8; 16],
    salt: [u8; 4],
    rec_seq: [u8; 8],
}

fn setsockopt<T>(fd: RawFd, level: libc::c_int, name: libc::c_int, value: &T) -> io::Result<()> {
    // SAFETY: `value` is a live, initialized `T` and the length passed is its size.
    let rc = unsafe {
        libc::setsockopt(
            fd,
            level,
            name,
            (value as *const T).cast(),
            mem::size_of::<T>() as libc::socklen_t,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn set_ulp(fd: RawFd) -> io::Result<()> {
    // SAFETY: the name is a valid 3-byte buffer for the duration of the call.
    let rc = unsafe { libc::setsockopt(fd, SOL_TCP, TCP_ULP, b"tls".as_ptr().cast(), 3) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Installs one direction of a TLS 1.3 AES-128-GCM session. The server prefers
/// that suite and every TLS 1.3 client must offer it (RFC 8446 section 9.1), so
/// it is the only one negotiated here.
fn install(
    fd: RawFd,
    direction: libc::c_int,
    seq: u64,
    secrets: &ConnectionTrafficSecrets,
) -> io::Result<()> {
    let ConnectionTrafficSecrets::Aes128Gcm { key, iv } = secrets else {
        return Err(invalid("negotiated cipher suite is not AES-128-GCM"));
    };
    let iv: &[u8; 12] = iv
        .as_ref()
        .try_into()
        .map_err(|_| invalid("unexpected IV length"))?;
    let mut info = AesGcm128 {
        version: TLS_1_3_VERSION,
        cipher_type: TLS_CIPHER_AES_GCM_128,
        iv: [0; 8],
        key: key
            .as_ref()
            .try_into()
            .map_err(|_| invalid("unexpected key length"))?,
        salt: [0; 4],
        rec_seq: seq.to_be_bytes(),
    };
    info.salt.copy_from_slice(&iv[..4]);
    info.iv.copy_from_slice(&iv[4..]);
    setsockopt(fd, SOL_TLS, direction, &info)
}

fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

/// Whether this kernel will take a TLS 1.3 AES-GCM session in both directions.
/// Checked once at startup on a loopback connection, so a host without the `tls`
/// module serves the port with rustls in user space instead of failing handshakes.
pub fn supported() -> bool {
    let probe = || -> io::Result<()> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let _client = std::net::TcpStream::connect(listener.local_addr()?)?;
        let (server, _) = listener.accept()?;
        let fd = server.as_raw_fd();
        set_ulp(fd)?;
        let info = AesGcm128 {
            version: TLS_1_3_VERSION,
            cipher_type: TLS_CIPHER_AES_GCM_128,
            iv: [9; 8],
            key: [7; 16],
            salt: [5; 4],
            rec_seq: [0; 8],
        };
        setsockopt(fd, SOL_TLS, TLS_TX, &info)?;
        setsockopt(fd, SOL_TLS, TLS_RX, &info)
    };
    probe().is_ok()
}

/// Runs the handshake with rustls, then moves the session into the kernel.
pub async fn accept(mut stream: TcpStream, config: &Arc<ServerConfig>) -> io::Result<KtlsStream> {
    let mut conn = ServerConnection::new(Arc::clone(config)).map_err(io::Error::other)?;
    let mut record = Vec::with_capacity(1024);
    let mut out = Vec::new();

    while conn.is_handshaking() {
        if conn.wants_write() {
            flush_tls(&mut conn, &mut stream, &mut out).await?;
            continue;
        }
        record.resize(RECORD_HEADER_LEN, 0);
        stream.read_exact(&mut record).await?;
        let len = usize::from(u16::from_be_bytes([record[3], record[4]]));
        if len > MAX_RECORD_PAYLOAD {
            return Err(invalid("TLS record too large"));
        }
        record.resize(RECORD_HEADER_LEN + len, 0);
        stream.read_exact(&mut record[RECORD_HEADER_LEN..]).await?;
        let mut rest = record.as_slice();
        while !rest.is_empty() {
            conn.read_tls(&mut rest)?;
        }
        if let Err(error) = conn.process_new_packets() {
            // Best effort: tell the peer why before closing.
            let _ = flush_tls(&mut conn, &mut stream, &mut out).await;
            return Err(io::Error::new(io::ErrorKind::InvalidData, error));
        }
    }
    if conn.wants_write() {
        flush_tls(&mut conn, &mut stream, &mut out).await?;
    }

    let secrets = conn.dangerous_extract_secrets().map_err(io::Error::other)?;
    let fd = stream.as_raw_fd();
    set_ulp(fd)?;
    install(fd, TLS_TX, secrets.tx.0, &secrets.tx.1)?;
    install(fd, TLS_RX, secrets.rx.0, &secrets.rx.1)?;
    // Lets the kernel decrypt straight into the reader's buffer. A peer that does
    // pad its records is still handled, just without that fast path.
    let _ = setsockopt(fd, SOL_TLS, TLS_RX_EXPECT_NO_PAD, &1u32);
    Ok(KtlsStream { inner: stream })
}

async fn flush_tls(
    conn: &mut ServerConnection,
    stream: &mut TcpStream,
    out: &mut Vec<u8>,
) -> io::Result<()> {
    out.clear();
    while conn.wants_write() {
        conn.write_tls(out)?;
    }
    stream.write_all(out).await
}

/// A socket whose TLS record layer runs in the kernel. Reads and writes carry
/// plaintext. A control record (an alert, or a post-handshake message the kernel
/// cannot act on) ends the read side.
pub struct KtlsStream {
    inner: TcpStream,
}

impl KtlsStream {
    pub fn tcp(&self) -> &TcpStream {
        &self.inner
    }

    /// Consumes the control record at the head of the queue. `Ok(true)` when it
    /// ends the stream; `Ok(false)` when nothing was there to consume.
    fn take_control_record(&self) -> io::Result<bool> {
        let mut data = [0u8; 256];
        let mut iov = libc::iovec {
            iov_base: data.as_mut_ptr().cast(),
            iov_len: data.len(),
        };
        let mut control = [0u64; 8];
        // SAFETY: msghdr is plain data; every pointer set below outlives the call.
        let mut msg: libc::msghdr = unsafe { mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = mem::size_of_val(&control) as _;
        // SAFETY: `msg` describes valid buffers owned by this frame.
        let n = unsafe { libc::recvmsg(self.inner.as_raw_fd(), &mut msg, libc::MSG_DONTWAIT) };
        if n < 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::WouldBlock {
                Ok(false)
            } else {
                Err(error)
            };
        }
        // SAFETY: the kernel filled `msg_control`; CMSG_FIRSTHDR walks it in bounds.
        let cmsg = unsafe { libc::CMSG_FIRSTHDR(&msg) };
        if cmsg.is_null() {
            return Err(invalid("TLS control record without a record type"));
        }
        // SAFETY: `cmsg` points at a header inside `control`.
        let (level, kind, record_type) = unsafe {
            (
                (*cmsg).cmsg_level,
                (*cmsg).cmsg_type,
                *libc::CMSG_DATA(cmsg),
            )
        };
        if level != SOL_TLS || kind != TLS_GET_RECORD_TYPE {
            return Err(invalid("unexpected control message on a kernel TLS socket"));
        }
        if record_type == RECORD_ALERT {
            // close_notify or a fatal alert: either way the peer is done.
            return Ok(true);
        }
        // KeyUpdate and other post-handshake messages need the handshake state,
        // which went away with rustls.
        Err(invalid("post-handshake TLS message is not supported"))
    }

    fn send_close_notify(&self) -> io::Result<()> {
        // level warning (1), close_notify (0)
        let mut alert = [1u8, 0u8];
        let mut iov = libc::iovec {
            iov_base: alert.as_mut_ptr().cast(),
            iov_len: alert.len(),
        };
        let mut control = [0u64; 4];
        // SAFETY: msghdr is plain data; every pointer set below outlives the call.
        let mut msg: libc::msghdr = unsafe { mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        // SAFETY: CMSG_SPACE/CMSG_LEN are pure size computations.
        msg.msg_controllen = unsafe { libc::CMSG_SPACE(1) } as _;
        // SAFETY: `control` is large enough for one cmsg carrying one byte.
        unsafe {
            let cmsg = libc::CMSG_FIRSTHDR(&msg);
            (*cmsg).cmsg_level = SOL_TLS;
            (*cmsg).cmsg_type = TLS_SET_RECORD_TYPE;
            (*cmsg).cmsg_len = libc::CMSG_LEN(1) as _;
            *libc::CMSG_DATA(cmsg) = RECORD_ALERT;
        }
        // SAFETY: `msg` describes valid buffers owned by this frame.
        let n = unsafe { libc::sendmsg(self.inner.as_raw_fd(), &msg, libc::MSG_DONTWAIT) };
        if n < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

impl AsyncRead for KtlsStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            match Pin::new(&mut self.inner).poll_read(cx, buf) {
                Poll::Ready(Err(error)) if error.raw_os_error() == Some(libc::EIO) => {
                    // EIO is how a plain read reports a non-data record.
                    if self.take_control_record()? {
                        return Poll::Ready(Ok(()));
                    }
                }
                other => return other,
            }
        }
    }
}

impl AsyncWrite for KtlsStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let _ = self.send_close_notify();
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

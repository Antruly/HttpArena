use std::io;

use ntex::codec::Encoder;
use ntex::http::{HttpService, Request, Response, ResponseError, body::BodySize, h1};
use ntex::io::{Filter, Io};
use ntex::server::LoadBalancing;
use ntex::util::ByteString;
use ntex::ws;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Plain requests never upgrade: `/ws` answers with the handshake error, so a
/// GET without upgrade headers is rejected instead of getting 200.
async fn request(req: Request) -> Result<Response, io::Error> {
    Ok(if req.path() == "/ws" {
        ws::verify_handshake(req.head()).map_or_else(
            |err| err.error_response(),
            |()| Response::BadRequest().build(),
        )
    } else {
        Response::NotFound().build()
    })
}

/// Takes over upgraded `/ws` connections from the h1 dispatcher.
async fn control<F: Filter>(
    msg: h1::Control<F, io::Error>,
) -> Result<h1::ControlAck<F>, io::Error> {
    let upg = match msg {
        h1::Control::Upgrade(upg) => upg,
        msg => return Ok(msg.ack()),
    };
    if upg.get_ref().path() != "/ws" {
        return Ok(upg.fail_with(Response::NotFound().build()));
    }
    let res = match ws::handshake(upg.get_ref().head()) {
        Ok(mut res) => res.message_body(()),
        Err(err) => return Ok(upg.fail(err)),
    };

    let (ack, io, _, codec) = upg.handle();
    // The h1 dispatcher may have armed a headers-read timer; without a
    // dispatcher here it would only surface as a spurious recv timeout.
    io.stop_timer();
    if io
        .encode(h1::Message::Item((res, BodySize::Empty)), &codec)
        .is_ok()
    {
        echo(&io).await;
    }
    Ok(ack)
}

/// Echoes frames until the peer closes. Each wake decodes every buffered
/// frame (up to 32) and encodes the replies in one write-buffer access.
/// `recv_batch` waits out write back-pressure itself, so encoding without
/// awaiting the flush cannot grow the buffer without bound.
async fn echo<F: Filter>(io: &Io<F>) {
    let codec = ws::Codec::new();
    let mut frames = Vec::with_capacity(32);
    loop {
        // frames decoded before an error are still answered
        let res = io.recv_batch(&codec, &mut frames, 32).await;
        let stop = io.with_write_src(|buf| {
            for frame in frames.drain(..) {
                let msg = match frame {
                    ws::Frame::Text(text) => match ByteString::try_from(text) {
                        Ok(text) => ws::Message::Text(text),
                        Err(_) => return true,
                    },
                    ws::Frame::Binary(bin) => ws::Message::Binary(bin),
                    // A fragmented message goes back fragment by fragment; the codec
                    // checks the sequence, and the UTF-8 of a text message across it.
                    ws::Frame::Continuation(item) => ws::Message::Continuation(item),
                    ws::Frame::Ping(msg) => ws::Message::Pong(msg),
                    // Echo the peer's code. A server cannot send every code it can
                    // receive (1010 is client-only), so answer those with 1000.
                    ws::Frame::Close(reason) => {
                        if codec.encode(ws::Message::Close(reason), buf).is_err() {
                            let normal = ws::CloseCode::Normal.into();
                            let _ = codec.encode(ws::Message::Close(Some(normal)), buf);
                        }
                        return true;
                    }
                    ws::Frame::Pong(_) => continue,
                };
                if codec.encode(msg, buf).is_err() {
                    return true;
                }
            }
            false
        });
        if res.is_err() || !matches!(stop, Ok(false)) {
            break;
        }
    }
    let _ = io.shutdown().await;
}

#[ntex::main]
async fn main() -> io::Result<()> {
    ntex::server::build()
        .backlog(8192)
        // each worker accepts on its own `SO_REUSEPORT` listener
        .load_balancing(LoadBalancing::Reuseport)
        .bind(
            "ws",
            "0.0.0.0:8080",
            ntex::SharedCfg::default(),
            async |_| HttpService::h1(request).control(control),
        )?
        .run()
        .await
}

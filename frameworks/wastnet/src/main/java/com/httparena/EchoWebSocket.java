package com.httparena;

import io.github.wycst.wastnet.http.annotation.WebSocket;
import io.github.wycst.wastnet.http.upgrade.websocket.WebSocketConnection;
import io.github.wycst.wastnet.http.upgrade.websocket.WebSocketResource;
import io.github.wycst.wastnet.http.upgrade.websocket.WebSocketFrame;

import java.io.IOException;

/** {@code /ws} echo endpoint, registered by the annotation package scan. */
@WebSocket("/ws")
public class EchoWebSocket extends WebSocketResource {

    public EchoWebSocket() {
        super(false);
    }

    public void handleFrame(WebSocketConnection connection, WebSocketFrame frame) throws IOException {
        connection.sendFrame(frame);
    }
}

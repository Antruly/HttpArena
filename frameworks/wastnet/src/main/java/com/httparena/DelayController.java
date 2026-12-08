package com.httparena;

import io.github.wycst.wastnet.http.*;
import io.github.wycst.wastnet.http.annotation.Endpoint;
import io.github.wycst.wastnet.http.annotation.PathParam;
import io.github.wycst.wastnet.http.annotation.RestController;

/**
 * {@code GET /delay/{ms}} — the async profile holds one connection per in-flight
 * request and the server waits for the requested duration, so the benchmark
 * measures how many timers the runtime can keep live at once.
 *
 */
@RestController
public class DelayController {

    @Endpoint(value = "/delay/{ms}")
    public void delay(@PathParam("ms") long ms, HttpRequest request, HttpResponse response) {
        response.contentType(HttpHeaderValues.TEXT_PLAIN);
        if (ms <= 0) {
            response.body(String.valueOf(ms));
            return;
        }
        response.setAutoCommit(false);
        request.ctx().delay(ms, () -> {
            try {
                response.body(Long.toString(ms));
                response.commit();
            } catch (Throwable ignored) {
            }
        });
    }
}

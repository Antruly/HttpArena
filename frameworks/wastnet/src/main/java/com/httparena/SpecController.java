package com.httparena;

import io.github.wycst.wastnet.http.HttpMethod;
import io.github.wycst.wastnet.http.HttpRequest;
import io.github.wycst.wastnet.http.HttpResponse;
import io.github.wycst.wastnet.http.annotation.Controller;
import io.github.wycst.wastnet.http.annotation.Endpoint;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.Set;

/**
 * The {@code /spec} compliance route for HttpArena's HTTP/1.1 (Http11Probe) and HTTP/2
 * (h2spec) conformance suites: GET/HEAD/POST on {@code /spec} plus a header echo on
 * {@code /spec/headers}, served through the same parser and routing as the benchmarked
 * routes. OPTIONS is answered here rather than by the framework because the contract pins
 * a specific {@code Allow} literal.
 */
@Controller
public class SpecController {

    private static final byte[] SPEC_OK = "spec ok".getBytes(StandardCharsets.UTF_8);

    @Endpoint(value = "/spec", async = true,  allowMethods = {HttpMethod.GET, HttpMethod.HEAD, HttpMethod.POST, HttpMethod.OPTIONS})
    public void spec(HttpRequest request, HttpResponse response) throws IOException {
        HttpMethod method = request.getMethod();
        if (method == HttpMethod.POST) {
            response.contentType("application/octet-stream").body(readBody(request));
            return;
        }
        if (method == HttpMethod.OPTIONS) {
            response.status(200).header("Allow", "GET, HEAD, POST, OPTIONS").contentLength(0);
            return;
        }
        // GET and HEAD share the same body; the framework strips the body for HEAD.
        response.contentType("text/plain").body(SPEC_OK);
    }

    @Endpoint(value = "/spec/headers", async = true,  allowMethods = {HttpMethod.GET, HttpMethod.POST})
    public void specHeaders(HttpRequest request, HttpResponse response) {
        StringBuilder sb = new StringBuilder(128);
        Set<String> names = request.getHeaderNames();
        for (String name : names) {
            List<String> values = request.getFullHeader(name);
            if (values == null) {
                continue;
            }
            for (String value : values) {
                sb.append(name).append(": ").append(value).append("\r\n");
            }
        }
        response.contentType("text/plain").body(sb.toString());
    }

    private static byte[] readBody(HttpRequest request) throws IOException {
        return request.isStream()
                ? request.bodyStream().readAllBytes()
                : request.getBodyData();
    }
}

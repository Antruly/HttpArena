package com.httparena;

import io.github.wycst.wast.json.JSON;
import io.github.wycst.wast.json.exceptions.JSONException;
import io.github.wycst.wastnet.http.HttpMethod;
import io.github.wycst.wastnet.http.HttpRequest;
import io.github.wycst.wastnet.http.HttpResponse;
import io.github.wycst.wastnet.http.annotation.Controller;
import io.github.wycst.wastnet.http.annotation.Endpoint;

import java.io.IOException;
import java.nio.charset.StandardCharsets;

/** POST /parse - resilience suite's parser-differential sink. */
@Controller
public class ParseController {

    private static final byte[] OK = "ok".getBytes(StandardCharsets.US_ASCII);

    @Endpoint(value = "/parse", async = true, allowMethods = {HttpMethod.POST})
    public void parse(HttpRequest request, HttpResponse response) throws IOException {
        if (request.isJson()) {
            try {
                JSON.parse(request.decompress(false));
            } catch (JSONException ignored) {
            }
        } else if (request.isFormUrlencoded()) {
            request.getParameterMap();
        } else if (request.isMultipart()) {
            request.getMultipartFields();
        } else {
            request.decompress(false);
        }
        response.contentType("text/plain").body(OK);
    }
}

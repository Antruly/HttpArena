using System.Text;

using FastEndpoints;

namespace HttpArena.Endpoints;

// /spec, the compliance route (site/content/docs/test-profiles/compliance/):
// what Http11Probe and h2spec need from one route. Endpoints like every other
// one, so the route goes through the same Kestrel parser, FastEndpoints
// routing and middleware as the benchmarked ones.

// A fixed body of at least five bytes - h2spec skips a flow-control test below
// that. Kestrel drops the body itself when the same endpoint answers HEAD.
public sealed class SpecEndpoint : EndpointWithoutRequest
{
    public override void Configure()
    {
        Verbs(Http.GET, Http.HEAD);
        Routes("/spec");
        AllowAnonymous();
    }

    public override Task HandleAsync(CancellationToken ct)
        => Send.StringAsync("spec ok", contentType: "text/plain", cancellation: ct);
}

public sealed class SpecOptionsEndpoint : EndpointWithoutRequest
{
    public override void Configure()
    {
        Verbs(Http.OPTIONS);
        Routes("/spec");
        AllowAnonymous();
    }

    // A body, if one is sent, is read and discarded.
    public override async Task HandleAsync(CancellationToken ct)
    {
        await HttpContext.Request.Body.CopyToAsync(Stream.Null, ct);
        HttpContext.Response.Headers.Allow = "GET, HEAD, POST, OPTIONS";
        await Send.OkAsync(ct);
    }
}

// The same echo as /echo: the bytes that arrived go back unchanged.
public sealed class SpecEchoEndpoint : EndpointWithoutRequest
{
    public override void Configure()
    {
        Post("/spec");
        AllowAnonymous();
    }

    public override async Task HandleAsync(CancellationToken ct)
    {
        using var ms = new MemoryStream();
        await HttpContext.Request.Body.CopyToAsync(ms, ct);
        await Send.BytesAsync(ms.ToArray(), contentType: "application/octet-stream", cancellation: ct);
    }
}

// Every request header as Kestrel stored it, one "Name: Value" line each. The
// probe's normalization tests read this back to see what became of a
// malformed header name. A body is read and discarded.
public sealed class SpecHeadersEndpoint : EndpointWithoutRequest
{
    public override void Configure()
    {
        Verbs(Http.GET, Http.POST);
        Routes("/spec/headers");
        AllowAnonymous();
    }

    public override async Task HandleAsync(CancellationToken ct)
    {
        await HttpContext.Request.Body.CopyToAsync(Stream.Null, ct);

        var text = new StringBuilder();

        foreach (var (name, values) in HttpContext.Request.Headers)
        {
            foreach (var value in values)
            {
                text.Append(name).Append(": ").Append(value).Append('\n');
            }
        }

        await Send.StringAsync(text.ToString(), contentType: "text/plain", cancellation: ct);
    }
}

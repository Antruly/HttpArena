using System.Security.Cryptography.X509Certificates;
using System.Text;

using WatsonArena;

using WatsonWebserver;
using WatsonWebserver.Core;

using HttpMethod = WatsonWebserver.Core.HttpMethod;

// ─────────────────────────────────────────────────────────────────────────────────────────────
//  watson - Watson Webserver, the framework as a caller writes it.
//
//  Routes are declared through Watson's own routing rather than a hand-rolled dispatch: static
//  routes for the fixed paths and parameter routes for the two that carry a value, which is what
//  the library is for. HTTP/1.1 cleartext on :8080.
// ─────────────────────────────────────────────────────────────────────────────────────────────

var dataset = new Dataset();

var port = int.TryParse(Environment.GetEnvironmentVariable("PORT"), out var p) ? p : 8080;

var server = new Webserver(new WebserverSettings("*", port), NotFound);
Routes(server);

// The harness mounts a certificate pair; without it only the cleartext listener comes up.
var certPath = Environment.GetEnvironmentVariable("TLS_CERT") ?? "/certs/server.crt";
var keyPath = Environment.GetEnvironmentVariable("TLS_KEY") ?? "/certs/server.key";

Webserver? secure = null;

if (File.Exists(certPath) && File.Exists(keyPath))
{
    var settings = new WebserverSettings("*", 8081);

    settings.Ssl.Enable = true;

    // CreateFromPemFile leaves the private key ephemeral, which the TLS stack will not accept;
    // round-tripping through PKCS#12 gives it one it can keep.
    using var pem = X509Certificate2.CreateFromPemFile(certPath, keyPath);
    settings.Ssl.SslCertificate = X509CertificateLoader.LoadPkcs12(pem.Export(X509ContentType.Pkcs12), null);

    secure = new Webserver(settings, NotFound);
    Routes(secure);
}

Console.WriteLine($"[watson] :{port}{(secure is not null ? " + :8081 tls" : "")}, dataset={(dataset.IsAvailable ? dataset.Count + " items" : "absent")}");

// Start rather than StartAsync: StartAsync does not return while the listener is running, so
// awaiting it would mean the second listener never comes up.
server.Start();
secure?.Start();
await Task.Delay(Timeout.Infinite);
return;

// Both listeners answer the same routes; only the transport underneath them differs.
void Routes(Webserver target)
{
    target.Routes.PostAuthentication.Static.Add(HttpMethod.GET, "/pipeline", Pipeline);

    target.Routes.PostAuthentication.Static.Add(HttpMethod.GET, "/baseline11", Baseline);
    target.Routes.PostAuthentication.Static.Add(HttpMethod.POST, "/baseline11", Baseline);
    target.Routes.PostAuthentication.Static.Add(HttpMethod.GET, "/baseline2", Baseline);

    target.Routes.PostAuthentication.Static.Add(HttpMethod.POST, "/echo", Echo);

    target.Routes.PostAuthentication.Parameter.Add(HttpMethod.GET, "/delay/{ms}", Delay);
    target.Routes.PostAuthentication.Parameter.Add(HttpMethod.GET, "/json/{count}", Json);

    // /spec, the compliance route (site/content/docs/test-profiles/compliance/): static routes
    // like the ones above, so it goes through the same parser as the benchmarked routes.
    target.Routes.PostAuthentication.Static.Add(HttpMethod.GET, "/spec", SpecText);
    target.Routes.PostAuthentication.Static.Add(HttpMethod.HEAD, "/spec", SpecText);
    target.Routes.PostAuthentication.Static.Add(HttpMethod.OPTIONS, "/spec", SpecOptions);
    target.Routes.PostAuthentication.Static.Add(HttpMethod.POST, "/spec", SpecEcho);
    target.Routes.PostAuthentication.Static.Add(HttpMethod.GET, "/spec/headers", SpecHeaders);
    target.Routes.PostAuthentication.Static.Add(HttpMethod.POST, "/spec/headers", SpecHeaders);
}

// ── routes ──────────────────────────────────────────────────────────────────────────────────

// POST /echo - the bytes that arrived go back unchanged.
async Task Echo(HttpContextBase ctx)
{
    ctx.Response.ContentType = "application/octet-stream";
    await ctx.Response.Send(ctx.Request.DataAsBytes ?? []);
}

async Task Pipeline(HttpContextBase ctx)
{
    ctx.Response.ContentType = "text/plain";
    await ctx.Response.Send("ok");
}

// GET /baseline11?a=1&b=2 - the sum as text. POST adds the body to it.
async Task Baseline(HttpContextBase ctx)
{
    var total = Query(ctx, "a") + Query(ctx, "b");

    if (ctx.Request.Method == HttpMethod.POST)
    {
        var body = ctx.Request.DataAsString;

        if (!string.IsNullOrEmpty(body) && int.TryParse(body, out var fromBody))
        {
            total += fromBody;
        }
    }

    ctx.Response.ContentType = "text/plain";
    await ctx.Response.Send(total.ToString());
}

// GET /delay/{ms} - answer after the wait, echoing the value back.
async Task Delay(HttpContextBase ctx)
{
    if (!int.TryParse(ctx.Request.Url.Parameters["ms"], out var ms) || ms < 0)
    {
        await NotFound(ctx);
        return;
    }

    if (ms > 0)
    {
        // Registers a timer and yields rather than holding a thread, so the number of waits in
        // flight is bounded by memory instead of the thread pool.
        await Task.Delay(ms);
    }

    ctx.Response.ContentType = "text/plain";
    await ctx.Response.Send(ms.ToString());
}

// GET /json/{count}?m={multiplier}
async Task Json(HttpContextBase ctx)
{
    if (!int.TryParse(ctx.Request.Url.Parameters["count"], out var count))
    {
        await NotFound(ctx);
        return;
    }

    var multiplier = ctx.Request.QuerystringExists("m") && int.TryParse(ctx.Request.RetrieveQueryValue("m"), out var m)
        ? m
        : 1;

    var accepted = ctx.Request.Headers["Accept-Encoding"] ?? string.Empty;

    var body = dataset.Render(count, multiplier,
                              accepted.Contains("br", StringComparison.OrdinalIgnoreCase),
                              accepted.Contains("gzip", StringComparison.OrdinalIgnoreCase),
                              out var encoding);

    if (body is null)
    {
        ctx.Response.StatusCode = 503;
        await ctx.Response.Send();
        return;
    }

    ctx.Response.ContentType = "application/json";
    ctx.Response.Headers.Add("Vary", "Accept-Encoding");

    if (encoding is not null)
    {
        ctx.Response.Headers.Add("Content-Encoding", encoding);
    }

    await ctx.Response.Send(body);
}

// GET and HEAD /spec - a fixed body of at least five bytes; h2spec skips a flow-control test
// below that.
async Task SpecText(HttpContextBase ctx)
{
    ctx.Response.ContentType = "text/plain";
    await ctx.Response.Send("spec ok");
}

// OPTIONS /spec - the methods the route answers. A body, if one is sent, is read and discarded.
async Task SpecOptions(HttpContextBase ctx)
{
    await ReadBody(ctx);
    ctx.Response.Headers.Add("Allow", "GET, HEAD, POST, OPTIONS");
    await ctx.Response.Send();
}

// POST /spec - the bytes that arrived go back unchanged, Content-Length or chunked.
async Task SpecEcho(HttpContextBase ctx)
{
    var body = await ReadBody(ctx);
    ctx.Response.ContentType = "application/octet-stream";
    await ctx.Response.Send(body);
}

// GET and POST /spec/headers - every request header as Watson stored it, one "Name: Value" line
// each. The probe's normalization tests read this back to see what became of a malformed header
// name. A body is read and discarded.
async Task SpecHeaders(HttpContextBase ctx)
{
    await ReadBody(ctx);

    var headers = ctx.Request.Headers;
    var text = new StringBuilder();

    foreach (var name in headers.AllKeys)
    {
        foreach (var value in headers.GetValues(name) ?? [])
        {
            text.Append(name).Append(": ").Append(value).Append('\n');
        }
    }

    ctx.Response.ContentType = "text/plain";
    await ctx.Response.Send(text.ToString());
}

// The request body the way Watson hands it out: chunk by chunk for a chunked request, which
// DataAsBytes does not decode, and in one piece otherwise.
async Task<byte[]> ReadBody(HttpContextBase ctx)
{
    if (!ctx.Request.ChunkedTransfer)
    {
        return ctx.Request.DataAsBytes ?? [];
    }

    using var body = new MemoryStream();

    while (true)
    {
        var chunk = await ctx.Request.ReadChunk();

        if (chunk.Data is { Length: > 0 } data)
        {
            body.Write(data, 0, data.Length);
        }

        if (chunk.IsFinal)
        {
            return body.ToArray();
        }
    }
}

async Task NotFound(HttpContextBase ctx)
{
    ctx.Response.StatusCode = 404;
    ctx.Response.ContentType = "text/plain";
    await ctx.Response.Send();
}

static int Query(HttpContextBase ctx, string name)
    => ctx.Request.QuerystringExists(name) && int.TryParse(ctx.Request.RetrieveQueryValue(name), out var value)
        ? value
        : 0;

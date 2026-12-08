using System.Text;

using EffinitiveFramework.Core;
using EffinitiveFramework.Core.Http;

namespace effinitive.Tests;

// /spec, the compliance route (site/content/docs/test-profiles/compliance/):
// endpoints like every other one, so the route goes through the same parser
// and router as the benchmarked ones, on every listener.
//
// HEAD is routed to the GET endpoint and its body dropped by the server, and
// OPTIONS is answered by the server itself before routing (204 with an Allow
// header), so neither has an endpoint of its own.

// A fixed body of at least five bytes - h2spec skips a flow-control test
// below that.
public class SpecEndpoint : NoRequestEndpointBase<string>
{
    protected override string Method => "GET";
    protected override string Route => "/spec";
    protected override string ContentType => "text/plain";

    public override ValueTask<string> HandleAsync(CancellationToken ct)
        => ValueTask.FromResult("spec ok");
}

// The same echo as /echo: the bytes that arrived go back unchanged, whatever
// their framing.
public class SpecEchoEndpoint : NoRequestEndpointBase<byte[]>
{
    protected override string Method => "POST";
    protected override string Route => "/spec";
    protected override string ContentType => "application/octet-stream";

    public override async ValueTask<byte[]> HandleAsync(CancellationToken ct)
        => (await HttpContext!.ReadBodyAsync(ct)).ToArray();
}

public class SpecHeadersEndpoint : NoRequestEndpointBase<string>
{
    protected override string Method => "GET";
    protected override string Route => "/spec/headers";
    protected override string ContentType => "text/plain";

    public override ValueTask<string> HandleAsync(CancellationToken ct)
        => ValueTask.FromResult(SpecHeaders.List(HttpContext!));
}

// A body is read and discarded.
public class SpecHeadersPostEndpoint : NoRequestEndpointBase<string>
{
    protected override string Method => "POST";
    protected override string Route => "/spec/headers";
    protected override string ContentType => "text/plain";

    public override async ValueTask<string> HandleAsync(CancellationToken ct)
    {
        await HttpContext!.ReadBodyAsync(ct);
        return SpecHeaders.List(HttpContext);
    }
}

// Every request header as the server stored it, one "Name: Value" line each.
// The probe's normalization tests read this back to see what became of a
// malformed header name.
static class SpecHeaders
{
    public static string List(HttpRequest request)
    {
        var text = new StringBuilder();

        foreach (var (name, value) in request.Headers)
        {
            text.Append(name).Append(": ").Append(value).Append('\n');
        }

        return text.ToString();
    }
}

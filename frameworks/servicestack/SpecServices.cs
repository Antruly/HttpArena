namespace ServiceStack.Benchmarks;

using System.Net;
using System.Text;
using ServiceStack;
using ServiceStack.Web;

// /spec, the compliance route (site/content/docs/test-profiles/compliance/):
// what Http11Probe needs from one route. Request DTOs and a service like every
// other endpoint, so it goes through the same Kestrel parser, ServiceStack
// endpoint routing and middleware as the benchmarked routes.
//
// IRequiresRequestStream tells ServiceStack not to bind the body to the DTO
// but to hand the service the request stream, so the bytes are read as they
// arrived, whatever the Content-Type.
[Route("/spec", "GET,HEAD,POST,OPTIONS")]
public class Spec : IRequiresRequestStream
{
    public Stream RequestStream { get; set; } = Stream.Null;
}

[Route("/spec/headers", "GET,POST")]
public class SpecHeaders : IRequiresRequestStream
{
    public Stream RequestStream { get; set; } = Stream.Null;
}

public class SpecServices : Service
{
    // A fixed body of at least five bytes - h2spec skips a flow-control test
    // below that. Kestrel drops the body itself on HEAD.
    public HttpResult Get(Spec _) => new("spec ok", MimeTypes.PlainText);

    public HttpResult Head(Spec _) => new("spec ok", MimeTypes.PlainText);

    // The same echo as /echo: the bytes that arrived go back unchanged.
    public async Task<HttpResult> Post(Spec request)
    {
        using var ms = new MemoryStream();
        await request.RequestStream.CopyToAsync(ms);
        return new HttpResult(ms.ToArray(), MimeTypes.Binary);
    }

    // A body, if one is sent, is read and discarded.
    public async Task<HttpResult> Options(Spec request)
    {
        await request.RequestStream.CopyToAsync(Stream.Null);

        return new HttpResult(HttpStatusCode.OK)
        {
            Headers = { [HttpHeaders.Allow] = "GET, HEAD, POST, OPTIONS" }
        };
    }

    // Every request header as the server stored it, one "Name: Value" line
    // each. The probe's normalization tests read this back to see what became
    // of a malformed header name. A body is read and discarded.
    public async Task<HttpResult> Any(SpecHeaders request)
    {
        await request.RequestStream.CopyToAsync(Stream.Null);

        var headers = Request!.Headers;
        var text = new StringBuilder();

        foreach (var name in headers.AllKeys)
        {
            foreach (var value in headers.GetValues(name) ?? [])
            {
                text.Append(name).Append(": ").Append(value).Append('\n');
            }
        }

        return new HttpResult(text.ToString(), MimeTypes.PlainText);
    }
}

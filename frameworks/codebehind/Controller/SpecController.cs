using CodeBehind;

// /spec, the compliance route (site/content/docs/test-profiles/compliance/):
// what Http11Probe needs from one route. A CodeBehind page like every other
// endpoint (wwwroot/spec/Default.aspx), so it goes through the same Kestrel
// parser and middleware as the benchmarked routes. A page answers every
// method; the controller tells them apart.
public partial class SpecController : CodeBehindController
{
    public async Task PageLoad(HttpContext context)
    {
        var request = context.Request;

        if (HttpMethods.IsPost(request.Method))
        {
            // The same echo as /echo: the bytes that arrived go back unchanged.
            using var ms = new MemoryStream();
            await request.Body.CopyToAsync(ms);
            var bytes = ms.ToArray();

            context.Response.ContentType = "application/octet-stream";
            context.Response.ContentLength = bytes.Length;
            await context.Response.Body.WriteAsync(bytes);
        }
        else if (HttpMethods.IsOptions(request.Method))
        {
            // A body, if one is sent, is read and discarded.
            await request.Body.CopyToAsync(Stream.Null);
            context.Response.Headers.Allow = "GET, HEAD, POST, OPTIONS";
            context.Response.ContentLength = 0;
        }
        else if (HttpMethods.IsGet(request.Method) || HttpMethods.IsHead(request.Method))
        {
            // A fixed body of at least five bytes - h2spec skips a flow-control
            // test below that. Kestrel drops the body itself on HEAD.
            context.Response.ContentType = "text/plain";
            Write("spec ok");
        }
        else
        {
            context.Response.StatusCode = StatusCodes.Status405MethodNotAllowed;
            context.Response.Headers.Allow = "GET, HEAD, POST, OPTIONS";
        }
    }
}

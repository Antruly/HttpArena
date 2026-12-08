using CodeBehind;
using System.Text;

// /spec/headers: every request header as Kestrel stored it, one "Name: Value"
// line each. The probe's normalization tests read this back to see what became
// of a malformed header name. A body is read and discarded.
public partial class SpecHeadersController : CodeBehindController
{
    public async Task PageLoad(HttpContext context)
    {
        await context.Request.Body.CopyToAsync(Stream.Null);

        var text = new StringBuilder();

        foreach (var (name, values) in context.Request.Headers)
            foreach (var value in values)
                text.Append(name).Append(": ").Append(value).Append('\n');

        context.Response.ContentType = "text/plain";
        Write(text.ToString());
    }
}

using System.Text;

using Carter;

using Microsoft.AspNetCore.Http;
using Microsoft.AspNetCore.Routing;

namespace HttpArena.Carter;

/// /spec, the compliance route (site/content/docs/test-profiles/compliance/):
/// what Http11Probe needs from one route. A module of its own, discovered by
/// MapCarter() like the benchmark module, so it goes through the same Kestrel
/// parser, routing and middleware as the benchmarked routes.
public sealed class SpecModule : ICarterModule
{
    public void AddRoutes(IEndpointRouteBuilder app)
    {
        // A fixed body of at least five bytes - h2spec skips a flow-control
        // test below that. Kestrel drops the body itself on HEAD.
        app.MapMethods("/spec", ["GET", "HEAD"], () => Results.Text("spec ok", "text/plain"));
        app.MapMethods("/spec", ["OPTIONS"], Options);
        app.MapPost("/spec", Handlers.EchoBody);
        app.MapMethods("/spec/headers", ["GET", "POST"], Headers);
    }

    private static async Task Options(HttpContext ctx)
    {
        await ctx.Request.Body.CopyToAsync(Stream.Null);
        ctx.Response.Headers.Allow = "GET, HEAD, POST, OPTIONS";
        ctx.Response.ContentLength = 0;
    }

    /// Every request header as Kestrel stored it, one "Name: Value" line each.
    /// The probe's normalization tests read this back to see what became of a
    /// malformed header name. A body is read and discarded.
    private static async Task Headers(HttpContext ctx)
    {
        await ctx.Request.Body.CopyToAsync(Stream.Null);

        var text = new StringBuilder();

        foreach (var (name, values) in ctx.Request.Headers)
        {
            foreach (var value in values)
            {
                text.Append(name).Append(": ").Append(value).Append('\n');
            }
        }

        ctx.Response.ContentType = "text/plain";
        await ctx.Response.WriteAsync(text.ToString());
    }
}

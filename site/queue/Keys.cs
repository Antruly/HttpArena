// api/ops/ is for HttpArena's workflows only: the X-Queue-Key header has to be the secret
// QUEUE_KEY. Without the secret set, nothing gets in.
//
// The key only lets a caller change the queue. What a job runs is fixed when a maintainer
// approves it on GitHub, which signs it with a key this lambda never sees; the queue workflow
// checks that signature before it starts anything. So whoever holds QUEUE_KEY can reorder or
// empty the queue, but cannot make the bench host run something nobody approved.

using System.Security.Cryptography;

using GenHTTP.Api.Content.Authentication;

/// <summary>Who an accepted key belongs to.</summary>
public sealed record Workflow(string DisplayName, string[] Roles) : IUser;

public static class Keys
{
    private static readonly Workflow Caller = new("httparena-workflows", []);

    public static async ValueTask<IUser> AuthenticateAsync(string given)
    {
        // read per request, so that a new key takes effect without a deploy
        if (string.IsNullOrEmpty(given) || !await Secret.ExistsAsync("QUEUE_KEY"))
        {
            return null;
        }

        var expected = SHA256.HashData(Encoding.UTF8.GetBytes(await Secret.ReadAsync("QUEUE_KEY")));
        var actual = SHA256.HashData(Encoding.UTF8.GetBytes(given));

        return CryptographicOperations.FixedTimeEquals(expected, actual) ? Caller : null;
    }
}

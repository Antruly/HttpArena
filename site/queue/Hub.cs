// Everybody listening on events: every browser with the page open gets a Listener, a queue of
// one "something changed" the queue drops a signal into whenever a job moves. The stream then
// sends the whole snapshot again, so a signal missed or merged with the next does no harm.

using System.Threading.Channels;

public sealed class Hub
{
    private readonly List<Listener> _listeners = [];

    private readonly object _lock = new();

    public Listener Listen()
    {
        var listener = new Listener(this);

        lock (_lock)
        {
            _listeners.Add(listener);
        }

        return listener;
    }

    internal void Forget(Listener listener)
    {
        lock (_lock)
        {
            _listeners.Remove(listener);
        }
    }

    public void Tell()
    {
        Listener[] listeners;

        lock (_lock)
        {
            listeners = [.. _listeners];
        }

        foreach (var listener in listeners)
        {
            listener.Post();
        }
    }
}

public sealed class Listener(Hub hub) : IDisposable
{
    // one pending signal is all it takes: the stream sends the whole snapshot
    private readonly Channel<bool> _signals = Channel.CreateBounded<bool>(
        new BoundedChannelOptions(1) { FullMode = BoundedChannelFullMode.DropOldest });

    internal void Post() => _signals.Writer.TryWrite(true);

    /// <summary>Whether something changed before the patience ran out.</summary>
    public async Task<bool> ChangedAsync(TimeSpan patience)
    {
        using var timeout = new CancellationTokenSource(patience);

        try
        {
            return await _signals.Reader.ReadAsync(timeout.Token);
        }
        catch (OperationCanceledException)
        {
            return false;
        }
    }

    public void Dispose() => hub.Forget(this);
}

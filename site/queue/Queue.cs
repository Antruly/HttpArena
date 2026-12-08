// The queue's operations. The workflows call them through api/ops/ as a job goes along, and
// maintainers through the same routes from the page, with the key:
//
//   queued       registered from a PR comment, with the commit, the entries and GitHub's signature
//   dispatched   claimed by the queue workflow, which started benchmark-pr.yml for it
//   running      the run's benchmark job is on the bench host
//   done failed cancelled            how it ended
//   rejected superseded              refused (its signature did not verify), or replaced by a newer
//                                    request for the same run
//
// Maintainers can cancel a job (one on the bench host is cancelled on GitHub by queue.yml), move
// it up or down, pin it to the front, and let it off its fair-share wait.
//
// Every change goes through one writer at a time (_write), so a claim cannot hand out a job twice
// or start one while another is on the bench host, whatever runs alongside it. Each change tells
// everybody listening on events (Hub.cs).
//
// What the snapshot shows comes from the records and the learned timings each time it is
// computed - nothing about the order is stored but what maintainers set - and a snapshot is kept
// for a few seconds for the browsers that ask at the same moment.

using System.Text.RegularExpressions;

public sealed class BenchQueue
{
    private static readonly string[] Commands = ["benchmark", "benchmark-multiple", "benchmark-test", "spec", "resilience"];

    private static readonly string[] Open = ["queued", "dispatched", "running"];

    private const string DefaultWhitelist = "MDA2AV";

    private static readonly Regex Id = new("^[23456789abcdefghjkmnpqrstuvwxyz]{6,12}$");

    private static readonly Regex Name = new("^[A-Za-z0-9._-]{1,64}$");

    private static readonly Regex Login = new(@"^[A-Za-z0-9-]{1,39}(\[bot\])?$");

    private static readonly Regex Hex40 = new("^[0-9a-f]{40}$");

    private static readonly Regex Hex64 = new("^[0-9a-f]{64}$");

    private static readonly Regex Word = new("^[A-Za-z_-]{0,32}$");

    private readonly SemaphoreSlim _write = new(1, 1);

    private readonly Hub _hub = new();

    private readonly SemaphoreSlim _compute = new(1, 1);

    private Snapshot _snapshot;

    private DateTime _computed;

    private long _version, _snapshotVersion = -1;

    public Listener Listen() => _hub.Listen();

    // ── what anybody reads ──────────────────────────────────────────────────────────────

    public async ValueTask<Snapshot> SnapshotAsync()
    {
        // one computation at a time; whoever waited gets the one just made
        await _compute.WaitAsync();

        try
        {
            var version = Interlocked.Read(ref _version);

            if (_snapshot != null && _snapshotVersion == version && DateTime.UtcNow - _computed < TimeSpan.FromSeconds(15))
            {
                return _snapshot;
            }

            await using var db = new QueueContext(await Database.GetConnectionAsync());

            _snapshot = await ComputeAsync(db, DateTime.UtcNow);
            _computed = DateTime.UtcNow;
            _snapshotVersion = version;

            return _snapshot;
        }
        finally
        {
            _compute.Release();
        }
    }

    public async ValueTask<JobView> JobAsync(string id)
    {
        var snapshot = await SnapshotAsync();

        var view = snapshot.Active.Concat(snapshot.Queue).Concat(snapshot.Recent).FirstOrDefault(j => j.Id == id);

        if (view != null)
        {
            return view;
        }

        await using var db = new QueueContext(await Database.GetConnectionAsync());

        var job = await db.Jobs.AsNoTracking().FirstOrDefaultAsync(j => j.Id == id)
                  ?? throw new ProviderException(ResponseStatus.NotFound, "There is no job with that id.");

        var units = Units.Read(job.Units);
        var (estimate, estimated) = new Estimator(await LearnedAsync(db)).Job(job, units);

        return View(job, units, estimate, estimated, await WhitelistAsync(db));
    }

    // ── what the workflows do, behind the key ────────────────────────────────────────────────

    public async ValueTask<Placed> RegisterAsync(Registration r)
    {
        if (r == null || !Id.IsMatch(r.Id ?? "") || r.Pr <= 0 || r.Pr > 10_000_000 || !Commands.Contains(r.Command))
        {
            throw Bad("A request needs its id, the pull request and a command (" + string.Join(", ", Commands) + ").");
        }

        if (!Login.IsMatch(r.Requester ?? "") || !Frameworks(r.Framework) || !Profiles(r.Profile) ||
            !(string.IsNullOrEmpty(r.Compare) || Name.IsMatch(r.Compare)))
        {
            throw Bad("The requester, entries, tests or comparison are not names this queue takes.");
        }

        if (!Hex40.IsMatch(r.Sha ?? "") || !Hex64.IsMatch(r.Signature ?? "") || r.Units == null || r.Units.Count > 1000 ||
            r.Units.Any(u => u == null || !Name.IsMatch(u.Framework ?? "") || !Word.IsMatch(u.Type ?? "") ||
                             u.Profiles == null || u.Profiles.Count > 64 || u.Profiles.Any(p => !Name.IsMatch(p ?? "")) ||
                             !(u.Cooldown >= 0 && u.Cooldown <= 86400)))
        {
            throw Bad("A request needs its commit, its entries with their tests, and its signature.");
        }

        var now = DateTime.UtcNow;

        var job = new Job
        {
            Id = r.Id,
            State = "queued",
            Pr = r.Pr,
            PrTitle = Clip(r.PrTitle, 300),
            PrAuthor = Login.IsMatch(r.PrAuthor ?? "") ? r.PrAuthor : "",
            Requester = r.Requester,
            Command = r.Command,
            Framework = r.Framework,
            Profile = r.Profile ?? "",
            Save = r.Save,
            Compare = r.Compare ?? "",
            SpecOnly = r.SpecOnly,
            ResilienceOnly = r.ResilienceOnly,
            Sha = r.Sha,
            Units = Units.Write(r.Units),
            Signature = r.Signature,
            CommentUrl = GitHubUrl(r.CommentUrl),
            RequestUrl = GitHubUrl(r.RequestUrl),
            RequestedAt = now,
            ApprovedAt = now
        };

        var replaced = 0;

        await WriteAsync(async db =>
        {
            if (await db.Jobs.AnyAsync(j => j.Id == job.Id))
            {
                throw new ProviderException(ResponseStatus.Conflict, "There is a job with that id already.");
            }

            // the same run asked for again: the newest request measures the newest commit
            var older = await db.Jobs.Where(j => j.State == "queued" && j.Pr == job.Pr && j.Command == job.Command &&
                                                 j.Framework == job.Framework && j.Profile == job.Profile && j.Save == job.Save &&
                                                 j.Compare == job.Compare && j.SpecOnly == job.SpecOnly && j.ResilienceOnly == job.ResilienceOnly)
                                     .ToListAsync();

            foreach (var o in older)
            {
                o.State = "superseded";
                o.FinishedAt = now;
                o.Note = $"Replaced by {job.Id}, asked for later for the same run.";
            }

            replaced = older.Count;

            db.Jobs.Add(job);
            await db.SaveChangesAsync();
        });

        var snapshot = await SnapshotAsync();
        var placed = snapshot.Queue.FirstOrDefault(j => j.Id == job.Id);

        return new Placed(job.Id, placed?.Position, placed?.EtaStart, placed?.EstimateSeconds ?? 0, placed?.PenaltyHours ?? 0,
                          replaced, snapshot.Runner.Paused);
    }

    public async ValueTask<Claim> ClaimAsync()
    {
        Claim claim = null;

        await WriteAsync(async db =>
        {
            if (await PausedAsync(db))
            {
                claim = new Claim(null, "paused");
                return;
            }

            if (await db.Jobs.AnyAsync(j => j.State == "dispatched" || j.State == "running"))
            {
                claim = new Claim(null, "busy");
                return;
            }

            var now = DateTime.UtcNow;
            var plan = Planner.Make(await RelevantAsync(db, now), new Estimator(await LearnedAsync(db)), now, await WhitelistAsync(db));

            if (plan.Queue.Count == 0)
            {
                claim = new Claim(null, "empty");
                return;
            }

            var job = await Find(db, plan.Queue[0].Job.Id);

            job.State = "dispatched";
            job.DispatchedAt = now;

            await db.SaveChangesAsync();

            claim = new Claim(new JobSpec(job.Id, job.Pr, job.Sha, job.Framework, job.Profile, job.Save, job.Compare,
                                          job.SpecOnly, job.ResilienceOnly, job.Signature), "claimed");
        });

        return claim;
    }

    public ValueTask DispatchedAsync(string id, Dispatch d) => WriteAsync(async db =>
    {
        var job = await Find(db, id);

        if (job.State is not ("dispatched" or "running"))
        {
            throw new ProviderException(ResponseStatus.Conflict, $"The job is {job.State}, not dispatched.");
        }

        job.RunId = d?.RunId;
        job.RunUrl = GitHubUrl(d?.RunUrl);

        await db.SaveChangesAsync();
    });

    /// <summary>Back in line - the dispatch failed, or the run never got to the bench host.</summary>
    public ValueTask RequeueAsync(string id, Reason reason) => WriteAsync(async db =>
    {
        var job = await Find(db, id);

        if (job.State is not ("dispatched" or "running"))
        {
            throw new ProviderException(ResponseStatus.Conflict, $"The job is {job.State}, not dispatched.");
        }

        job.State = "queued";
        job.DispatchedAt = null;
        job.StartedAt = null;
        job.RunId = null;
        job.RunUrl = "";
        job.Note = Clip(reason?.Note, 300);

        await db.SaveChangesAsync();
    });

    public ValueTask StartAsync(string id, Start s) => WriteAsync(async db =>
    {
        var job = await Find(db, id);

        if (job.State == "running")
        {
            return;
        }

        if (job.State != "dispatched")
        {
            throw new ProviderException(ResponseStatus.Conflict, $"The job is {job.State}, not dispatched.");
        }

        job.State = "running";
        job.StartedAt = Past(s?.StartedAt) ?? DateTime.UtcNow;

        await db.SaveChangesAsync();
    });

    public ValueTask FinishAsync(string id, Finish f) => WriteAsync(async db =>
    {
        var job = await Find(db, id);

        if (job.State is not ("dispatched" or "running"))
        {
            throw new ProviderException(ResponseStatus.Conflict, $"The job is {job.State}, not on the bench host.");
        }

        var now = DateTime.UtcNow;

        job.Conclusion = Clip(f?.Conclusion, 32);
        job.State = job.Conclusion switch
        {
            "success" => "done",
            "cancelled" => "cancelled",
            "rejected" => "rejected",
            _ => "failed"
        };
        job.StartedAt = Past(f?.StartedAt) ?? job.StartedAt;
        job.FinishedAt = Past(f?.FinishedAt) ?? now;
        job.Note = Clip(string.IsNullOrEmpty(f?.Note) && job.CancelRequested ? "Cancelled by a maintainer." : f?.Note, 300);

        if (job.StartedAt > job.FinishedAt)
        {
            job.StartedAt = job.FinishedAt;
        }

        await LearnAsync(db, f?.Timings);
        await db.SaveChangesAsync();
    });

    /// <summary>Timings without a job: what the repository's logs held before the queue existed.</summary>
    public async ValueTask<Learned> TimingsAsync(TimingBatch batch)
    {
        var learned = 0;

        await WriteAsync(async db =>
        {
            learned = await LearnAsync(db, batch?.Timings);
            await db.SaveChangesAsync();
        });

        return new Learned(learned, await CountTimingsAsync());
    }

    public ValueTask SetRunnerAsync(RunnerState state) => WriteAsync(async db =>
    {
        await SetAsync(db, "paused", state?.Paused == true ? "true" : "false");
        await SetAsync(db, "last_seen", DateTime.UtcNow.ToString("O"));
        await db.SaveChangesAsync();
    });

    public async ValueTask<Current> CurrentAsync()
    {
        await using var db = new QueueContext(await Database.GetConnectionAsync());

        var active = await db.Jobs.AsNoTracking().Where(j => j.State == "dispatched" || j.State == "running").ToListAsync();

        return new Current(await PausedAsync(db),
                           active.OrderBy(j => j.DispatchedAt)
                                 .Select(j => new ActiveJob(j.Id, j.State, j.RunId, j.RunUrl, j.DispatchedAt, j.StartedAt, j.CancelRequested))
                                 .ToList());
    }

    // ── what maintainers do, with the key ───────────────────────────────────────────────

    /// <summary>A waiting job leaves the queue; one on the bench host is cancelled on GitHub by queue.yml.</summary>
    public ValueTask CancelAsync(string id, Reason reason) => WriteAsync(async db =>
    {
        var job = await Find(db, id);

        switch (job.State)
        {
            case "queued":
                job.State = "cancelled";
                job.FinishedAt = DateTime.UtcNow;
                job.Note = Clip(string.IsNullOrEmpty(reason?.Note) ? "Cancelled by a maintainer." : reason.Note, 300);
                break;

            case "dispatched" or "running":
                job.CancelRequested = true;
                break;

            default:
                throw new ProviderException(ResponseStatus.Conflict, $"The job is {job.State} already.");
        }

        await db.SaveChangesAsync();
    });

    /// <summary>Pins a waiting job to the front, or lets it go back to its place.</summary>
    public ValueTask PinAsync(string id, Toggle toggle) => Waiting(id, job => job.BumpedAt = toggle?.On == false ? null : DateTime.UtcNow);

    /// <summary>Lets a waiting job off its fair-share wait, or puts it back.</summary>
    public ValueTask WaiveAsync(string id, Toggle toggle) => Waiting(id, job => job.Waived = toggle?.On != false);

    /// <summary>
    /// Moves a waiting job one place up or down, by shifting its time to halfway between the two
    /// it goes between - not past a pinned job, which only unpinning moves.
    /// </summary>
    public ValueTask MoveAsync(string id, Move move) => WriteAsync(async db =>
    {
        var job = await Find(db, id);

        if (job.State != "queued")
        {
            throw new ProviderException(ResponseStatus.Conflict, $"Only a waiting job moves; this one is {job.State}.");
        }

        if (job.BumpedAt != null)
        {
            throw new ProviderException(ResponseStatus.Conflict, "A pinned job stays at the front; unpin it first.");
        }

        var up = move?.Direction switch
        {
            "up" => true,
            "down" => false,
            _ => throw Bad("Move up or down.")
        };

        var now = DateTime.UtcNow;
        var order = Planner.Make(await RelevantAsync(db, now), new Estimator(await LearnedAsync(db)), now, await WhitelistAsync(db)).Queue;
        var at = order.FindIndex(p => p.Job.Id == id);

        DateTime Key(int i) => order[i].Key;
        bool Pinned(int i) => order[i].Job.BumpedAt != null;

        DateTime target;

        if (up)
        {
            if (at <= 0 || Pinned(at - 1))
            {
                return;
            }

            var before = at >= 2 && !Pinned(at - 2) ? Key(at - 2) : Key(at - 1).AddHours(-2);
            target = Middle(before, Key(at - 1));
        }
        else
        {
            if (at < 0 || at == order.Count - 1)
            {
                return;
            }

            var after = at + 2 < order.Count ? Key(at + 2) : Key(at + 1).AddHours(2);
            target = Middle(Key(at + 1), after);
        }

        job.OffsetHours += (target - Key(at)).TotalHours;

        await db.SaveChangesAsync();
    });

    public async ValueTask<Whitelist> GetWhitelistAsync()
    {
        await using var db = new QueueContext(await Database.GetConnectionAsync());

        return new Whitelist([.. (await WhitelistAsync(db)).Order(StringComparer.OrdinalIgnoreCase)]);
    }

    public async ValueTask<Whitelist> SetWhitelistAsync(Whitelist list)
    {
        var logins = (list?.Logins ?? []).Select(l => (l ?? "").Trim().TrimStart('@')).Where(l => l.Length > 0).Distinct(StringComparer.OrdinalIgnoreCase).ToList();

        if (logins.Count > 200 || logins.Any(l => !Login.IsMatch(l)))
        {
            throw Bad("The whitelist takes GitHub user names, at most 200.");
        }

        await WriteAsync(async db =>
        {
            await SetAsync(db, "whitelist", string.Join(",", logins));
            await db.SaveChangesAsync();
        });

        return await GetWhitelistAsync();
    }

    // ── the snapshot ────────────────────────────────────────────────────────────────────

    private static async Task<Snapshot> ComputeAsync(QueueContext db, DateTime now)
    {
        var jobs = await RelevantAsync(db, now);
        var whitelist = await WhitelistAsync(db);
        var estimator = new Estimator(await LearnedAsync(db));
        var plan = Planner.Make(jobs, estimator, now, whitelist);

        var paused = await PausedAsync(db);
        var lastSeen = await GetAsync(db, "last_seen");

        var active = plan.Running.Select(a => View(a.Job, a.Units, a.Estimate, a.Estimated, whitelist) with { EtaEnd = a.EtaEnd }).ToList();

        var queue = plan.Queue.Select(p => View(p.Job, p.Units, p.Estimate, p.Estimated, whitelist) with
        {
            Position = p.Position,
            EtaStart = p.EtaStart,
            EtaEnd = p.EtaEnd,
            Key = p.Job.BumpedAt == null ? p.Key : null,
            CreditHours = Math.Round(p.Credit, 2),
            UsageHours = Math.Round(p.Used, 2),
            AheadHours = Math.Round(p.Ahead, 2),
            PenaltyHours = Math.Round(p.Penalty, 2)
        }).ToList();

        var recent = jobs.Where(j => !Open.Contains(j.State) && j.FinishedAt != null)
                         .OrderByDescending(j => j.FinishedAt)
                         .Take(40)
                         .Select(j =>
                         {
                             var units = Units.Read(j.Units);
                             var (estimate, estimated) = estimator.Job(j, units);
                             return View(j, units, estimate, estimated, whitelist);
                         })
                         .ToList();

        var usage = plan.Usage.Where(u => u.Value.Hours > 0)
                        .OrderByDescending(u => u.Value.Decayed)
                        .Take(12)
                        .Select(u => new UsageView(u.Key, Math.Round(u.Value.Hours, 2), Math.Round(u.Value.Decayed, 2), u.Value.Runs))
                        .ToList();

        var state = paused ? "paused"
                  : plan.Running.Any(a => a.Job.State == "running") ? "running"
                  : plan.Running.Count > 0 ? "starting"
                  : "idle";

        var day = now.AddDays(-1);

        var busy = jobs.Where(j => j.StartedAt != null && (j.FinishedAt ?? now) > day)
                       .Sum(j => ((j.FinishedAt ?? now) - (j.StartedAt.Value < day ? day : j.StartedAt.Value)).TotalSeconds);

        var totals = new Totals(queue.Count, Math.Round(plan.Queue.Sum(p => p.Estimate)),
                                jobs.Count(j => j.FinishedAt > day && j.StartedAt != null && !Open.Contains(j.State)),
                                Math.Round(Math.Max(0, busy)));

        return new Snapshot(now, new RunnerView(state, paused, lastSeen == null ? null : Parse(lastSeen)),
                            active, queue, recent, usage, Planner.Describe(whitelist), totals);
    }

    private static JobView View(Job j, List<Unit> units, double estimate, bool estimated, ISet<string> whitelist)
    {
        var entries = units.Count > 0
                    ? units.Select(u => new EntryView(u.Framework, u.Type)).ToList()
                    : j.Framework == "all" ? [] : j.Framework.Split(',', StringSplitOptions.RemoveEmptyEntries).Select(n => new EntryView(n, "")).ToList();

        var tests = units.Count > 0 ? units.Sum(u => u.Profiles.Count) : 0;

        return new JobView(j.Id, j.State, j.Pr, j.PrTitle, j.PrAuthor, j.Requester, !Planner.Charged(j, whitelist), j.Command,
                           j.Framework, j.Profile, j.Save, j.Compare, j.SpecOnly, j.ResilienceOnly, entries, tests,
                           j.Sha.Length >= 7 ? j.Sha[..7] : "", j.RequestedAt, j.DispatchedAt, j.StartedAt, j.FinishedAt,
                           j.Conclusion, j.RunUrl, j.CommentUrl, Math.Round(estimate), estimated,
                           null, null, null, null, 0, 0, 0, 0, Math.Round(j.OffsetHours, 6), j.Waived, j.BumpedAt != null,
                           j.CancelRequested, j.Note);
    }

    // ── helpers ─────────────────────────────────────────────────────────────────────────

    private async ValueTask WriteAsync(Func<QueueContext, Task> work)
    {
        await _write.WaitAsync();

        try
        {
            await using var db = new QueueContext(await Database.GetConnectionAsync());

            await work(db);
        }
        finally
        {
            _write.Release();
        }

        Interlocked.Increment(ref _version);
        _hub.Tell();
    }

    private ValueTask Waiting(string id, Action<Job> change) => WriteAsync(async db =>
    {
        var job = await Find(db, id);

        if (job.State != "queued")
        {
            throw new ProviderException(ResponseStatus.Conflict, $"Only a waiting job changes; this one is {job.State}.");
        }

        change(job);

        await db.SaveChangesAsync();
    });

    /// <summary>Open jobs, and those that ended inside the usage window.</summary>
    private static async Task<List<Job>> RelevantAsync(QueueContext db, DateTime now)
    {
        var since = now.AddDays(-Planner.WindowDays);

        return await db.Jobs.AsNoTracking()
                       .Where(j => j.State == "queued" || j.State == "dispatched" || j.State == "running" || j.FinishedAt >= since)
                       .ToListAsync();
    }

    private static async Task<HashSet<string>> WhitelistAsync(QueueContext db)
    {
        var stored = await GetAsync(db, "whitelist") ?? DefaultWhitelist;

        return new HashSet<string>(stored.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries),
                                   StringComparer.OrdinalIgnoreCase);
    }

    private static async Task<Dictionary<string, double>> LearnedAsync(QueueContext db)
        => await db.Timings.AsNoTracking().ToDictionaryAsync(t => t.Key, t => t.Seconds);

    private static async Task<int> CountTimingsAsync()
    {
        await using var db = new QueueContext(await Database.GetConnectionAsync());

        return await db.Timings.CountAsync();
    }

    /// <summary>
    /// Blends each sample into what is known: quickly for one entry (its last runs matter most),
    /// slowly across all of them. Returns how many samples were taken.
    /// </summary>
    private static async Task<int> LearnAsync(QueueContext db, List<TimingSample> samples)
    {
        if (samples == null)
        {
            return 0;
        }

        var taken = 0;

        foreach (var s in samples.Take(20_000))
        {
            var key = s?.Kind switch
            {
                "profile" when Name.IsMatch(s.Profile ?? "") => s.Profile,
                "build" => "@build",
                "spec" => "@spec",
                "resilience" => "@resilience",
                "job" => "@job",
                _ => null
            };

            if (key == null || !(s.Seconds > 0 && s.Seconds <= 2 * 86400))
            {
                continue;
            }

            if (key != "@job" && Name.IsMatch(s.Framework ?? ""))
            {
                await BlendAsync(db, s.Framework + "|" + key, s.Seconds, 0.5);
            }

            await BlendAsync(db, "*|" + key, s.Seconds, 0.2);

            taken++;
        }

        return taken;
    }

    private static async Task BlendAsync(QueueContext db, string key, double seconds, double weight)
    {
        // FindAsync sees rows added earlier in this batch too
        var timing = await db.Timings.FindAsync(key);

        if (timing == null)
        {
            db.Timings.Add(new Timing { Key = key, Seconds = seconds, Samples = 1, UpdatedAt = DateTime.UtcNow });
            return;
        }

        timing.Seconds += weight * (seconds - timing.Seconds);
        timing.Samples++;
        timing.UpdatedAt = DateTime.UtcNow;
    }

    private static async Task<bool> PausedAsync(QueueContext db) => await GetAsync(db, "paused") == "true";

    private static async Task<string> GetAsync(QueueContext db, string name)
        => (await db.Settings.AsNoTracking().FirstOrDefaultAsync(s => s.Name == name))?.Value;

    private static async Task SetAsync(QueueContext db, string name, string value)
    {
        var setting = await db.Settings.FindAsync(name);

        if (setting == null)
        {
            db.Settings.Add(new Setting { Name = name, Value = value });
        }
        else
        {
            setting.Value = value;
        }
    }

    private static async Task<Job> Find(QueueContext db, string id)
        => await db.Jobs.FindAsync(id ?? "") ?? throw new ProviderException(ResponseStatus.NotFound, "There is no job with that id.");

    private static DateTime Middle(DateTime a, DateTime b)
    {
        var middle = a + (b - a) / 2;

        // two jobs at the same time: a minute is enough to tell them apart
        return middle == b ? (a <= b ? b.AddMinutes(-1) : b.AddMinutes(1)) : middle;
    }

    private static bool Frameworks(string value)
        => value == "all" || (!string.IsNullOrEmpty(value) && value.Length <= 8000 && value.Split(',').All(Name.IsMatch));

    private static bool Profiles(string value)
        => string.IsNullOrEmpty(value) || (value.Length <= 2000 && value.Split(',').All(Name.IsMatch));

    private static string GitHubUrl(string url)
        => url != null && url.Length <= 300 && url.StartsWith("https://github.com/", StringComparison.Ordinal) && !url.Any(char.IsWhiteSpace) ? url : "";

    private static string Clip(string text, int length)
    {
        text = (text ?? "").Trim();

        return text.Length <= length ? text : text[..length];
    }

    /// <summary>A time from a workflow, as long as it is not in the future (clocks differ a little).</summary>
    private static DateTime? Past(DateTime? value)
    {
        if (value == null)
        {
            return null;
        }

        var utc = value.Value.ToUniversalTime();
        var now = DateTime.UtcNow;

        return utc > now ? now : utc;
    }

    private static DateTime? Parse(string value)
        => DateTime.TryParse(value, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var at) ? at.ToUniversalTime() : null;

    private static ProviderException Bad(string message) => new(ResponseStatus.BadRequest, message);
}

// What goes in and out: the bodies HttpArena's workflows and its maintainers send to api/ops/,
// and what anybody reads from api/ and events. JSON in camel case both ways.

/// <summary>
/// A request as a PR comment made it, queued at once: the commit at that moment, the entries
/// and tests it runs, and the signature GitHub made over all of it with a key this lambda never
/// has. The id is the workflow's, since the signature covers it.
/// </summary>
public record Registration(string Id, int Pr, string PrTitle, string PrAuthor, string Requester, string Command,
                           string Framework, string Profile, bool Save, string Compare, bool SpecOnly, bool ResilienceOnly,
                           string Sha, List<Unit> Units, string Signature, string CommentUrl, string RequestUrl);

/// <summary>One entry a job runs: its type (flagship, emerging, ...) and the tests it will run.</summary>
/// <param name="Spec">whether it lists compliance suites, which a full run also runs</param>
/// <param name="Resilience">whether it opted into the resilience suite</param>
/// <param name="Cooldown">seconds benchmark.sh will spend cooling the CPU between its tests and runs</param>
public record Unit(string Framework, string Type, List<string> Profiles, bool Spec, bool Resilience, double Cooldown);

/// <summary>Where a job landed in the queue.</summary>
public record Placed(string Id, int? Position, DateTime? EtaStart, double EstimateSeconds, double PenaltyHours,
                     int Replaced, bool Paused);

/// <summary>What benchmark-pr.yml is dispatched with, and the signature it is checked against.</summary>
public record JobSpec(string Id, int Pr, string Sha, string Framework, string Profile, bool Save, string Compare,
                      bool SpecOnly, bool ResilienceOnly, string Signature);

/// <summary>The next job to dispatch, or why there is none: busy, paused or empty.</summary>
public record Claim(JobSpec Job, string Reason);

public record Dispatch(long? RunId, string RunUrl);

public record Start(DateTime? StartedAt);

/// <param name="Conclusion">GitHub's: success, failure, cancelled, timed_out - or rejected</param>
public record Finish(string Conclusion, DateTime? StartedAt, DateTime? FinishedAt, List<TimingSample> Timings, string Note);

/// <param name="Kind">profile, build, spec, resilience or job</param>
public record TimingSample(string Framework, string Kind, string Profile, double Seconds);

public record TimingBatch(List<TimingSample> Timings);

public record Learned(int Samples, int Keys);

public record Reason(string Note);

/// <summary>A maintainer's switch: pin to the front, or let off the fair-share wait.</summary>
public record Toggle(bool On);

/// <param name="Direction">up or down, one place</param>
public record Move(string Direction);

/// <summary>GitHub users whose runs are never charged or delayed for fair share.</summary>
public record Whitelist(List<string> Logins);

public record RunnerState(bool Paused);

/// <summary>For the workflow: whether the queue holds, and the jobs it thinks are on the bench host.</summary>
public record Current(bool Paused, List<ActiveJob> Active);

public record ActiveJob(string Id, string State, long? RunId, string RunUrl, DateTime? DispatchedAt, DateTime? StartedAt,
                        bool CancelRequested);

// ── what anybody reads ──────────────────────────────────────────────────────────────────────

public record Snapshot(DateTime Now, RunnerView Runner, List<JobView> Active, List<JobView> Queue,
                       List<JobView> Recent, List<UsageView> Usage, Rules Rules, Totals Totals);

/// <param name="State">running, starting, idle or paused</param>
/// <param name="LastSeen">when the workflow last looked in</param>
public record RunnerView(string State, bool Paused, DateTime? LastSeen);

public record EntryView(string Name, string Type);

/// <param name="Unlimited">never charged or delayed for fair share: a compliance or resilience run, or a whitelisted requester</param>
/// <param name="Key">the time its place in the queue is decided by</param>
public record JobView(string Id, string State, int Pr, string PrTitle, string PrAuthor, string Requester, bool Unlimited,
                      string Command, string Framework, string Profile, bool Save, string Compare, bool SpecOnly,
                      bool ResilienceOnly, List<EntryView> Entries, int Tests, string Sha,
                      DateTime RequestedAt, DateTime? DispatchedAt, DateTime? StartedAt, DateTime? FinishedAt,
                      string Conclusion, string RunUrl, string CommentUrl, double EstimateSeconds, bool Estimated,
                      int? Position, DateTime? EtaStart, DateTime? EtaEnd, DateTime? Key,
                      double CreditHours, double UsageHours, double AheadHours, double PenaltyHours,
                      double OffsetHours, bool Waived, bool Bumped, bool CancelRequested, string Note);

/// <summary>How much of the bench host somebody's benchmark runs used lately, as the queue counts it.</summary>
public record UsageView(string Login, double Hours, double DecayedHours, int Runs);

public record Rules(double CreditHours, string[] CreditTypes, double HalfLifeHours, int WindowDays, double PenaltyPerHour,
                    string[] FreeCommands, List<string> Whitelist);

public record Totals(int Queued, double QueuedSeconds, int FinishedDay, double BusySecondsDay);

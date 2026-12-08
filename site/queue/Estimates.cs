// How long a job will hold the bench host: the sum of what each of its entries' tests took
// the last times they ran, learned from the runs' logs (Queue.LearnAsync).
//
//   {entry}|{test}   what this test took for this entry, blended over its runs
//   *|{test}         the same across every entry - for an entry that never ran it
//   Defaults below   the medians of ~95 runs on the bench host (December 2026), until either exists
//
// "@build" is an entry's image build and start before its first test, "@spec" its compliance
// suites, "@resilience" the resilience suite, "@job" a run's own steps around them (checkout,
// comparison, the results comment) and "@settle" the pause benchmark-pr.yml takes between
// two entries.
//
// The learned times leave out the CPU cool-downs benchmark.sh takes between tests and runs
// (scripts/bench_queue.py drops them from the logs); each unit says how long its own will be,
// as the commit it runs has them, and that is added here.

public sealed class Estimator(IReadOnlyDictionary<string, double> learned)
{
    private static readonly Dictionary<string, double> Defaults = new()
    {
        ["baseline"] = 26, ["pipelined"] = 26, ["limited-conn"] = 26,
        ["json-comp"] = 52, ["json-tls"] = 26, ["8gbit"] = 26, ["static-tls"] = 26,
        ["async-db"] = 41, ["fortunes"] = 29,
        ["baseline-h2"] = 52, ["static-h2"] = 52, ["baseline-h2c"] = 74, ["json-h2c"] = 52,
        ["baseline-h3"] = 27, ["static-h3"] = 27,
        ["gateway-64"] = 68, ["gateway-h3"] = 74, ["production-stack"] = 94,
        ["unary-grpc"] = 49, ["unary-grpc-tls"] = 50,
        ["echo-ws"] = 81, ["echo-ws-pipeline"] = 81, ["echo-ws-limited"] = 54,
        ["latency-1m"] = 74, ["latency-10k"] = 75, ["async"] = 44,
        ["connections-5m"] = 400, ["connections-1m-tls"] = 478, ["connections-1m"] = 273,
        ["@build"] = 48, ["@spec"] = 56, ["@resilience"] = 865, ["@job"] = 36, ["@settle"] = 15
    };

    /// <summary>A test nobody has a number for, not even the defaults.</summary>
    private const double Unknown = 60;

    public double Of(string framework, string key)
    {
        if (learned.TryGetValue(framework + "|" + key, out var own))
        {
            return own;
        }

        if (learned.TryGetValue("*|" + key, out var all))
        {
            return all;
        }

        return Defaults.GetValueOrDefault(key, Unknown);
    }

    /// <summary>Seconds the job will take, and whether that comes from its resolved entries (false: a guess).</summary>
    public (double Seconds, bool Estimated) Job(Job job, List<Unit> units)
    {
        if (units.Count == 0)
        {
            return (Guess(job), false);
        }

        var total = Of("*", "@job");

        for (var i = 0; i < units.Count; i++)
        {
            var unit = units[i];

            if (i > 0)
            {
                total += Of("*", "@settle");
            }

            if (job.SpecOnly)
            {
                total += Of(unit.Framework, "@spec");
            }
            else if (job.ResilienceOnly)
            {
                // resilience.sh is a quick no-op for an entry that did not opt in
                total += unit.Resilience ? Of(unit.Framework, "@resilience") : 5;
            }
            else
            {
                total += Of(unit.Framework, "@build") + Math.Max(0, unit.Cooldown);

                foreach (var profile in unit.Profiles)
                {
                    total += Of(unit.Framework, profile);
                }

                // a run over every test also runs the entry's compliance suites
                if (string.IsNullOrEmpty(job.Profile) && unit.Spec)
                {
                    total += Of(unit.Framework, "@spec");
                }
            }
        }

        return (total, true);
    }

    /// <summary>Before approval nothing is resolved yet: about what an entry's full run takes, each.</summary>
    private double Guess(Job job)
    {
        if (job.Framework == "all")
        {
            return 4 * 3600;
        }

        var entries = Math.Max(1, job.Framework.Split(',', StringSplitOptions.RemoveEmptyEntries).Length);

        if (job.SpecOnly)
        {
            return Of("*", "@job") + entries * Of("*", "@spec");
        }

        if (job.ResilienceOnly)
        {
            return Of("*", "@job") + entries * Of("*", "@resilience");
        }

        var perEntry = string.IsNullOrEmpty(job.Profile)
                     ? 25 * 60
                     : Of("*", "@build") + job.Profile.Split(',', StringSplitOptions.RemoveEmptyEntries).Sum(p => Of("*", p));

        return Of("*", "@job") + entries * perEntry;
    }
}

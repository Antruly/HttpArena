// The records: the jobs, what tests took, and the queue's own settings - the tables the
// migration in resources/migrations/ makes. QueueContext only maps them; it makes no schema.
//
// Every call makes a context on a connection of its own (new QueueContext(await
// Database.GetConnectionAsync())) and disposes of it. Times are ISO 8601 text in UTC, which
// sorts as it should and reads well in the editor's view of the database.

using Microsoft.EntityFrameworkCore.Storage.ValueConversion;

/// <summary>One run asked for on a pull request, as the table holds it.</summary>
public sealed class Job
{
    public string Id { get; set; }

    public string State { get; set; }

    public int Pr { get; set; }

    public string PrTitle { get; set; } = "";

    public string PrAuthor { get; set; } = "";

    public string Requester { get; set; } = "";

    public string Association { get; set; } = "";

    public string Command { get; set; } = "";

    public string Framework { get; set; } = "";

    public string Profile { get; set; } = "";

    public bool Save { get; set; }

    public string Compare { get; set; } = "";

    public bool SpecOnly { get; set; }

    public bool ResilienceOnly { get; set; }

    public string CommentUrl { get; set; } = "";

    public string RequestUrl { get; set; } = "";

    public string Units { get; set; } = "[]";

    public string Sha { get; set; } = "";

    public string Signature { get; set; } = "";

    public string Note { get; set; } = "";

    public DateTime RequestedAt { get; set; }

    public DateTime? ApprovedAt { get; set; }

    public DateTime? DispatchedAt { get; set; }

    public DateTime? StartedAt { get; set; }

    public DateTime? FinishedAt { get; set; }

    public DateTime? BumpedAt { get; set; }

    public long? RunId { get; set; }

    public string RunUrl { get; set; } = "";

    public string Conclusion { get; set; } = "";

    /// <summary>Hours a maintainer moved it by: negative is earlier.</summary>
    public double OffsetHours { get; set; }

    /// <summary>A maintainer let it off its fair-share wait.</summary>
    public bool Waived { get; set; }

    /// <summary>A maintainer cancelled it while it was on the bench host; queue.yml cancels the run.</summary>
    public bool CancelRequested { get; set; }
}

/// <summary>What one test (or a build, a run's own overhead) took, blended over the runs seen.</summary>
public sealed class Timing
{
    public string Key { get; set; }

    public double Seconds { get; set; }

    public int Samples { get; set; }

    public DateTime UpdatedAt { get; set; }
}

public sealed class Setting
{
    public string Name { get; set; }

    public string Value { get; set; } = "";
}

/// <summary>The lambda's database, as Entity Framework Core sees it.</summary>
public sealed class QueueContext(DbConnection connection) : DbContext
{
    public DbSet<Job> Jobs => Set<Job>();

    public DbSet<Timing> Timings => Set<Timing>();

    public DbSet<Setting> Settings => Set<Setting>();

    protected override void OnConfiguring(DbContextOptionsBuilder options)
        => options.UseDatabase(connection);

    protected override void OnModelCreating(ModelBuilder model)
    {
        // the columns are snake_case (pr_title), the properties PascalCase (PrTitle); a flag is
        // 0 or 1 and a time ISO 8601 text, as the migration has them. Names that are one word
        // match their column whatever the case, so only the others are named here.
        var utc = new ValueConverter<DateTime, string>(v => Write(v), v => Read(v));
        var flag = new BoolToZeroOneConverter<int>();

        var job = model.Entity<Job>().ToTable("jobs");

        job.HasKey(j => j.Id);
        job.Property(j => j.PrTitle).HasColumnName("pr_title");
        job.Property(j => j.PrAuthor).HasColumnName("pr_author");
        job.Property(j => j.Save).HasConversion(flag);
        job.Property(j => j.SpecOnly).HasColumnName("spec_only").HasConversion(flag);
        job.Property(j => j.ResilienceOnly).HasColumnName("resilience_only").HasConversion(flag);
        job.Property(j => j.CommentUrl).HasColumnName("comment_url");
        job.Property(j => j.RequestUrl).HasColumnName("request_url");
        job.Property(j => j.RequestedAt).HasColumnName("requested_at").HasConversion(utc);
        job.Property(j => j.ApprovedAt).HasColumnName("approved_at").HasConversion(utc);
        job.Property(j => j.DispatchedAt).HasColumnName("dispatched_at").HasConversion(utc);
        job.Property(j => j.StartedAt).HasColumnName("started_at").HasConversion(utc);
        job.Property(j => j.FinishedAt).HasColumnName("finished_at").HasConversion(utc);
        job.Property(j => j.BumpedAt).HasColumnName("bumped_at").HasConversion(utc);
        job.Property(j => j.RunId).HasColumnName("run_id");
        job.Property(j => j.RunUrl).HasColumnName("run_url");
        job.Property(j => j.OffsetHours).HasColumnName("offset_hours");
        job.Property(j => j.Waived).HasConversion(flag);
        job.Property(j => j.CancelRequested).HasColumnName("cancel_requested").HasConversion(flag);

        var timing = model.Entity<Timing>().ToTable("timings");

        timing.HasKey(t => t.Key);
        timing.Property(t => t.UpdatedAt).HasColumnName("updated_at").HasConversion(utc);

        model.Entity<Setting>().ToTable("settings").HasKey(s => s.Name);
    }

    private static string Write(DateTime value) => value.ToUniversalTime().ToString("O", CultureInfo.InvariantCulture);

    private static DateTime Read(string value) => DateTime.Parse(value, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind).ToUniversalTime();
}

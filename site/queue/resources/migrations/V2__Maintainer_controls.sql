-- What maintainers change on the page, with the key: a run moved up or down keeps its shift in
-- offset_hours, a run let off its fair-share wait is waived, and a run on the bench host whose
-- cancel was asked for waits for queue.yml to cancel it on GitHub.

ALTER TABLE jobs ADD COLUMN offset_hours DOUBLE PRECISION NOT NULL DEFAULT 0;

ALTER TABLE jobs ADD COLUMN waived INTEGER NOT NULL DEFAULT 0;

ALTER TABLE jobs ADD COLUMN cancel_requested INTEGER NOT NULL DEFAULT 0;

-- Capacity and exclusion probes run once per claim, including empty polls.
-- Keep completed history out of the running-kind counts and active checks.
CREATE INDEX jobs_running_kind ON jobs (kind) WHERE status = 'running';

-- Phase 2 round 2: the memory and CPUs of a project's app VM, and warnings about a running app.

-- What the user last asked for; null: the default (512 MiB, 1 CPU).
ALTER TABLE projects ADD COLUMN mem_mib int;
ALTER TABLE projects ADD COLUMN vcpus   int;

-- What this deployment's VM got (null for those from before this migration).
ALTER TABLE deployments ADD COLUMN mem_mib int;
ALTER TABLE deployments ADD COLUMN vcpus   int;
-- A problem of a deployment that still runs, e.g. it ran out of memory and was restarted.
ALTER TABLE deployments ADD COLUMN warning text;

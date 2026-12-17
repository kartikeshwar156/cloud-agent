-- Phase 1.5: build step, health checks, workers, machine-readable errors.

-- deployments.status gains 'building' (between provisioning and booting).
ALTER TABLE deployments ADD COLUMN kind       text NOT NULL DEFAULT 'web';  -- web | worker
ALTER TABLE deployments ADD COLUMN error_code text;                         -- see proto::error_code
ALTER TABLE deployments ADD COLUMN build      jsonb;                        -- proto::BuildSummary

-- Build output, pipeline events and the console of failed VMs, kept after the VM is gone.
CREATE TABLE deployment_logs (
    id          bigserial PRIMARY KEY,
    deployment  text NOT NULL REFERENCES deployments(id) ON DELETE CASCADE,
    kind        text NOT NULL,      -- build | runtime | deploy
    at          timestamptz NOT NULL DEFAULT now(),
    line        text NOT NULL,
    workspace   text NOT NULL DEFAULT 'default'
);
CREATE INDEX deployment_logs_idx ON deployment_logs (deployment, kind, id);

-- Every table carries a workspace from now on, so accounts (Phase 6) only add a filter,
-- with no data migration.
ALTER TABLE projects ADD COLUMN workspace text NOT NULL DEFAULT 'default';
ALTER TABLE jobs     ADD COLUMN workspace text NOT NULL DEFAULT 'default';

-- Phase 2 round 2: a persistent disk for a project's app (its databases have their own).
-- At most one per project, so its volume is always '<project>-data'. Backups have no table: the
-- host agent's backup directory is the truth.
CREATE TABLE app_volumes (
    project     text PRIMARY KEY REFERENCES projects(name) ON DELETE CASCADE,
    volume      text NOT NULL UNIQUE,
    mount       text NOT NULL,
    size_mib    int NOT NULL,
    host        text NOT NULL REFERENCES hosts(name),
    workspace   text NOT NULL DEFAULT 'default',
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now()
);

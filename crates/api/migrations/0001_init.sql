-- Control-plane state. Applied automatically by `ca-api` on start (sqlx::migrate!).
-- Never store service secrets here: deployments keep env var NAMES only.

CREATE TABLE users (
    id          uuid PRIMARY KEY,
    email       text UNIQUE NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE hosts (
    name        text PRIMARY KEY,
    agent_url   text NOT NULL,
    max_vms     int  NOT NULL,
    last_seen   timestamptz
);

CREATE TABLE projects (
    name                text PRIMARY KEY,
    owner_id            uuid REFERENCES users(id),   -- set once platform auth exists
    source              text NOT NULL,               -- path today; git URL / tarball id later
    manifest            jsonb NOT NULL,
    current_deployment  text,                        -- id of the deployment serving traffic
    created_at          timestamptz NOT NULL DEFAULT now()
);

-- One row per deploy attempt, kept as history. The id is also the VM id on the host.
CREATE TABLE deployments (
    id          text PRIMARY KEY,
    project     text NOT NULL REFERENCES projects(name) ON DELETE CASCADE,
    status      text NOT NULL,      -- queued | provisioning | booting | running | failed | stopped | cancelled
    request     jsonb NOT NULL,     -- the DeployRequest overrides
    host        text REFERENCES hosts(name),
    vm          jsonb,              -- VmInfo from the host agent
    internal_url text,
    public_url  text,
    services    jsonb NOT NULL DEFAULT '[]',
    error       text,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX deployments_project_idx ON deployments (project, created_at DESC);

ALTER TABLE projects
    ADD CONSTRAINT projects_current_deployment_fk
    FOREIGN KEY (current_deployment) REFERENCES deployments(id) ON DELETE SET NULL;

CREATE TABLE service_instances (
    project     text NOT NULL REFERENCES projects(name) ON DELETE CASCADE,
    kind        text NOT NULL,      -- postgres | redis | mongo | mysql | object_storage | email | auth
    status      text NOT NULL,      -- ready | pending
    detail      text NOT NULL,
    secret_ref  text,               -- pointer into a secrets store, never the secret itself
    updated_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project, kind)
);

-- Job queue. Workers claim with SELECT ... FOR UPDATE SKIP LOCKED.
-- The partial unique index allows at most one running job per project, so two deploys of the
-- same project never race even with several workers.
CREATE TABLE jobs (
    id           bigserial PRIMARY KEY,
    kind         text NOT NULL,     -- deploy (later: build | provision | backup)
    project      text NOT NULL,
    payload      jsonb NOT NULL,
    state        text NOT NULL DEFAULT 'queued',   -- queued | running | done | failed | cancelled
    attempts     int  NOT NULL DEFAULT 0,
    max_attempts int  NOT NULL DEFAULT 1,
    last_error   text,
    run_after    timestamptz NOT NULL DEFAULT now(),
    locked_at    timestamptz,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX jobs_queued_idx ON jobs (run_after, id) WHERE state = 'queued';
CREATE UNIQUE INDEX jobs_one_running_per_project ON jobs (project) WHERE state = 'running';

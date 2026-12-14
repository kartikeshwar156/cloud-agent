-- Target schema for when the control plane moves from in-memory state to Postgres (sqlx).

CREATE TABLE users (
    id          uuid PRIMARY KEY,
    email       text UNIQUE NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE projects (
    name        text PRIMARY KEY,
    owner_id    uuid NOT NULL REFERENCES users(id),
    source      text NOT NULL,          -- path / git URL / uploaded tarball id
    manifest    jsonb NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE hosts (
    name        text PRIMARY KEY,
    agent_url   text NOT NULL,
    max_vms     int  NOT NULL,
    last_seen   timestamptz
);

CREATE TABLE deployments (
    id          text PRIMARY KEY,       -- also the VM id
    project     text NOT NULL REFERENCES projects(name) ON DELETE CASCADE,
    host        text NOT NULL REFERENCES hosts(name),
    guest_ip    inet NOT NULL,
    port        int  NOT NULL,
    status      text NOT NULL,          -- booting | running | stopped | failed
    created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE service_instances (
    project     text NOT NULL REFERENCES projects(name) ON DELETE CASCADE,
    kind        text NOT NULL,          -- postgres | redis | mongo | mysql | object_storage | email | auth
    status      text NOT NULL,          -- ready | pending | failed
    secret_ref  text,                   -- pointer into a secrets store, never the secret itself
    PRIMARY KEY (project, kind)
);

-- Simple job queue: workers claim with SELECT ... FOR UPDATE SKIP LOCKED.
CREATE TABLE jobs (
    id          bigserial PRIMARY KEY,
    kind        text NOT NULL,          -- build | deploy | provision | backup
    payload     jsonb NOT NULL,
    state       text NOT NULL DEFAULT 'queued',
    attempts    int  NOT NULL DEFAULT 0,
    run_after   timestamptz NOT NULL DEFAULT now()
);

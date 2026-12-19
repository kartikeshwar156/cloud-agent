-- Phase 2: a database per app, each in its own microVM.

-- Encrypted secrets (AES-256-GCM, key CA_SECRET_KEY / CA_SECRET_KEY_FILE). Values are never
-- returned by the API. scope is e.g. 'service:shop:postgres'; aad binds a value to its row.
CREATE TABLE secrets (
    scope       text NOT NULL,
    name        text NOT NULL,
    nonce       bytea NOT NULL,
    ciphertext  bytea NOT NULL,
    workspace   text NOT NULL DEFAULT 'default',
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (scope, name)
);

-- Where a project's service runs. mode 'vm': its own durable VM on `host`, with a volume and a
-- fixed address; 'shared': a role on a shared server.
ALTER TABLE service_instances ADD COLUMN mode       text NOT NULL DEFAULT 'shared';
ALTER TABLE service_instances ADD COLUMN requested  boolean NOT NULL DEFAULT false; -- added by hand, not detected
ALTER TABLE service_instances ADD COLUMN vm_id      text;
ALTER TABLE service_instances ADD COLUMN host       text REFERENCES hosts(name);
ALTER TABLE service_instances ADD COLUMN ip         text;
ALTER TABLE service_instances ADD COLUMN port       int;
ALTER TABLE service_instances ADD COLUMN net_index  int;     -- kept so a recreated VM gets its old IP
ALTER TABLE service_instances ADD COLUMN volume     text;
ALTER TABLE service_instances ADD COLUMN size_mib   int;
ALTER TABLE service_instances ADD COLUMN image      text;
ALTER TABLE service_instances ADD COLUMN env_names  jsonb NOT NULL DEFAULT '[]';
ALTER TABLE service_instances ADD COLUMN workspace  text NOT NULL DEFAULT 'default';
CREATE UNIQUE INDEX service_instances_vm_idx ON service_instances (vm_id) WHERE vm_id IS NOT NULL;

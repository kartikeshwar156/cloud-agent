-- Phase 2 round 3: object storage. One shared storage VM (Garage) per host, started for the
-- first project that needs a bucket and removed after the last one. A project's bucket is its
-- service_instances row of kind 'object_storage' (mode 'bucket', size_mib = its size limit).
CREATE TABLE storage_nodes (
    host        text PRIMARY KEY REFERENCES hosts(name),
    vm_id       text NOT NULL,
    ip          text NOT NULL,
    net_index   int NOT NULL,   -- kept so a recreated VM gets its old IP
    size_mib    int NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now()
);

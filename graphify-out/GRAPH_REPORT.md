# Graph Report - cloud-agent  (2026-12-14)

## Corpus Check
- 65 files · ~30,038 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 9 file(s) not represented in the graph (top: (none) 4, .example 3, .code-workspace 1)

## Summary
- 594 nodes · 1296 edges · 28 communities (20 shown, 8 thin omitted)
- Extraction: 98% EXTRACTED · 2% INFERRED · 0% AMBIGUOUS · INFERRED: 21 edges (avg confidence: 0.85)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `ad5d8f3d`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- analyzer/src/lib.rs
- vm.rs
- api/src/routes.rs
- result
- hostagent/src/routes.rs
- rough.yml
- models.rs
- builder/src/lib.rs
- mcp/src/main.rs
- cli/src/main.rs
- control_plane.rs
- jobs.rs
- network/src/lib.rs
- analyzer
- Scheduler
- api/src/auth.rs
- AppError
- dev-hostagent.sh
- dev-api.sh
- setup-graphify.sh
- guest
- nextjs-prisma-auth/package.json
- node-express-mongo/package.json
- Runtime
- services

## God Nodes (most connected - your core abstractions)
1. `AppState` - 35 edges
2. `DeploymentStatus` - 20 edges
3. `ServiceKind` - 19 edges
4. `AppState` - 19 edges
5. `ServicesConfig` - 18 edges
6. `VmInfo` - 17 edges
7. `run()` - 16 edges
8. `RunningVm` - 15 edges
9. `Deployment` - 15 edges
10. `Manifest` - 14 edges

## Surprising Connections (you probably didn't know these)
- `missing_directory_is_an_error()` --calls--> `analyze()`  [INFERRED]
  crates/analyzer/tests/fixtures.rs → crates/analyzer/src/lib.rs
- `ServiceStatus` --references--> `ServiceKind`  [EXTRACTED]
  crates/proto/src/lib.rs → crates/analyzer/src/lib.rs
- `provision()` --references--> `ServiceKind`  [EXTRACTED]
  crates/services/src/lib.rs → crates/analyzer/src/lib.rs
- `Provisioned` --references--> `ServiceKind`  [EXTRACTED]
  crates/services/src/lib.rs → crates/analyzer/src/lib.rs
- `fixture()` --references--> `Manifest`  [EXTRACTED]
  crates/analyzer/tests/fixtures.rs → crates/analyzer/src/lib.rs

## Import Cycles
- None detected.

## Communities (28 total, 8 thin omitted)

### Community 0 - "analyzer/src/lib.rs"
Cohesion: 0.09
Nodes (36): analyze(), analyze_compose(), analyze_env_files(), analyze_node(), analyze_prisma(), analyze_python(), COMPOSE_FILES, ENV_FILES (+28 more)

### Community 1 - "vm.rs"
Cohesion: 0.09
Nodes (8): Client, DEFAULT_BOOT_ARGS, NetSpec, path_str(), RunningVm, spawn_and_boot(), VmSpec, wait_for_socket()

### Community 2 - "api/src/routes.rs"
Cohesion: 0.06
Nodes (66): Manifest, classify_vm_ids(), clear_current_if(), connect(), delete_project(), DEPLOYMENT_COLUMNS, DeploymentRow, deployments_in_status() (+58 more)

### Community 3 - "result"
Cohesion: 0.12
Nodes (16): main(), provision(), provision(), provision(), Provisioned, Pending, Ready, ServicesConfig (+8 more)

### Community 4 - "hostagent/src/routes.rs"
Cohesion: 0.12
Nodes (22): create_vm(), list_vms(), logs(), Config, ApiResult, create_vm(), delete_vm(), get_vm() (+14 more)

### Community 5 - "rough.yml"
Cohesion: 0.05
Nodes (43): balloon, boot-source, boot_args, initrd_path, kernel_image_path, cpu-config, drives, blk_size (+35 more)

### Community 6 - "models.rs"
Cohesion: 0.11
Nodes (20): ActionType, FlushMetrics, InstanceStart, SendCtrlAltDel, BootSource, Drive, InstanceAction, MachineConfig (+12 more)

### Community 7 - "builder/src/lib.rs"
Cohesion: 0.18
Nodes (12): bake(), BakeSpec, env_file(), env_file_escapes_values_and_drops_bad_keys(), path_str(), run(), write_contents(), write_unit() (+4 more)

### Community 8 - "mcp/src/main.rs"
Cohesion: 0.08
Nodes (12): AppError, api(), call_tool(), Ctx, DEFAULT_PROTOCOL, main(), rpc_error(), rpc_result() (+4 more)

### Community 9 - "cli/src/main.rs"
Cohesion: 0.14
Nodes (15): call(), Cli, Cmd, Analyze, Create, Deploy, Deployments, Logs (+7 more)

### Community 10 - "control_plane.rs"
Cohesion: 0.12
Nodes (17): a_failed_boot_is_recorded_with_its_error(), bad_requests_are_rejected_before_queueing(), config(), DB_COUNTER, deploy_runs_in_background_and_replaces_the_previous_vm(), Fake, FakeState, fresh_database() (+9 more)

### Community 11 - "jobs.rs"
Cohesion: 0.12
Nodes (17): Config, cancel_queued(), cancel_queued_in(), claim(), complete(), enqueue_deploy(), fail(), has_running() (+9 more)

### Community 12 - "network/src/lib.rs"
Cohesion: 0.28
Nodes (10): create_tap(), default_route_iface(), delete_tap(), ensure_rule(), every_index_gets_its_own_subnet_tap_and_mac(), index_matches_fcnet_setup_convention(), run(), setup_host_networking() (+2 more)

### Community 13 - "analyzer"
Cohesion: 0.22
Nodes (11): analyzer, api, builder, cli, firecracker, hostagent, mcp, network (+3 more)

### Community 14 - "Scheduler"
Cohesion: 0.26
Nodes (5): full_hosts_are_never_picked(), Host, host(), picks_least_loaded_host_with_room(), Scheduler

### Community 17 - "dev-hostagent.sh"
Cohesion: 0.29
Nodes (6): CA_BASE_ROOTFS, CA_FIRECRACKER_BIN, CA_KERNEL, CA_WORK_DIR, RUST_LOG, dev-hostagent.sh script

### Community 21 - "nextjs-prisma-auth/package.json"
Cohesion: 0.17
Nodes (15): dependencies, ioredis@5.4.0, next@15.0.0, next-auth@4.24.0, @prisma/client@5.20.0, react@19.0.0, name, scripts (+7 more)

### Community 22 - "node-express-mongo/package.json"
Cohesion: 0.18
Nodes (14): dependencies, @aws-sdk/client-s3@^3.500.0, express@^4.19.0, mongoose@^8.0.0, nodemailer@^6.9.0, devDependencies, nodemon@^3.0.0, main (+6 more)

### Community 23 - "Runtime"
Cohesion: 0.25
Nodes (8): Runtime, Docker, Go, Node, Python, Rust, Static, Unknown

### Community 24 - "services"
Cohesion: 0.25
Nodes (7): image, image, services, cache, db, web, build

## Knowledge Gaps
- **53 isolated node(s):** `Postgres`, `Mysql`, `Redis`, `Mongo`, `ObjectStorage` (+48 more)
  These have ≤1 connection - possible missing edges. (Counts symbols only; 187 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **8 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `AppState` connect `api/src/routes.rs` to `jobs.rs`, `Scheduler`, `api/src/auth.rs`?**
  _High betweenness centrality (0.044) - this node is a cross-community bridge._
- **What connects `Postgres`, `Mysql`, `Redis` to the rest of the system?**
  _53 weakly-connected nodes found - possible missing edges._
- **Should `analyzer/src/lib.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.08599033816425121 - nodes in this community are weakly interconnected._
- **Why does `Manifest` connect `api/src/routes.rs` to `analyzer/src/lib.rs`, `Runtime`?**
  _High betweenness centrality (0.036) - this node is a cross-community bridge._
- **Should `vm.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.09309309309309309 - nodes in this community are weakly interconnected._
- **Why does `ServiceKind` connect `analyzer/src/lib.rs` to `api/src/routes.rs`, `result`?**
  _High betweenness centrality (0.034) - this node is a cross-community bridge._
- **Should `api/src/routes.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.064501679731243 - nodes in this community are weakly interconnected._
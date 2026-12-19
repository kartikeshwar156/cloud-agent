# Graph Report - cloud-agent  (2026-12-18)

## Corpus Check
- 79 files · ~61,687 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 8 file(s) not represented in the graph (top: (none) 4, .example 3, .prisma 1)

## Summary
- 965 nodes · 2396 edges · 45 communities (33 shown, 12 thin omitted)
- Extraction: 98% EXTRACTED · 2% INFERRED · 0% AMBIGUOUS · INFERRED: 46 edges (avg confidence: 0.84)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `c0f7792f`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- analyzer/src/lib.rs
- firecracker/src/vm.rs
- db.rs
- result
- state.rs
- api/src/routes.rs
- Scheduler
- builder/src/lib.rs
- mcp/src/main.rs
- cli/src/main.rs
- control_plane.rs
- jobs.rs
- Client
- analyzer
- proto/src/lib.rs
- api/src/auth.rs
- node-express-pg/package.json
- dev-hostagent.sh
- dev-api.sh
- setup-graphify.sh
- guest
- nextjs-prisma-auth/package.json
- node-express-mongo/package.json
- AppError
- services
- hostagent/src/routes.rs
- guest/src/main.rs
- mcp/src/main.rs
- AppState
- secrets.rs
- dbvm.rs
- build-runtime.sh
- hostagent.rs
- deploy.rs
- volumes.rs
- network/src/lib.rs
- DeploymentStatus
- CreateVmRequest
- LogKind
- reconcile.rs
- ReserveError
- ca-postgres.sh
- ca-valkey.sh

## God Nodes (most connected - your core abstractions)
1. `AppState` - 55 edges
2. `AppState` - 46 edges
3. `ServiceKind` - 41 edges
4. `VmInfo` - 26 edges
5. `DeploymentStatus` - 25 edges
6. `run()` - 24 edges
7. `ApiResult` - 21 edges
8. `ApiResult` - 21 edges
9. `CreateVmRequest` - 19 edges
10. `Deployment` - 19 edges

## Surprising Connections (you probably didn't know these)
- `missing_directory_is_an_error()` --calls--> `analyze()`  [INFERRED]
  crates/analyzer/tests/fixtures.rs → crates/analyzer/src/lib.rs
- `python_without_dependencies_needs_no_build()` --calls--> `analyze()`  [INFERRED]
  crates/analyzer/tests/fixtures.rs → crates/analyzer/src/lib.rs
- `service_row()` --references--> `ServiceRow`  [INFERRED]
  crates/api/src/routes.rs → crates/api/src/db.rs
- `password()` --calls--> `random_hex()`  [INFERRED]
  crates/api/src/dbvm.rs → crates/services/src/util.rs
- `vm_ready()` --calls--> `tcp_open()`  [EXTRACTED]
  crates/hostagent/src/routes.rs → crates/hostagent/src/state.rs

## Import Cycles
- 2-file cycle: `crates/api/src/dbvm.rs -> crates/api/src/deploy.rs -> crates/api/src/dbvm.rs`
- 2-file cycle: `crates/services/src/lib.rs -> crates/services/src/util.rs -> crates/services/src/lib.rs`
- 3-file cycle: `crates/api/src/config.rs -> crates/api/src/secrets.rs -> crates/api/src/lib.rs -> crates/api/src/config.rs`

## Communities (45 total, 12 thin omitted)

### Community 0 - "analyzer/src/lib.rs"
Cohesion: 0.06
Nodes (49): analyze(), analyze_compose(), analyze_env_files(), analyze_node(), analyze_prisma(), analyze_python(), COMPOSE_FILES, ENV_FILES (+41 more)

### Community 1 - "firecracker/src/vm.rs"
Cohesion: 0.17
Nodes (7): DEFAULT_BOOT_ARGS, NetSpec, path_str(), RunningVm, spawn_and_boot(), VmSpec, wait_for_socket()

### Community 2 - "db.rs"
Cohesion: 0.11
Nodes (43): classify_vm_ids(), clear_current_if(), connect(), delete_project(), delete_service(), DEPLOYMENT_COLUMNS, DeploymentRow, deployments_in_status() (+35 more)

### Community 3 - "result"
Cohesion: 0.06
Nodes (27): Config, main(), provision(), provision(), provision(), Provisioned, Pending, Ready (+19 more)

### Community 4 - "state.rs"
Cohesion: 0.08
Nodes (20): Config, BUILD_LOG_LINES, build_outcomes(), BuildOutcome, durable_vms_back_off_when_they_keep_failing(), GUEST_AGENT_PORT, guest_agent_responses_are_parsed(), guest_get() (+12 more)

### Community 5 - "api/src/routes.rs"
Cohesion: 0.18
Nodes (35): info(), agent_url_for(), ApiResult, logs(), AppState, add_service(), bad_request(), create_project() (+27 more)

### Community 6 - "Scheduler"
Cohesion: 0.15
Nodes (6): LOCAL_HOST, full_hosts_are_never_picked(), Host, host(), picks_least_loaded_host_with_room(), Scheduler

### Community 7 - "builder/src/lib.rs"
Cohesion: 0.10
Nodes (38): app_mounts_dropin(), APP_UNIT, bake(), BakeSpec, BUILD_COMMAND_FILE, build_command_file(), build_files_record_the_result_and_reboot(), BUILD_SCRIPT (+30 more)

### Community 8 - "mcp/src/main.rs"
Cohesion: 0.11
Nodes (7): Handler, add_note(), check_database(), connect(), index(), list_notes(), vector()

### Community 9 - "cli/src/main.rs"
Cohesion: 0.07
Nodes (39): call(), Cli, Cmd, Analyze, Create, Delete, Deploy, Deployments (+31 more)

### Community 10 - "control_plane.rs"
Cohesion: 0.09
Nodes (40): Running, a_deploy_interrupted_while_building_builds_again_after_a_restart(), a_failed_boot_is_recorded_with_its_error(), a_failed_build_reports_its_output_and_the_previous_deployment_keeps_serving(), a_missing_database_image_or_a_database_that_never_starts_fails_the_deploy(), a_missing_runtime_image_is_reported_with_its_code(), an_app_that_never_answers_fails_its_health_check_and_keeps_its_console(), bad_requests_are_rejected_before_queueing() (+32 more)

### Community 11 - "jobs.rs"
Cohesion: 0.11
Nodes (16): cancel_queued(), cancel_queued_in(), claim(), complete(), enqueue_deploy(), fail(), has_running(), Job (+8 more)

### Community 13 - "analyzer"
Cohesion: 0.25
Nodes (11): analyzer, api, builder, cli, firecracker, hostagent, mcp, network (+3 more)

### Community 14 - "proto/src/lib.rs"
Cohesion: 0.05
Nodes (38): ActionType, FlushMetrics, InstanceStart, SendCtrlAltDel, BootSource, Drive, InstanceAction, MachineConfig (+30 more)

### Community 16 - "node-express-pg/package.json"
Cohesion: 0.12
Nodes (15): dependencies, express@^4.21.2, pg@^8.13.1, express, main, name, private, scripts (+7 more)

### Community 17 - "dev-hostagent.sh"
Cohesion: 0.22
Nodes (8): CA_ARTIFACTS_DIR, CA_BASE_ROOTFS, CA_FIRECRACKER_BIN, CA_IMAGES_DIR, CA_KERNEL, CA_WORK_DIR, RUST_LOG, dev-hostagent.sh script

### Community 21 - "nextjs-prisma-auth/package.json"
Cohesion: 0.17
Nodes (15): dependencies, ioredis@5.4.0, next@15.0.0, next-auth@4.24.0, @prisma/client@5.20.0, react@19.0.0, name, scripts (+7 more)

### Community 22 - "node-express-mongo/package.json"
Cohesion: 0.18
Nodes (14): dependencies, @aws-sdk/client-s3@^3.500.0, express@^4.19.0, mongoose@^8.0.0, nodemailer@^6.9.0, devDependencies, nodemon@^3.0.0, express (+6 more)

### Community 24 - "services"
Cohesion: 0.25
Nodes (7): image, image, services, cache, db, web, build

### Community 26 - "hostagent/src/routes.rs"
Cohesion: 0.22
Nodes (26): ApiResult, check_id(), check_image(), check_mount(), check_size(), create_vm(), create_volume(), delete_build() (+18 more)

### Community 28 - "guest/src/main.rs"
Cohesion: 0.23
Nodes (11): file_checks_are_limited_to_run(), handle(), health(), json_escape(), main(), parse_file_check(), parse_tcp_check(), read_first_field() (+3 more)

### Community 29 - "mcp/src/main.rs"
Cohesion: 0.21
Nodes (10): api(), call_tool(), Ctx, DEFAULT_PROTOCOL, main(), rpc_error(), rpc_result(), SERVER_NAME (+2 more)

### Community 30 - "AppState"
Cohesion: 0.12
Nodes (10): router(), ActiveLink, allow(), AppState, BuildWatch, Inner, move_file(), revoke() (+2 more)

### Community 31 - "secrets.rs"
Cohesion: 0.14
Nodes (8): aad(), delete_scope(), get(), get_or_create(), SecretKey, the_key_file_is_created_once_and_private(), values_decrypt_only_with_the_same_key_scope_and_name(), write_private()

### Community 32 - "dbvm.rs"
Cohesion: 0.15
Nodes (18): get_service(), list_services(), ServiceRow, ensure_vm(), ERROR_TAIL_LINES, host_of(), password(), PROBE_INTERVAL (+10 more)

### Community 34 - "hostagent.rs"
Cohesion: 0.19
Nodes (16): agent_error(), build(), create_vm(), create_volume(), delete_build(), delete_volume(), get_vm(), json() (+8 more)

### Community 35 - "deploy.rs"
Cohesion: 0.15
Nodes (16): append_logs(), event(), build(), ERROR_TAIL_LINES, execute(), FAILED_CONSOLE_LINES, PROBE_INTERVAL, retire() (+8 more)

### Community 36 - "volumes.rs"
Cohesion: 0.20
Nodes (6): MAX_MIB, Meta, MIN_MIB, new_uuid(), unix_now(), Volumes

### Community 37 - "network/src/lib.rs"
Cohesion: 0.22
Nodes (15): a_link_allows_one_port_from_one_tap_to_another(), allow_link(), create_tap(), default_route_iface(), delete_tap(), ensure_rule(), every_index_gets_its_own_subnet_tap_and_mac(), index_matches_fcnet_setup_convention() (+7 more)

### Community 38 - "DeploymentStatus"
Cohesion: 0.15
Nodes (10): DeploymentStatus, Booting, Building, Cancelled, Failed, .IN_PROGRESS, Provisioning, Queued (+2 more)

### Community 39 - "CreateVmRequest"
Cohesion: 0.40
Nodes (7): load_all(), path(), remove(), save(), SavedSpec, specs_round_trip(), CreateVmRequest

### Community 40 - "LogKind"
Cohesion: 0.25
Nodes (7): latest_with_logs(), read_logs(), DeploymentLogs, LogKind, Build, Deploy, Runtime

### Community 42 - "ReserveError"
Cohesion: 0.60
Nodes (4): ReserveError, Exists, NoCapacity, VolumeBusy

## Knowledge Gaps
- **80 isolated node(s):** `Postgres`, `Mysql`, `Redis`, `Mongo`, `ObjectStorage` (+75 more)
  These have ≤1 connection - possible missing edges. (Counts symbols only; 267 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **12 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `ServiceKind` connect `analyzer/src/lib.rs` to `dbvm.rs`, `db.rs`, `result`, `api/src/routes.rs`, `proto/src/lib.rs`?**
  _High betweenness centrality (0.046) - this node is a cross-community bridge._
- **What connects `Postgres`, `Mysql`, `Redis` to the rest of the system?**
  _80 weakly-connected nodes found - possible missing edges._
- **Should `analyzer/src/lib.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.0633879781420765 - nodes in this community are weakly interconnected._
- **Why does `AppState` connect `api/src/routes.rs` to `dbvm.rs`, `db.rs`, `deploy.rs`, `result`, `Scheduler`, `reconcile.rs`, `control_plane.rs`, `jobs.rs`, `api/src/auth.rs`?**
  _High betweenness centrality (0.044) - this node is a cross-community bridge._
- **Should `db.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.10629251700680271 - nodes in this community are weakly interconnected._
- **Why does `VmInfo` connect `hostagent.rs` to `dbvm.rs`, `db.rs`, `deploy.rs`, `state.rs`, `CreateVmRequest`, `control_plane.rs`, `proto/src/lib.rs`, `hostagent/src/routes.rs`, `AppState`?**
  _High betweenness centrality (0.040) - this node is a cross-community bridge._
- **Should `result` be split into smaller, more focused modules?**
  _Cohesion score 0.06384180790960452 - nodes in this community are weakly interconnected._
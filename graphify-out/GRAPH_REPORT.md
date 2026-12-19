# Graph Report - cloud-agent  (2026-12-19)

## Corpus Check
- 79 files · ~63,006 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 8 file(s) not represented in the graph (top: (none) 4, .example 3, .prisma 1)

## Summary
- 979 nodes · 2388 edges · 46 communities (37 shown, 9 thin omitted)
- Extraction: 98% EXTRACTED · 2% INFERRED · 0% AMBIGUOUS · INFERRED: 50 edges (avg confidence: 0.84)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `338177ba`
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
- deploy.rs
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
- dbvm.rs
- services
- hostagent/src/routes.rs
- guest/src/main.rs
- mcp/src/main.rs
- .boot_vm
- secrets.rs
- hostagent.rs
- build-runtime.sh
- AppState
- ServiceKind
- volumes.rs
- network/src/lib.rs
- DeploymentStatus
- CreateVmRequest
- PgPool
- AppError
- LogKind
- ca-postgres.sh
- ca-valkey.sh
- ReserveError

## God Nodes (most connected - your core abstractions)
1. `AppState` - 56 edges
2. `AppState` - 46 edges
3. `ServiceKind` - 30 edges
4. `VmInfo` - 26 edges
5. `DeploymentStatus` - 24 edges
6. `run()` - 24 edges
7. `ApiResult` - 21 edges
8. `ApiResult` - 21 edges
9. `CreateVmRequest` - 19 edges
10. `ServicesConfig` - 19 edges

## Surprising Connections (you probably didn't know these)
- `password()` --calls--> `random_hex()`  [INFERRED]
  crates/api/src/dbvm.rs → crates/services/src/util.rs
- `service_row()` --references--> `ServiceRow`  [INFERRED]
  crates/api/src/routes.rs → crates/api/src/db.rs
- `missing_directory_is_an_error()` --calls--> `analyze()`  [INFERRED]
  crates/analyzer/tests/fixtures.rs → crates/analyzer/src/lib.rs
- `python_without_dependencies_needs_no_build()` --calls--> `analyze()`  [INFERRED]
  crates/analyzer/tests/fixtures.rs → crates/analyzer/src/lib.rs
- `vm_ready()` --calls--> `tcp_open()`  [EXTRACTED]
  crates/hostagent/src/routes.rs → crates/hostagent/src/state.rs

## Import Cycles
- 1-file cycle: `crates/api/src/routes.rs -> crates/api/src/routes.rs`
- 2-file cycle: `crates/api/src/dbvm.rs -> crates/api/src/routes.rs -> crates/api/src/dbvm.rs`
- 2-file cycle: `crates/services/src/lib.rs -> crates/services/src/util.rs -> crates/services/src/lib.rs`
- 2-file cycle: `crates/firecracker/src/lib.rs -> crates/firecracker/src/vm.rs -> crates/firecracker/src/lib.rs`
- 3-file cycle: `crates/api/src/config.rs -> crates/api/src/secrets.rs -> crates/api/src/lib.rs -> crates/api/src/config.rs`
- 3-file cycle: `crates/api/src/dbvm.rs -> crates/api/src/routes.rs -> crates/api/src/reconcile.rs -> crates/api/src/dbvm.rs`

## Communities (46 total, 9 thin omitted)

### Community 0 - "analyzer/src/lib.rs"
Cohesion: 0.09
Nodes (36): analyze(), analyze_compose(), analyze_env_files(), analyze_node(), analyze_prisma(), analyze_python(), COMPOSE_FILES, ENV_FILES (+28 more)

### Community 1 - "firecracker/src/vm.rs"
Cohesion: 0.07
Nodes (32): ActionType, FlushMetrics, InstanceStart, SendCtrlAltDel, BootSource, Drive, InstanceAction, MachineConfig (+24 more)

### Community 2 - "db.rs"
Cohesion: 0.16
Nodes (21): Manifest, ServiceRequirement, DEPLOYMENT_COLUMNS, DeploymentRow, insert_project(), latest_deployment(), latest_deployment_with_vm(), list_deployments() (+13 more)

### Community 3 - "result"
Cohesion: 0.05
Nodes (30): Config, LOCAL_HOST, main(), shutdown_signal(), provision(), provision(), provision(), Provisioned (+22 more)

### Community 4 - "state.rs"
Cohesion: 0.08
Nodes (18): Config, BUILD_LOG_LINES, BuildWatch, durable_vms_back_off_when_they_keep_failing(), GUEST_AGENT_PORT, guest_agent_responses_are_parsed(), guest_get(), guest_health() (+10 more)

### Community 5 - "api/src/routes.rs"
Cohesion: 0.09
Nodes (37): host_of(), info(), ApiResult, AppError, AppState, Report, spawn_loop(), add_service() (+29 more)

### Community 6 - "Scheduler"
Cohesion: 0.26
Nodes (5): full_hosts_are_never_picked(), Host, host(), picks_least_loaded_host_with_room(), Scheduler

### Community 7 - "builder/src/lib.rs"
Cohesion: 0.09
Nodes (38): app_mounts_dropin(), APP_UNIT, bake(), BakeSpec, BUILD_COMMAND_FILE, build_command_file(), build_files_record_the_result_and_reboot(), BUILD_SCRIPT (+30 more)

### Community 8 - "mcp/src/main.rs"
Cohesion: 0.11
Nodes (7): Handler, add_note(), check_database(), connect(), index(), list_notes(), vector()

### Community 9 - "cli/src/main.rs"
Cohesion: 0.07
Nodes (39): call(), Cli, Cmd, Analyze, Create, Delete, Deploy, Deployments (+31 more)

### Community 10 - "control_plane.rs"
Cohesion: 0.10
Nodes (43): Running, a_deploy_interrupted_while_building_builds_again_after_a_restart(), a_failed_boot_is_recorded_with_its_error(), a_failed_build_reports_its_output_and_the_previous_deployment_keeps_serving(), a_missing_database_image_or_a_database_that_never_starts_fails_the_deploy(), a_missing_runtime_image_is_reported_with_its_code(), an_app_that_never_answers_fails_its_health_check_and_keeps_its_console(), bad_requests_are_rejected_before_queueing() (+35 more)

### Community 11 - "jobs.rs"
Cohesion: 0.21
Nodes (13): cancel_queued(), cancel_queued_in(), claim(), complete(), enqueue_deploy(), fail(), has_running(), Job (+5 more)

### Community 12 - "deploy.rs"
Cohesion: 0.12
Nodes (20): append_logs(), clear_current_if(), event(), get_deployment(), get_project(), agent_url_for(), build(), ERROR_TAIL_LINES (+12 more)

### Community 13 - "analyzer"
Cohesion: 0.25
Nodes (11): analyzer, api, builder, cli, firecracker, hostagent, mcp, network (+3 more)

### Community 14 - "proto/src/lib.rs"
Cohesion: 0.08
Nodes (18): BOOT_FAILED, BUILD_FAILED, CONFLICT, DEPLOY_FAILED, ErrorBody, HEALTH_CHECK_FAILED, HOST_GATEWAY_PLACEHOLDER, IMAGE_MISSING (+10 more)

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

### Community 23 - "dbvm.rs"
Cohesion: 0.15
Nodes (14): delete_kept_data(), ERROR_TAIL_LINES, password(), PROBE_INTERVAL, provision(), Provisioned, record(), remove() (+6 more)

### Community 24 - "services"
Cohesion: 0.25
Nodes (7): image, image, services, cache, db, web, build

### Community 26 - "hostagent/src/routes.rs"
Cohesion: 0.19
Nodes (26): ApiResult, check_id(), check_image(), check_mount(), check_size(), create_vm(), create_volume(), delete_build() (+18 more)

### Community 28 - "guest/src/main.rs"
Cohesion: 0.23
Nodes (11): file_checks_are_limited_to_run(), handle(), health(), json_escape(), main(), parse_file_check(), parse_tcp_check(), read_first_field() (+3 more)

### Community 29 - "mcp/src/main.rs"
Cohesion: 0.13
Nodes (11): Client, api(), call_tool(), Ctx, DEFAULT_PROTOCOL, main(), rpc_error(), rpc_result() (+3 more)

### Community 30 - ".boot_vm"
Cohesion: 0.21
Nodes (5): build_outcomes(), BuildOutcome, move_file(), output(), BuildRequest

### Community 31 - "secrets.rs"
Cohesion: 0.12
Nodes (8): aad(), delete_scope(), get(), get_or_create(), SecretKey, the_key_file_is_created_once_and_private(), values_decrypt_only_with_the_same_key_scope_and_name(), write_private()

### Community 32 - "hostagent.rs"
Cohesion: 0.18
Nodes (18): ensure_vm(), repair(), wait_ready(), agent_error(), build(), create_vm(), create_volume(), delete_build() (+10 more)

### Community 34 - "AppState"
Cohesion: 0.19
Nodes (8): router(), ActiveLink, allow(), AppState, DownVm, Inner, revoke(), VmEntry

### Community 35 - "ServiceKind"
Cohesion: 0.14
Nodes (17): NODE_DEPS, PYTHON_DEPS, ServiceKind, Auth, Email, Mongo, Mysql, ObjectStorage (+9 more)

### Community 36 - "volumes.rs"
Cohesion: 0.20
Nodes (6): MAX_MIB, Meta, MIN_MIB, new_uuid(), unix_now(), Volumes

### Community 37 - "network/src/lib.rs"
Cohesion: 0.22
Nodes (15): a_link_allows_one_port_from_one_tap_to_another(), allow_link(), create_tap(), default_route_iface(), delete_tap(), ensure_rule(), every_index_gets_its_own_subnet_tap_and_mac(), index_matches_fcnet_setup_convention() (+7 more)

### Community 38 - "DeploymentStatus"
Cohesion: 0.13
Nodes (14): fail_deployment(), fail_or_transition(), set_deployment_status(), transition_deployment(), DeploymentStatus, Booting, Building, Cancelled (+6 more)

### Community 39 - "CreateVmRequest"
Cohesion: 0.40
Nodes (7): load_all(), path(), remove(), save(), SavedSpec, specs_round_trip(), CreateVmRequest

### Community 40 - "PgPool"
Cohesion: 0.20
Nodes (14): classify_vm_ids(), connect(), delete_project(), deployments_in_status(), get_service(), list_services(), ServiceRow, set_current_deployment() (+6 more)

### Community 41 - "AppError"
Cohesion: 0.26
Nodes (3): AppError, ARTIFACT_MISSING, IMAGE_MISSING

### Community 42 - "LogKind"
Cohesion: 0.29
Nodes (6): latest_with_logs(), read_logs(), LogKind, Build, Deploy, Runtime

### Community 45 - "ReserveError"
Cohesion: 0.38
Nodes (4): ReserveError, Exists, NoCapacity, VolumeBusy

## Knowledge Gaps
- **80 isolated node(s):** `Ready`, `Never`, `Exited`, `Crashloop`, `Docker` (+75 more)
  These have ≤1 connection - possible missing edges. (Counts symbols only; 270 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **9 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `VmInfo` connect `hostagent.rs` to `db.rs`, `AppState`, `state.rs`, `CreateVmRequest`, `control_plane.rs`, `deploy.rs`, `proto/src/lib.rs`, `dbvm.rs`, `hostagent/src/routes.rs`, `.boot_vm`?**
  _High betweenness centrality (0.050) - this node is a cross-community bridge._
- **What connects `Ready`, `Never`, `Exited` to the rest of the system?**
  _80 weakly-connected nodes found - possible missing edges._
- **Should `analyzer/src/lib.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.08502415458937199 - nodes in this community are weakly interconnected._
- **Why does `AppState` connect `api/src/routes.rs` to `hostagent.rs`, `result`, `Scheduler`, `PgPool`, `control_plane.rs`, `jobs.rs`, `deploy.rs`, `api/src/auth.rs`, `dbvm.rs`?**
  _High betweenness centrality (0.048) - this node is a cross-community bridge._
- **Should `firecracker/src/vm.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.07215541165587419 - nodes in this community are weakly interconnected._
- **Why does `ServiceKind` connect `ServiceKind` to `analyzer/src/lib.rs`, `db.rs`, `result`, `api/src/routes.rs`, `PgPool`, `proto/src/lib.rs`?**
  _High betweenness centrality (0.031) - this node is a cross-community bridge._
- **Should `result` be split into smaller, more focused modules?**
  _Cohesion score 0.0525879917184265 - nodes in this community are weakly interconnected._
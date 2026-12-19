# Graph Report - cloud-agent  (2026-12-19)

## Corpus Check
- 79 files · ~63,005 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 8 file(s) not represented in the graph (top: (none) 4, .example 3, .prisma 1)

## Summary
- 980 nodes · 2388 edges · 54 communities (44 shown, 10 thin omitted)
- Extraction: 98% EXTRACTED · 2% INFERRED · 0% AMBIGUOUS · INFERRED: 50 edges (avg confidence: 0.84)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `857568f0`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- fixtures.rs
- firecracker/src/vm.rs
- db.rs
- result
- state.rs
- api/src/routes.rs
- analyzer/src/lib.rs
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
- AppState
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
- services/src/lib.rs
- analyze
- DeploymentRow
- VmInfo
- Client
- Runtime
- run
- ReadyMode

## God Nodes (most connected - your core abstractions)
1. `AppState` - 56 edges
2. `AppState` - 46 edges
3. `ServiceKind` - 30 edges
4. `VmInfo` - 26 edges
5. `DeploymentStatus` - 24 edges
6. `run()` - 24 edges
7. `ApiResult` - 21 edges
8. `ApiResult` - 21 edges
9. `Deployment` - 19 edges
10. `ServicesConfig` - 19 edges

## Surprising Connections (you probably didn't know these)
- `password()` --calls--> `random_hex()`  [INFERRED]
  crates/api/src/dbvm.rs → crates/services/src/util.rs
- `service_row()` --references--> `ServiceRow`  [INFERRED]
  crates/api/src/routes.rs → crates/api/src/db.rs
- `fixture()` --calls--> `analyze()`  [INFERRED]
  crates/analyzer/tests/fixtures.rs → crates/analyzer/src/lib.rs
- `missing_directory_is_an_error()` --calls--> `analyze()`  [INFERRED]
  crates/analyzer/tests/fixtures.rs → crates/analyzer/src/lib.rs
- `python_without_dependencies_needs_no_build()` --calls--> `analyze()`  [INFERRED]
  crates/analyzer/tests/fixtures.rs → crates/analyzer/src/lib.rs

## Import Cycles
- 1-file cycle: `crates/api/src/routes.rs -> crates/api/src/routes.rs`
- 2-file cycle: `crates/api/src/dbvm.rs -> crates/api/src/routes.rs -> crates/api/src/dbvm.rs`
- 2-file cycle: `crates/firecracker/src/lib.rs -> crates/firecracker/src/vm.rs -> crates/firecracker/src/lib.rs`
- 2-file cycle: `crates/services/src/lib.rs -> crates/services/src/util.rs -> crates/services/src/lib.rs`
- 3-file cycle: `crates/api/src/config.rs -> crates/api/src/secrets.rs -> crates/api/src/lib.rs -> crates/api/src/config.rs`
- 3-file cycle: `crates/api/src/dbvm.rs -> crates/api/src/routes.rs -> crates/api/src/reconcile.rs -> crates/api/src/dbvm.rs`

## Communities (54 total, 10 thin omitted)

### Community 0 - "fixtures.rs"
Cohesion: 0.29
Nodes (10): django_uses_manage_py(), dockerfile_expose_sets_the_port(), fastapi_with_postgres_and_redis(), fixture(), flask_with_mysql_and_valkey_from_compose(), kinds(), nextjs_with_prisma_postgres_auth_and_redis(), node_express_with_mongo_storage_and_email() (+2 more)

### Community 1 - "firecracker/src/vm.rs"
Cohesion: 0.07
Nodes (32): ActionType, FlushMetrics, InstanceStart, SendCtrlAltDel, BootSource, Drive, InstanceAction, MachineConfig (+24 more)

### Community 2 - "db.rs"
Cohesion: 0.22
Nodes (15): Manifest, delete_service(), DEPLOYMENT_COLUMNS, insert_project(), kind_str(), ProjectRow, record_vm_service(), request_service() (+7 more)

### Community 3 - "result"
Cohesion: 0.08
Nodes (21): main(), shutdown_signal(), provision(), provision(), ServicesConfig, provision(), provision(), provision() (+13 more)

### Community 4 - "state.rs"
Cohesion: 0.09
Nodes (17): vm_ready(), BUILD_LOG_LINES, build_outcomes(), BuildOutcome, BuildWatch, GUEST_AGENT_PORT, guest_agent_responses_are_parsed(), guest_get() (+9 more)

### Community 5 - "api/src/routes.rs"
Cohesion: 0.07
Nodes (43): Config, delete_kept_data(), host_of(), info(), ApiResult, AppError, Coded, AppState (+35 more)

### Community 6 - "analyzer/src/lib.rs"
Cohesion: 0.21
Nodes (8): COMPOSE_FILES, ENV_FILES, node_app_with_prisma_postgres_and_redis(), pgvector_means_postgres(), python_app_with_mongo_from_env_example(), PYTHON_FRAMEWORKS, temp_project(), VENV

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
Cohesion: 0.11
Nodes (36): a_deploy_interrupted_while_building_builds_again_after_a_restart(), a_failed_boot_is_recorded_with_its_error(), a_failed_build_reports_its_output_and_the_previous_deployment_keeps_serving(), a_missing_database_image_or_a_database_that_never_starts_fails_the_deploy(), a_missing_runtime_image_is_reported_with_its_code(), an_app_that_never_answers_fails_its_health_check_and_keeps_its_console(), bad_requests_are_rejected_before_queueing(), config() (+28 more)

### Community 11 - "jobs.rs"
Cohesion: 0.23
Nodes (13): cancel_queued(), cancel_queued_in(), claim(), complete(), enqueue_deploy(), fail(), has_running(), Job (+5 more)

### Community 12 - "deploy.rs"
Cohesion: 0.13
Nodes (13): agent_url_for(), ERROR_TAIL_LINES, FAILED_CONSOLE_LINES, PROBE_INTERVAL, retire(), stop_current(), wait_healthy(), BuildSummary (+5 more)

### Community 13 - "analyzer"
Cohesion: 0.25
Nodes (11): analyzer, api, builder, cli, firecracker, hostagent, mcp, network (+3 more)

### Community 14 - "proto/src/lib.rs"
Cohesion: 0.08
Nodes (17): BOOT_FAILED, BUILD_FAILED, CONFLICT, DEPLOY_FAILED, ErrorBody, HEALTH_CHECK_FAILED, HOST_GATEWAY_PLACEHOLDER, IMAGE_MISSING (+9 more)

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
Cohesion: 0.21
Nodes (10): ensure_vm(), ERROR_TAIL_LINES, password(), PROBE_INTERVAL, provision(), Provisioned, record(), secret_scope() (+2 more)

### Community 24 - "services"
Cohesion: 0.25
Nodes (7): image, image, services, cache, db, web, build

### Community 26 - "hostagent/src/routes.rs"
Cohesion: 0.22
Nodes (25): ApiResult, check_id(), check_image(), check_mount(), check_size(), create_vm(), create_volume(), delete_build() (+17 more)

### Community 28 - "guest/src/main.rs"
Cohesion: 0.12
Nodes (16): full_hosts_are_never_picked(), Host, host(), picks_least_loaded_host_with_room(), Scheduler, file_checks_are_limited_to_run(), handle(), health() (+8 more)

### Community 29 - "mcp/src/main.rs"
Cohesion: 0.21
Nodes (10): api(), call_tool(), Ctx, DEFAULT_PROTOCOL, main(), rpc_error(), rpc_result(), SERVER_NAME (+2 more)

### Community 30 - "AppState"
Cohesion: 0.19
Nodes (6): Config, router(), AppState, move_file(), reserve_honours_the_preferred_index_and_attached_volumes(), test_state()

### Community 31 - "secrets.rs"
Cohesion: 0.14
Nodes (8): aad(), delete_scope(), get(), get_or_create(), SecretKey, the_key_file_is_created_once_and_private(), values_decrypt_only_with_the_same_key_scope_and_name(), write_private()

### Community 32 - "hostagent.rs"
Cohesion: 0.19
Nodes (17): remove(), wait_ready(), agent_error(), build(), create_volume(), delete_build(), delete_vm(), delete_volume() (+9 more)

### Community 34 - "AppState"
Cohesion: 0.18
Nodes (7): ActiveLink, allow(), durable_vms_back_off_when_they_keep_failing(), Inner, restart_backoff(), revoke(), VmEntry

### Community 35 - "ServiceKind"
Cohesion: 0.15
Nodes (12): NODE_DEPS, PYTHON_DEPS, ServiceKind, Auth, Email, Mongo, Mysql, ObjectStorage (+4 more)

### Community 36 - "volumes.rs"
Cohesion: 0.20
Nodes (6): MAX_MIB, Meta, MIN_MIB, new_uuid(), unix_now(), Volumes

### Community 37 - "network/src/lib.rs"
Cohesion: 0.22
Nodes (15): a_link_allows_one_port_from_one_tap_to_another(), allow_link(), create_tap(), default_route_iface(), delete_tap(), ensure_rule(), every_index_gets_its_own_subnet_tap_and_mac(), index_matches_fcnet_setup_convention() (+7 more)

### Community 38 - "DeploymentStatus"
Cohesion: 0.12
Nodes (15): fail_deployment(), fail_or_transition(), set_deployment_status(), transition_deployment(), execute(), DeploymentStatus, Booting, Building (+7 more)

### Community 39 - "CreateVmRequest"
Cohesion: 0.50
Nodes (6): load_all(), path(), remove(), save(), SavedSpec, specs_round_trip()

### Community 40 - "PgPool"
Cohesion: 0.20
Nodes (14): classify_vm_ids(), clear_current_if(), connect(), delete_project(), deployments_in_status(), get_service(), list_deployments(), list_services() (+6 more)

### Community 41 - "AppError"
Cohesion: 0.26
Nodes (3): AppError, ARTIFACT_MISSING, IMAGE_MISSING

### Community 42 - "LogKind"
Cohesion: 0.29
Nodes (6): latest_with_logs(), read_logs(), LogKind, Build, Deploy, Runtime

### Community 45 - "ReserveError"
Cohesion: 0.38
Nodes (4): ReserveError, Exists, NoCapacity, VolumeBusy

### Community 46 - "services/src/lib.rs"
Cohesion: 0.18
Nodes (7): provision(), Provisioned, Pending, Ready, ServicesMode, Shared, Vm

### Community 47 - "analyze"
Cohesion: 0.42
Nodes (10): analyze(), analyze_compose(), analyze_env_files(), analyze_node(), analyze_prisma(), analyze_python(), Findings, read() (+2 more)

### Community 48 - "DeploymentRow"
Cohesion: 0.29
Nodes (8): DeploymentRow, get_deployment(), get_project(), latest_deployment(), latest_deployment_with_vm(), list_projects(), to_project(), Project

### Community 49 - "VmInfo"
Cohesion: 0.29
Nodes (7): create_vm(), list_vms(), Fake, DownVm, CreateVmRequest, VmInfo, VolumeMount

### Community 51 - "Runtime"
Cohesion: 0.22
Nodes (8): Runtime, Docker, Go, Node, Python, Rust, Static, Unknown

### Community 52 - "run"
Cohesion: 0.33
Nodes (9): append_logs(), event(), set_current_deployment(), set_deployment_build(), set_deployment_host(), set_deployment_vm(), build(), run() (+1 more)

### Community 53 - "ReadyMode"
Cohesion: 0.40
Nodes (5): ReadyMode, Crashloop, Exited, Never, Ready

## Knowledge Gaps
- **80 isolated node(s):** `Ready`, `Never`, `Exited`, `Crashloop`, `Docker` (+75 more)
  These have ≤1 connection - possible missing edges. (Counts symbols only; 271 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **10 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `VmInfo` connect `VmInfo` to `hostagent.rs`, `db.rs`, `AppState`, `state.rs`, `control_plane.rs`, `deploy.rs`, `proto/src/lib.rs`, `DeploymentRow`, `run`, `dbvm.rs`, `hostagent/src/routes.rs`, `AppState`?**
  _High betweenness centrality (0.050) - this node is a cross-community bridge._
- **What connects `Ready`, `Never`, `Exited` to the rest of the system?**
  _80 weakly-connected nodes found - possible missing edges._
- **Should `firecracker/src/vm.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.06717687074829932 - nodes in this community are weakly interconnected._
- **Why does `AppState` connect `api/src/routes.rs` to `hostagent.rs`, `DeploymentStatus`, `PgPool`, `jobs.rs`, `deploy.rs`, `api/src/auth.rs`, `run`, `dbvm.rs`, `guest/src/main.rs`?**
  _High betweenness centrality (0.048) - this node is a cross-community bridge._
- **Should `result` be split into smaller, more focused modules?**
  _Cohesion score 0.08333333333333333 - nodes in this community are weakly interconnected._
- **Why does `ServiceKind` connect `ServiceKind` to `db.rs`, `api/src/routes.rs`, `analyzer/src/lib.rs`, `PgPool`, `proto/src/lib.rs`, `analyze`, `services/src/lib.rs`?**
  _High betweenness centrality (0.031) - this node is a cross-community bridge._
- **Should `state.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.09090909090909091 - nodes in this community are weakly interconnected._
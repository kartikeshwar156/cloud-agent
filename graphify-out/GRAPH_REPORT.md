# Graph Report - cloud-agent  (2026-12-19)

## Corpus Check
- 91 files · ~82,149 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 8 file(s) not represented in the graph (top: (none) 4, .example 3, .prisma 1)

## Summary
- 1205 nodes · 3193 edges · 63 communities (49 shown, 14 thin omitted)
- Extraction: 98% EXTRACTED · 2% INFERRED · 0% AMBIGUOUS · INFERRED: 75 edges (avg confidence: 0.84)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `add59323`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- analyzer/src/lib.rs
- RunningVm
- Deployment
- result
- state.rs
- AppState
- CreateVmRequest
- builder/src/lib.rs
- mcp/src/main.rs
- Cmd
- control_plane.rs
- AppError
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
- .drop
- services
- hostagent/src/routes.rs
- guest/src/main.rs
- Engine
- AppState
- secrets.rs
- hostagent.rs
- build-runtime.sh
- firecracker/src/vm.rs
- db.rs
- VolumeInfo
- network/src/lib.rs
- DeploymentStatus
- CreateVmRequest
- LogKind
- AppError
- jobs.rs
- ca-postgres.sh
- ca-valkey.sh
- ReserveError
- ServicesMode
- context
- helpers.sh
- Client
- hostagent/src/main.rs
- ca-ferretdb.sh
- ca-mysql.sh
- Json
- cli/src/main.rs
- run
- python-mysql/main.py
- python-fastapi-postgres/main.py
- python-notes-volume/app.py
- ServiceCmd
- BackupCmd
- LogKindArg
- VolumeCmd

## God Nodes (most connected - your core abstractions)
1. `AppState` - 86 edges
2. `AppState` - 65 edges
3. `ServiceKind` - 42 edges
4. `VmInfo` - 34 edges
5. `ApiResult` - 34 edges
6. `ApiResult` - 30 edges
7. `VolumeInfo` - 29 edges
8. `DeploymentStatus` - 25 edges
9. `project()` - 23 edges
10. `run()` - 23 edges

## Surprising Connections (you probably didn't know these)
- `names()` --calls--> `app_volume_id()`  [INFERRED]
  crates/api/src/backups.rs → crates/services/src/vm.rs
- `service_row()` --references--> `ServiceRow`  [INFERRED]
  crates/api/src/routes.rs → crates/api/src/db.rs
- `volume_row()` --references--> `AppVolumeRow`  [INFERRED]
  crates/api/src/routes.rs → crates/api/src/db.rs
- `missing_directory_is_an_error()` --calls--> `analyze()`  [INFERRED]
  crates/analyzer/tests/fixtures.rs → crates/analyzer/src/lib.rs
- `python_without_dependencies_needs_no_build()` --calls--> `analyze()`  [INFERRED]
  crates/analyzer/tests/fixtures.rs → crates/analyzer/src/lib.rs

## Import Cycles
- 1-file cycle: `crates/api/src/routes.rs -> crates/api/src/routes.rs`
- 1-file cycle: `crates/api/src/appvolume.rs -> crates/api/src/appvolume.rs`
- 2-file cycle: `crates/api/src/dbvm.rs -> crates/api/src/deploy.rs -> crates/api/src/dbvm.rs`
- 2-file cycle: `crates/services/src/lib.rs -> crates/services/src/util.rs -> crates/services/src/lib.rs`
- 2-file cycle: `crates/api/src/reconcile.rs -> crates/api/src/routes.rs -> crates/api/src/reconcile.rs`
- 3-file cycle: `crates/api/src/config.rs -> crates/api/src/secrets.rs -> crates/api/src/lib.rs -> crates/api/src/config.rs`

## Communities (63 total, 14 thin omitted)

### Community 0 - "analyzer/src/lib.rs"
Cohesion: 0.06
Nodes (49): analyze(), analyze_compose(), analyze_env_files(), analyze_node(), analyze_prisma(), analyze_python(), COMPOSE_FILES, ENV_FILES (+41 more)

### Community 2 - "Deployment"
Cohesion: 0.21
Nodes (12): DeploymentRow, deployments_in_status(), get_project(), latest_deployment(), latest_deployment_with_vm(), list_deployments(), list_projects(), set_deployment_build() (+4 more)

### Community 3 - "result"
Cohesion: 0.17
Nodes (8): Config, provision(), provision(), ServicesConfig, provision(), provision(), provision(), provision()

### Community 4 - "state.rs"
Cohesion: 0.09
Nodes (23): a_node_heap_error_is_found_in_the_console(), BUILD_LOG_LINES, build_outcomes(), BuildOutcome, BuildWatch, durable_vms_back_off_when_they_keep_failing(), GUEST_AGENT_PORT, guest_agent_responses_are_parsed() (+15 more)

### Community 5 - "AppState"
Cohesion: 0.09
Nodes (61): image, db, info(), Config, info(), agent_url_for(), stop_current(), ApiResult (+53 more)

### Community 6 - "CreateVmRequest"
Cohesion: 0.13
Nodes (14): ActiveLink, allow(), Disk, Fresh, Keep, DownVm, Inner, move_file() (+6 more)

### Community 7 - "builder/src/lib.rs"
Cohesion: 0.10
Nodes (38): app_mounts_dropin(), APP_UNIT, bake(), BakeSpec, BUILD_COMMAND_FILE, build_command_file(), build_files_record_the_result_and_reboot(), BUILD_SCRIPT (+30 more)

### Community 8 - "mcp/src/main.rs"
Cohesion: 0.20
Nodes (10): api(), call_tool(), Ctx, DEFAULT_PROTOCOL, main(), rpc_error(), rpc_result(), SERVER_NAME (+2 more)

### Community 9 - "Cmd"
Cohesion: 0.12
Nodes (17): Cmd, Analyze, Backups, Create, Delete, Deploy, Deployments, Logs (+9 more)

### Community 10 - "control_plane.rs"
Cohesion: 0.09
Nodes (53): a_backup_is_made_every_day_and_old_ones_are_deleted(), a_deploy_interrupted_while_building_builds_again_after_a_restart(), a_failed_boot_is_recorded_with_its_error(), a_failed_build_reports_its_output_and_the_previous_deployment_keeps_serving(), a_missing_database_image_or_a_database_that_never_starts_fails_the_deploy(), a_missing_runtime_image_is_reported_with_its_code(), an_app_that_never_answers_fails_its_health_check_and_keeps_its_console(), an_app_volume_keeps_its_data_unless_asked() (+45 more)

### Community 11 - "AppError"
Cohesion: 0.14
Nodes (3): AppError, Coded, Refused

### Community 12 - "deploy.rs"
Cohesion: 0.11
Nodes (21): app_size(), append_logs(), event(), set_current_deployment(), set_deployment_host(), set_deployment_size(), build(), DEFAULT_MEM_MIB (+13 more)

### Community 13 - "analyzer"
Cohesion: 0.25
Nodes (11): analyzer, api, builder, cli, firecracker, hostagent, mcp, network (+3 more)

### Community 14 - "proto/src/lib.rs"
Cohesion: 0.06
Nodes (38): all_sources(), create(), DAILY, expired(), list(), names(), old_backups_expire_but_never_the_newest_of_a_live_volume(), PRE_RESTORE (+30 more)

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

### Community 23 - ".drop"
Cohesion: 0.19
Nodes (8): guest_sync(), new_backup_id(), one_operation_at_a_time_on_a_volume(), OpError, Conflict, Failed, NotFound, stopped_info()

### Community 24 - "services"
Cohesion: 0.33
Nodes (5): image, services, cache, web, build

### Community 26 - "hostagent/src/routes.rs"
Cohesion: 0.15
Nodes (35): ApiResult, check_backup_id(), check_id(), check_image(), check_mount(), check_size(), create_backup(), create_vm() (+27 more)

### Community 28 - "guest/src/main.rs"
Cohesion: 0.20
Nodes (13): file_checks_are_limited_to_run(), handle(), health(), json_escape(), main(), oom_kills(), oom_kills_are_read_from_vmstat(), parse_file_check() (+5 more)

### Community 29 - "Engine"
Cohesion: 0.22
Nodes (12): DATA_MOUNT, Engine, engine(), ENGINES, FERRETDB, ferretdb_serves_mongodb_clients(), MYSQL, mysql_names_fit_its_limits() (+4 more)

### Community 30 - "AppState"
Cohesion: 0.21
Nodes (3): AppState, test_state(), BuildResult

### Community 31 - "secrets.rs"
Cohesion: 0.14
Nodes (8): aad(), delete_scope(), get(), get_or_create(), SecretKey, the_key_file_is_created_once_and_private(), values_decrypt_only_with_the_same_key_scope_and_name(), write_private()

### Community 32 - "hostagent.rs"
Cohesion: 0.07
Nodes (55): attached_to(), check_mount(), delete_data(), mount_points(), put(), RESERVED, get_service(), ServiceRow (+47 more)

### Community 33 - "build-runtime.sh"
Cohesion: 0.70
Nodes (3): add_pgdg(), in_chroot(), build-runtime.sh script

### Community 34 - "firecracker/src/vm.rs"
Cohesion: 0.27
Nodes (10): api_socket_in(), api_socket_of(), DEFAULT_BOOT_ARGS, find_orphans(), NetSpec, spawn_and_boot(), stop_orphan(), the_api_socket_is_read_from_a_firecracker_command_line() (+2 more)

### Community 35 - "db.rs"
Cohesion: 0.13
Nodes (31): Manifest, resize(), app_volumes(), AppVolumeRow, connect(), delete_app_volume(), delete_project(), delete_service() (+23 more)

### Community 36 - "VolumeInfo"
Cohesion: 0.12
Nodes (13): a_volume_is_restored_from_its_backup_and_never_shrinks(), Backups, debugfs(), check_fs(), copy_disk(), MAX_MIB, Meta, MIN_MIB (+5 more)

### Community 37 - "network/src/lib.rs"
Cohesion: 0.08
Nodes (35): ActionType, FlushMetrics, InstanceStart, SendCtrlAltDel, BootSource, Drive, InstanceAction, MachineConfig (+27 more)

### Community 38 - "DeploymentStatus"
Cohesion: 0.09
Nodes (22): classify_vm_ids(), clear_current_if(), fail_deployment(), fail_or_transition(), set_deployment_status(), touch_host(), transition_deployment(), vm_services() (+14 more)

### Community 39 - "CreateVmRequest"
Cohesion: 0.26
Nodes (6): load_all(), path(), remove(), save(), SavedSpec, specs_round_trip()

### Community 40 - "LogKind"
Cohesion: 0.29
Nodes (6): latest_with_logs(), read_logs(), LogKind, Build, Deploy, Runtime

### Community 41 - "AppError"
Cohesion: 0.26
Nodes (3): AppError, ARTIFACT_MISSING, IMAGE_MISSING

### Community 42 - "jobs.rs"
Cohesion: 0.19
Nodes (14): get_deployment(), cancel_queued(), cancel_queued_in(), claim(), complete(), enqueue_deploy(), fail(), has_running() (+6 more)

### Community 45 - "ReserveError"
Cohesion: 0.38
Nodes (4): ReserveError, Exists, NoCapacity, VolumeBusy

### Community 46 - "ServicesMode"
Cohesion: 0.40
Nodes (3): ServicesMode, Shared, Vm

### Community 48 - "context"
Cohesion: 0.18
Nodes (8): provision(), Provisioned, Pending, Ready, provision(), ident_is_sql_safe(), random_hex(), sql_ident()

### Community 49 - "helpers.sh"
Cohesion: 0.31
Nodes (6): app(), ca(), CA_DATABASE_URL, dbip(), lastbackup(), helpers.sh script

### Community 51 - "hostagent/src/main.rs"
Cohesion: 0.50
Nodes (3): main(), shutdown_signal(), router()

### Community 57 - "cli/src/main.rs"
Cohesion: 0.18
Nodes (8): Format, Json, Text, main(), parse_size(), print_backups(), print_output(), sizes()

### Community 58 - "run"
Cohesion: 0.30
Nodes (11): call(), Cli, exit_for(), Failure, Output, Backups, Json, Lines (+3 more)

### Community 59 - "python-mysql/main.py"
Cohesion: 0.16
Nodes (3): root(), connect(), root()

### Community 60 - "python-fastapi-postgres/main.py"
Cohesion: 0.33
Nodes (6): add_note(), check_database(), connect(), index(), list_notes(), vector()

### Community 62 - "ServiceCmd"
Cohesion: 0.33
Nodes (6): ServiceCmd, Add, Logs, Remove, Resize, Show

### Community 64 - "BackupCmd"
Cohesion: 0.50
Nodes (4): BackupCmd, Create, Delete, Restore

### Community 65 - "LogKindArg"
Cohesion: 0.50
Nodes (4): LogKindArg, Build, Deploy, Runtime

### Community 66 - "VolumeCmd"
Cohesion: 0.50
Nodes (4): VolumeCmd, Add, Remove, Resize

## Knowledge Gaps
- **92 isolated node(s):** `Docker`, `Go`, `Node`, `Python`, `Rust` (+87 more)
  These have ≤1 connection - possible missing edges. (Counts symbols only; 311 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **14 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `ServiceKind` connect `analyzer/src/lib.rs` to `hostagent.rs`, `db.rs`, `AppState`, `proto/src/lib.rs`, `context`, `Engine`?**
  _High betweenness centrality (0.047) - this node is a cross-community bridge._
- **What connects `Docker`, `Go`, `Node` to the rest of the system?**
  _92 weakly-connected nodes found - possible missing edges._
- **Should `analyzer/src/lib.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.059562841530054644 - nodes in this community are weakly interconnected._
- **Why does `VmInfo` connect `hostagent.rs` to `Deployment`, `db.rs`, `state.rs`, `CreateVmRequest`, `control_plane.rs`, `deploy.rs`, `proto/src/lib.rs`, `.drop`, `hostagent/src/routes.rs`?**
  _High betweenness centrality (0.041) - this node is a cross-community bridge._
- **Should `state.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.0873440285204991 - nodes in this community are weakly interconnected._
- **Why does `AppState` connect `AppState` to `hostagent.rs`, `analyzer/src/lib.rs`, `db.rs`, `DeploymentStatus`, `jobs.rs`, `deploy.rs`, `proto/src/lib.rs`, `api/src/auth.rs`?**
  _High betweenness centrality (0.039) - this node is a cross-community bridge._
- **Should `AppState` be split into smaller, more focused modules?**
  _Cohesion score 0.08720596672403902 - nodes in this community are weakly interconnected._
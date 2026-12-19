# Graph Report - cloud-agent  (2026-12-20)

## Corpus Check
- 91 files · ~82,989 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 8 file(s) not represented in the graph (top: (none) 4, .example 3, .prisma 1)

## Summary
- 1218 nodes · 3265 edges · 59 communities (46 shown, 13 thin omitted)
- Extraction: 98% EXTRACTED · 2% INFERRED · 0% AMBIGUOUS · INFERRED: 75 edges (avg confidence: 0.84)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `3d4058ea`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- analyzer/src/lib.rs
- services/src/lib.rs
- .boot_vm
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
- Json
- network/src/lib.rs
- api/src/auth.rs
- node-express-pg/package.json
- dev-hostagent.sh
- dev-api.sh
- setup-graphify.sh
- guest
- nextjs-prisma-auth/package.json
- node-express-mongo/package.json
- api/src/lib.rs
- .reserve
- hostagent/src/routes.rs
- guest/src/main.rs
- dbvm.rs
- AppState
- secrets.rs
- proto/src/lib.rs
- build-runtime.sh
- run_once
- db.rs
- VolumeInfo
- firecracker/src/vm.rs
- DeploymentStatus
- specs.rs
- LogKind
- AppError
- jobs.rs
- ca-postgres.sh
- ca-valkey.sh
- all_sources
- context
- helpers.sh
- Client
- hostagent/src/main.rs
- ca-ferretdb.sh
- ca-mysql.sh
- python-fastapi-postgres/main.py
- cli/src/main.rs
- run
- ServiceCmd
- BackupCmd
- LogKindArg
- VolumeCmd

## God Nodes (most connected - your core abstractions)
1. `AppState` - 86 edges
2. `AppState` - 65 edges
3. `VmInfo` - 34 edges
4. `ApiResult` - 34 edges
5. `run()` - 32 edges
6. `ApiResult` - 30 edges
7. `VolumeInfo` - 29 edges
8. `ServiceKind` - 27 edges
9. `DeploymentStatus` - 25 edges
10. `project()` - 23 edges

## Surprising Connections (you probably didn't know these)
- `release_volume()` --references--> `AppVolumeRow`  [INFERRED]
  crates/api/src/deploy.rs → crates/api/src/db.rs
- `password()` --calls--> `random_hex()`  [INFERRED]
  crates/api/src/dbvm.rs → crates/services/src/util.rs
- `missing_directory_is_an_error()` --calls--> `analyze()`  [INFERRED]
  crates/analyzer/tests/fixtures.rs → crates/analyzer/src/lib.rs
- `python_without_dependencies_needs_no_build()` --calls--> `analyze()`  [INFERRED]
  crates/analyzer/tests/fixtures.rs → crates/analyzer/src/lib.rs
- `vm_ready()` --calls--> `tcp_open()`  [EXTRACTED]
  crates/hostagent/src/routes.rs → crates/hostagent/src/state.rs

## Import Cycles
- 1-file cycle: `crates/api/src/appvolume.rs -> crates/api/src/appvolume.rs`
- 2-file cycle: `crates/api/src/dbvm.rs -> crates/api/src/routes.rs -> crates/api/src/dbvm.rs`
- 2-file cycle: `crates/services/src/lib.rs -> crates/services/src/util.rs -> crates/services/src/lib.rs`
- 3-file cycle: `crates/api/src/config.rs -> crates/api/src/secrets.rs -> crates/api/src/lib.rs -> crates/api/src/config.rs`
- 3-file cycle: `crates/api/src/dbvm.rs -> crates/api/src/routes.rs -> crates/api/src/reconcile.rs -> crates/api/src/dbvm.rs`
- 3-file cycle: `crates/api/src/backups.rs -> crates/api/src/dbvm.rs -> crates/api/src/routes.rs -> crates/api/src/backups.rs`

## Communities (59 total, 13 thin omitted)

### Community 0 - "analyzer/src/lib.rs"
Cohesion: 0.07
Nodes (48): analyze(), analyze_compose(), analyze_env_files(), analyze_node(), analyze_prisma(), analyze_python(), COMPOSE_FILES, ENV_FILES (+40 more)

### Community 1 - "services/src/lib.rs"
Cohesion: 0.18
Nodes (7): provision(), Provisioned, Pending, Ready, ServicesMode, Shared, Vm

### Community 2 - ".boot_vm"
Cohesion: 0.15
Nodes (9): build_outcomes(), BuildOutcome, Disk, Fresh, Keep, move_file(), output(), BuildRequest (+1 more)

### Community 3 - "result"
Cohesion: 0.29
Nodes (7): provision(), provision(), ServicesConfig, provision(), provision(), provision(), provision()

### Community 4 - "state.rs"
Cohesion: 0.08
Nodes (19): a_node_heap_error_is_found_in_the_console(), BUILD_LOG_LINES, durable_vms_back_off_when_they_keep_failing(), GUEST_AGENT_PORT, guest_agent_responses_are_parsed(), guest_fetch(), guest_get(), guest_health() (+11 more)

### Community 5 - "AppState"
Cohesion: 0.08
Nodes (81): attached_to(), check_mount(), delete_data(), info(), mount_points(), put(), RESERVED, resize() (+73 more)

### Community 6 - "CreateVmRequest"
Cohesion: 0.12
Nodes (16): ActiveLink, allow(), DownVm, Inner, new_backup_id(), one_operation_at_a_time_on_a_volume(), OpError, Conflict (+8 more)

### Community 7 - "builder/src/lib.rs"
Cohesion: 0.10
Nodes (38): app_mounts_dropin(), APP_UNIT, bake(), BakeSpec, BUILD_COMMAND_FILE, build_command_file(), build_files_record_the_result_and_reboot(), BUILD_SCRIPT (+30 more)

### Community 8 - "mcp/src/main.rs"
Cohesion: 0.21
Nodes (10): api(), call_tool(), Ctx, DEFAULT_PROTOCOL, main(), rpc_error(), rpc_result(), SERVER_NAME (+2 more)

### Community 9 - "Cmd"
Cohesion: 0.12
Nodes (17): Cmd, Analyze, Backups, Create, Delete, Deploy, Deployments, Logs (+9 more)

### Community 10 - "control_plane.rs"
Cohesion: 0.08
Nodes (56): Running, a_backup_is_made_every_day_and_old_ones_are_deleted(), a_delete_that_failed_halfway_can_be_finished_or_undone(), a_deploy_interrupted_while_building_builds_again_after_a_restart(), a_failed_boot_is_recorded_with_its_error(), a_failed_build_reports_its_output_and_the_previous_deployment_keeps_serving(), a_missing_database_image_or_a_database_that_never_starts_fails_the_deploy(), a_missing_runtime_image_is_reported_with_its_code() (+48 more)

### Community 11 - "AppError"
Cohesion: 0.14
Nodes (3): AppError, Coded, Refused

### Community 12 - "deploy.rs"
Cohesion: 0.14
Nodes (19): append_logs(), event(), get_app_volume(), get_deployment(), get_project(), list_services(), host_of(), wanted_kinds() (+11 more)

### Community 13 - "Json"
Cohesion: 0.18
Nodes (11): DeploymentRow, deployments_in_status(), insert_project(), latest_deployment_with_vm(), list_projects(), ProjectRow, set_deployment_build(), set_deployment_vm() (+3 more)

### Community 14 - "network/src/lib.rs"
Cohesion: 0.22
Nodes (15): a_link_allows_one_port_from_one_tap_to_another(), allow_link(), create_tap(), default_route_iface(), delete_tap(), ensure_rule(), every_index_gets_its_own_subnet_tap_and_mac(), index_matches_fcnet_setup_convention() (+7 more)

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

### Community 24 - ".reserve"
Cohesion: 0.38
Nodes (4): ReserveError, Exists, NoCapacity, VolumeBusy

### Community 26 - "hostagent/src/routes.rs"
Cohesion: 0.15
Nodes (36): ApiResult, check_backup_id(), check_id(), check_image(), check_mount(), check_size(), create_backup(), create_vm() (+28 more)

### Community 28 - "guest/src/main.rs"
Cohesion: 0.20
Nodes (13): file_checks_are_limited_to_run(), handle(), health(), json_escape(), main(), oom_kills(), oom_kills_are_read_from_vmstat(), parse_file_check() (+5 more)

### Community 29 - "dbvm.rs"
Cohesion: 0.05
Nodes (45): image, image, services, cache, db, web, build, ensure_vm() (+37 more)

### Community 30 - "AppState"
Cohesion: 0.18
Nodes (6): Config, router(), AppState, BuildWatch, reserve_honours_the_preferred_index_and_attached_volumes(), test_state()

### Community 31 - "secrets.rs"
Cohesion: 0.14
Nodes (8): aad(), delete_scope(), get(), get_or_create(), SecretKey, the_key_file_is_created_once_and_private(), values_decrypt_only_with_the_same_key_scope_and_name(), write_private()

### Community 32 - "proto/src/lib.rs"
Cohesion: 0.05
Nodes (62): DAILY, expired(), list(), names(), old_backups_expire_but_never_the_newest_of_a_live_volume(), PRE_RESTORE, run_due(), spawn_loop() (+54 more)

### Community 33 - "build-runtime.sh"
Cohesion: 0.70
Nodes (3): add_pgdg(), in_chroot(), build-runtime.sh script

### Community 34 - "run_once"
Cohesion: 0.16
Nodes (10): classify_vm_ids(), clear_current_if(), connect(), touch_host(), upsert_host(), warn_deployment(), out_of_memory_message(), start() (+2 more)

### Community 35 - "db.rs"
Cohesion: 0.18
Nodes (21): app_size(), delete_app_volume(), delete_project(), delete_service(), DEPLOYMENT_COLUMNS, kind_str(), mark_service_removing(), record_vm_service() (+13 more)

### Community 36 - "VolumeInfo"
Cohesion: 0.12
Nodes (13): a_volume_is_restored_from_its_backup_and_never_shrinks(), Backups, debugfs(), check_fs(), copy_disk(), MAX_MIB, Meta, MIN_MIB (+5 more)

### Community 37 - "firecracker/src/vm.rs"
Cohesion: 0.06
Nodes (32): ActionType, FlushMetrics, InstanceStart, SendCtrlAltDel, BootSource, Drive, InstanceAction, MachineConfig (+24 more)

### Community 38 - "DeploymentStatus"
Cohesion: 0.13
Nodes (14): fail_deployment(), fail_or_transition(), set_deployment_status(), transition_deployment(), DeploymentStatus, Booting, Building, Cancelled (+6 more)

### Community 39 - "specs.rs"
Cohesion: 0.62
Nodes (6): load_all(), path(), remove(), save(), SavedSpec, specs_round_trip()

### Community 40 - "LogKind"
Cohesion: 0.29
Nodes (6): latest_with_logs(), read_logs(), LogKind, Build, Deploy, Runtime

### Community 41 - "AppError"
Cohesion: 0.26
Nodes (3): AppError, ARTIFACT_MISSING, IMAGE_MISSING

### Community 42 - "jobs.rs"
Cohesion: 0.21
Nodes (13): cancel_queued(), cancel_queued_in(), claim(), complete(), enqueue_deploy(), fail(), has_running(), Job (+5 more)

### Community 45 - "all_sources"
Cohesion: 0.50
Nodes (5): all_sources(), Source, sources(), app_volumes(), vm_services()

### Community 48 - "context"
Cohesion: 0.33
Nodes (4): provision(), ident_is_sql_safe(), random_hex(), sql_ident()

### Community 49 - "helpers.sh"
Cohesion: 0.31
Nodes (6): app(), ca(), CA_DATABASE_URL, dbip(), lastbackup(), helpers.sh script

### Community 56 - "python-fastapi-postgres/main.py"
Cohesion: 0.06
Nodes (13): Handler, add_note(), check_database(), connect(), index(), list_notes(), vector(), Handler (+5 more)

### Community 57 - "cli/src/main.rs"
Cohesion: 0.18
Nodes (8): Format, Json, Text, main(), parse_size(), print_backups(), print_output(), sizes()

### Community 58 - "run"
Cohesion: 0.30
Nodes (11): call(), Cli, exit_for(), Failure, Output, Backups, Json, Lines (+3 more)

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
- **92 isolated node(s):** `Ready`, `Never`, `Exited`, `Crashloop`, `Docker` (+87 more)
  These have ≤1 connection - possible missing edges. (Counts symbols only; 319 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **13 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `AppState` connect `AppState` to `proto/src/lib.rs`, `run_once`, `jobs.rs`, `control_plane.rs`, `deploy.rs`, `all_sources`, `api/src/auth.rs`, `api/src/lib.rs`, `dbvm.rs`?**
  _High betweenness centrality (0.060) - this node is a cross-community bridge._
- **What connects `Ready`, `Never`, `Exited` to the rest of the system?**
  _92 weakly-connected nodes found - possible missing edges._
- **Should `analyzer/src/lib.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.06604324956165984 - nodes in this community are weakly interconnected._
- **Why does `VmInfo` connect `proto/src/lib.rs` to `.boot_vm`, `db.rs`, `state.rs`, `AppState`, `CreateVmRequest`, `control_plane.rs`, `Json`, `hostagent/src/routes.rs`, `dbvm.rs`?**
  _High betweenness centrality (0.059) - this node is a cross-community bridge._
- **Should `.boot_vm` be split into smaller, more focused modules?**
  _Cohesion score 0.14705882352941177 - nodes in this community are weakly interconnected._
- **Why does `RunningVm` connect `firecracker/src/vm.rs` to `.boot_vm`, `state.rs`, `CreateVmRequest`?**
  _High betweenness centrality (0.037) - this node is a cross-community bridge._
- **Should `state.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.08377896613190731 - nodes in this community are weakly interconnected._
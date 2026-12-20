# Graph Report - cloud-agent  (2026-12-20)

## Corpus Check
- 96 files · ~96,507 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 8 file(s) not represented in the graph (top: (none) 4, .example 3, .prisma 1)

## Summary
- 1355 nodes · 3700 edges · 72 communities (53 shown, 19 thin omitted)
- Extraction: 98% EXTRACTED · 2% INFERRED · 0% AMBIGUOUS · INFERRED: 85 edges (avg confidence: 0.84)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `ee49ec5d`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- analyzer/src/lib.rs
- ServicesMode
- .drop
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
- DeploymentRow
- network/src/lib.rs
- api/src/auth.rs
- node-express-pg/package.json
- dev-hostagent.sh
- dev-api.sh
- setup-graphify.sh
- guest
- nextjs-prisma-auth/package.json
- node-express-mongo/package.json
- garage.rs
- .reserve
- hostagent/src/routes.rs
- guest/src/main.rs
- Engine
- path
- secrets.rs
- hostagent.rs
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
- api/src/config.rs
- python-photos/main.py
- WorkloadKind
- context
- helpers.sh
- Provisioned
- hostagent/src/main.rs
- os
- ca-ferretdb.sh
- ca-mysql.sh
- api/src/storage.rs
- Json
- cli/src/main.rs
- run
- python-mysql/main.py
- services/src/storage.rs
- proto
- ServiceCmd
- python-fastapi-postgres/main.py
- BackupCmd
- LogKindArg
- VolumeCmd
- services
- python-notes-volume/app.py
- StorageCmd
- ca-garage.sh
- python-memory/app.py

## God Nodes (most connected - your core abstractions)
1. `AppState` - 110 edges
2. `AppState` - 67 edges
3. `ServiceKind` - 44 edges
4. `VmInfo` - 42 edges
5. `ApiResult` - 38 edges
6. `run()` - 32 edges
7. `ApiResult` - 30 edges
8. `VolumeInfo` - 29 edges
9. `DeploymentStatus` - 25 edges
10. `Host` - 25 edges

## Surprising Connections (you probably didn't know these)
- `vm_ready()` --calls--> `tcp_open()`  [EXTRACTED]
  crates/hostagent/src/routes.rs → crates/hostagent/src/state.rs
- `GARAGE` --references--> `Engine`  [EXTRACTED]
  crates/services/src/storage.rs → crates/services/src/vm.rs
- `release_volume()` --references--> `AppVolumeRow`  [INFERRED]
  crates/api/src/deploy.rs → crates/api/src/db.rs
- `volume_row()` --references--> `AppVolumeRow`  [INFERRED]
  crates/api/src/routes.rs → crates/api/src/db.rs
- `missing_directory_is_an_error()` --calls--> `analyze()`  [INFERRED]
  crates/analyzer/tests/fixtures.rs → crates/analyzer/src/lib.rs

## Import Cycles
- 1-file cycle: `crates/api/src/appvolume.rs -> crates/api/src/appvolume.rs`
- 2-file cycle: `crates/api/src/dbvm.rs -> crates/api/src/storage.rs -> crates/api/src/dbvm.rs`
- 2-file cycle: `crates/services/src/lib.rs -> crates/services/src/util.rs -> crates/services/src/lib.rs`
- 3-file cycle: `crates/api/src/config.rs -> crates/api/src/secrets.rs -> crates/api/src/lib.rs -> crates/api/src/config.rs`

## Communities (72 total, 19 thin omitted)

### Community 0 - "analyzer/src/lib.rs"
Cohesion: 0.06
Nodes (48): analyze(), analyze_compose(), analyze_env_files(), analyze_node(), analyze_prisma(), analyze_python(), COMPOSE_FILES, ENV_FILES (+40 more)

### Community 1 - "ServicesMode"
Cohesion: 0.40
Nodes (3): ServicesMode, Shared, Vm

### Community 2 - ".drop"
Cohesion: 0.23
Nodes (7): new_backup_id(), one_operation_at_a_time_on_a_volume(), OpError, Conflict, Failed, NotFound, stopped_info()

### Community 3 - "result"
Cohesion: 0.26
Nodes (6): provision(), provision(), ServicesConfig, provision(), provision(), provision()

### Community 4 - "state.rs"
Cohesion: 0.07
Nodes (28): a_node_heap_error_is_found_in_the_console(), BUILD_LOG_LINES, build_outcomes(), BuildOutcome, BuildWatch, Disk, Fresh, Keep (+20 more)

### Community 5 - "AppState"
Cohesion: 0.06
Nodes (97): info(), create(), list(), restore(), get_service(), list_deployments(), list_services(), parse_kind() (+89 more)

### Community 6 - "CreateVmRequest"
Cohesion: 0.12
Nodes (15): router(), a_vm_created_again_waits_until_the_old_one_is_completely_removed(), ActiveLink, allow(), AppState, DownVm, Inner, ParkedVm (+7 more)

### Community 7 - "builder/src/lib.rs"
Cohesion: 0.10
Nodes (38): app_mounts_dropin(), APP_UNIT, bake(), BakeSpec, BUILD_COMMAND_FILE, build_command_file(), build_files_record_the_result_and_reboot(), BUILD_SCRIPT (+30 more)

### Community 8 - "mcp/src/main.rs"
Cohesion: 0.13
Nodes (11): Client, api(), call_tool(), Ctx, DEFAULT_PROTOCOL, main(), rpc_error(), rpc_result() (+3 more)

### Community 9 - "Cmd"
Cohesion: 0.11
Nodes (18): Cmd, Analyze, Backups, Create, Delete, Deploy, Deployments, Logs (+10 more)

### Community 10 - "control_plane.rs"
Cohesion: 0.07
Nodes (67): LOCAL_HOST, Running, a_backup_is_made_every_day_and_old_ones_are_deleted(), a_delete_that_failed_halfway_can_be_finished_or_undone(), a_deploy_interrupted_while_building_builds_again_after_a_restart(), a_failed_boot_is_recorded_with_its_error(), a_failed_build_reports_its_output_and_the_previous_deployment_keeps_serving(), a_lost_storage_vm_is_repaired_and_a_cut_off_delete_can_be_finished() (+59 more)

### Community 11 - "AppError"
Cohesion: 0.15
Nodes (3): AppError, Coded, Refused

### Community 12 - "deploy.rs"
Cohesion: 0.15
Nodes (19): app_size(), append_logs(), event(), get_deployment(), get_project(), set_current_deployment(), set_deployment_size(), build() (+11 more)

### Community 13 - "DeploymentRow"
Cohesion: 0.29
Nodes (6): DeploymentRow, deployments_in_status(), latest_deployment(), latest_deployment_with_vm(), set_deployment_build(), BuildSummary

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

### Community 23 - "garage.rs"
Cohesion: 0.11
Nodes (17): amz_date(), Bucket, dates(), Garage, GarageError, generated_keys_are_different_each_time(), hex(), hmac_sha256() (+9 more)

### Community 24 - ".reserve"
Cohesion: 0.38
Nodes (4): ReserveError, Exists, NoCapacity, VolumeBusy

### Community 26 - "hostagent/src/routes.rs"
Cohesion: 0.15
Nodes (36): ApiResult, check_backup_id(), check_id(), check_image(), check_mount(), check_size(), create_backup(), create_vm() (+28 more)

### Community 28 - "guest/src/main.rs"
Cohesion: 0.19
Nodes (13): file_checks_are_limited_to_run(), handle(), health(), json_escape(), main(), oom_kills(), oom_kills_are_read_from_vmstat(), parse_file_check() (+5 more)

### Community 29 - "Engine"
Cohesion: 0.22
Nodes (12): DATA_MOUNT, Engine, engine(), ENGINES, FERRETDB, ferretdb_serves_mongodb_clients(), MYSQL, mysql_names_fit_its_limits() (+4 more)

### Community 31 - "secrets.rs"
Cohesion: 0.14
Nodes (8): aad(), delete_scope(), get(), get_or_create(), SecretKey, the_key_file_is_created_once_and_private(), values_decrypt_only_with_the_same_key_scope_and_name(), write_private()

### Community 32 - "hostagent.rs"
Cohesion: 0.08
Nodes (48): attached_to(), check_mount(), delete_data(), mount_points(), put(), RESERVED, all_sources(), DAILY (+40 more)

### Community 33 - "build-runtime.sh"
Cohesion: 0.70
Nodes (3): add_pgdg(), in_chroot(), build-runtime.sh script

### Community 34 - "run_once"
Cohesion: 0.15
Nodes (10): classify_vm_ids(), clear_current_if(), connect(), touch_host(), upsert_host(), vm_services(), warn_deployment(), start() (+2 more)

### Community 35 - "db.rs"
Cohesion: 0.11
Nodes (36): Manifest, resize(), app_volumes(), AppVolumeRow, BucketService, delete_app_volume(), delete_project(), delete_service() (+28 more)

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

### Community 46 - "python-photos/main.py"
Cohesion: 0.13
Nodes (12): finish_upload(), get(), link(), links(), other(), page(), Photo, photos() (+4 more)

### Community 47 - "WorkloadKind"
Cohesion: 0.29
Nodes (5): wait_healthy(), WorkloadKind, Service, Web, Worker

### Community 48 - "context"
Cohesion: 0.38
Nodes (4): provision(), ident_is_sql_safe(), random_hex(), sql_ident()

### Community 49 - "helpers.sh"
Cohesion: 0.23
Nodes (7): app(), appip(), ca(), CA_DATABASE_URL, dbip(), lastbackup(), helpers.sh script

### Community 50 - "Provisioned"
Cohesion: 0.29
Nodes (5): provision(), Provisioned, Pending, Ready, provision()

### Community 55 - "api/src/storage.rs"
Cohesion: 0.08
Nodes (41): bucket_count(), record_storage_node(), ensure_vm(), ERROR_TAIL_LINES, password(), PROBE_INTERVAL, provision(), Provisioned (+33 more)

### Community 57 - "cli/src/main.rs"
Cohesion: 0.18
Nodes (8): Format, Json, Text, main(), parse_size(), print_backups(), print_output(), sizes()

### Community 58 - "run"
Cohesion: 0.30
Nodes (11): call(), Cli, exit_for(), Failure, Output, Backups, Json, Lines (+3 more)

### Community 60 - "services/src/storage.rs"
Cohesion: 0.24
Nodes (8): ADMIN_PORT, app_env(), apps_get_the_names_s3_libraries_read(), bucket_name(), every_project_name_gives_a_valid_bucket_name(), GARAGE, REGION, VM_ID

### Community 61 - "proto"
Cohesion: 0.25
Nodes (11): analyzer, api, builder, cli, firecracker, hostagent, mcp, network (+3 more)

### Community 62 - "ServiceCmd"
Cohesion: 0.33
Nodes (6): ServiceCmd, Add, Logs, Remove, Resize, Show

### Community 63 - "python-fastapi-postgres/main.py"
Cohesion: 0.38
Nodes (6): add_note(), check_database(), connect(), index(), list_notes(), vector()

### Community 64 - "BackupCmd"
Cohesion: 0.50
Nodes (4): BackupCmd, Create, Delete, Restore

### Community 65 - "LogKindArg"
Cohesion: 0.50
Nodes (4): LogKindArg, Build, Deploy, Runtime

### Community 66 - "VolumeCmd"
Cohesion: 0.50
Nodes (4): VolumeCmd, Add, Remove, Resize

### Community 67 - "services"
Cohesion: 0.25
Nodes (7): image, image, services, cache, db, web, build

### Community 69 - "StorageCmd"
Cohesion: 0.50
Nodes (4): StorageCmd, Add, Remove, Show

## Knowledge Gaps
- **97 isolated node(s):** `NoCapacity`, `Fresh`, `Keep`, `Docker`, `Go` (+92 more)
  These have ≤1 connection - possible missing edges. (Counts symbols only; 345 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **19 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `ServiceKind` connect `analyzer/src/lib.rs` to `db.rs`, `AppState`, `context`, `Provisioned`, `api/src/storage.rs`, `Engine`?**
  _High betweenness centrality (0.054) - this node is a cross-community bridge._
- **What connects `NoCapacity`, `Fresh`, `Keep` to the rest of the system?**
  _97 weakly-connected nodes found - possible missing edges._
- **Should `analyzer/src/lib.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.061952074810052604 - nodes in this community are weakly interconnected._
- **Why does `AppState` connect `AppState` to `hostagent.rs`, `run_once`, `db.rs`, `jobs.rs`, `control_plane.rs`, `deploy.rs`, `api/src/config.rs`, `api/src/auth.rs`, `WorkloadKind`, `api/src/storage.rs`?**
  _High betweenness centrality (0.043) - this node is a cross-community bridge._
- **Should `state.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.06765327695560254 - nodes in this community are weakly interconnected._
- **Why does `VmInfo` connect `api/src/storage.rs` to `hostagent.rs`, `.drop`, `db.rs`, `state.rs`, `AppState`, `CreateVmRequest`, `control_plane.rs`, `DeploymentRow`, `WorkloadKind`, `hostagent/src/routes.rs`?**
  _High betweenness centrality (0.040) - this node is a cross-community bridge._
- **Should `AppState` be split into smaller, more focused modules?**
  _Cohesion score 0.06101949025487256 - nodes in this community are weakly interconnected._
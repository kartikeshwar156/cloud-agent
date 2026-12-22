# Graph Report - cloud-agent  (2026-12-20)

## Corpus Check
- 100 files · ~106,089 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 10 file(s) not represented in the graph (top: (none) 4, .example 3, .service 2)

## Summary
- 1455 nodes · 3999 edges · 73 communities (56 shown, 17 thin omitted)
- Extraction: 98% EXTRACTED · 2% INFERRED · 0% AMBIGUOUS · INFERRED: 80 edges (avg confidence: 0.82)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `c9376699`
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
- process.rs
- deploy.rs
- RunningVm
- firecracker/src/vm.rs
- api/src/auth.rs
- node-express-pg/package.json
- dev-hostagent.sh
- dev-api.sh
- setup-graphify.sh
- guest
- nextjs-prisma-auth/package.json
- node-express-mongo/package.json
- garage.rs
- AppState
- hostagent/src/routes.rs
- network/src/lib.rs
- Engine
- specs.rs
- secrets.rs
- hostagent.rs
- build-runtime.sh
- run_once
- db.rs
- VolumeInfo
- models.rs
- DeploymentStatus
- Client
- LogKind
- AppError
- jobs.rs
- ca-postgres.sh
- ca-valkey.sh
- duration
- python-photos/main.py
- Deployment
- context
- helpers.sh
- services/src/storage.rs
- hostagent/src/main.rs
- os
- ca-ferretdb.sh
- ca-mysql.sh
- api/src/storage.rs
- Json
- cli/src/main.rs
- run
- WorkloadKind
- Provisioned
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
- Kind
- install-services.sh

## God Nodes (most connected - your core abstractions)
1. `AppState` - 120 edges
2. `AppState` - 78 edges
3. `VmInfo` - 45 edges
4. `ServiceKind` - 44 edges
5. `ApiResult` - 39 edges
6. `run()` - 32 edges
7. `ApiResult` - 31 edges
8. `VolumeInfo` - 29 edges
9. `Host` - 26 edges
10. `project()` - 25 edges

## Surprising Connections (you probably didn't know these)
- `bucket_row()` --references--> `ServiceRow`  [INFERRED]
  crates/api/src/routes.rs → crates/api/src/db.rs
- `service_row()` --references--> `ServiceRow`  [INFERRED]
  crates/api/src/routes.rs → crates/api/src/db.rs
- `release_volume()` --references--> `AppVolumeRow`  [INFERRED]
  crates/api/src/deploy.rs → crates/api/src/db.rs
- `volume_row()` --references--> `AppVolumeRow`  [INFERRED]
  crates/api/src/routes.rs → crates/api/src/db.rs
- `password()` --calls--> `random_hex()`  [INFERRED]
  crates/api/src/dbvm.rs → crates/services/src/util.rs

## Import Cycles
- 1-file cycle: `crates/api/src/appvolume.rs -> crates/api/src/appvolume.rs`
- 2-file cycle: `crates/api/src/dbvm.rs -> crates/api/src/storage.rs -> crates/api/src/dbvm.rs`
- 2-file cycle: `crates/firecracker/src/lib.rs -> crates/firecracker/src/process.rs -> crates/firecracker/src/lib.rs`
- 2-file cycle: `crates/firecracker/src/lib.rs -> crates/firecracker/src/vm.rs -> crates/firecracker/src/lib.rs`
- 2-file cycle: `crates/services/src/lib.rs -> crates/services/src/util.rs -> crates/services/src/lib.rs`
- 3-file cycle: `crates/api/src/config.rs -> crates/api/src/secrets.rs -> crates/api/src/lib.rs -> crates/api/src/config.rs`
- 3-file cycle: `crates/firecracker/src/lib.rs -> crates/firecracker/src/vm.rs -> crates/firecracker/src/process.rs -> crates/firecracker/src/lib.rs`

## Communities (73 total, 17 thin omitted)

### Community 0 - "analyzer/src/lib.rs"
Cohesion: 0.06
Nodes (49): analyze(), analyze_compose(), analyze_env_files(), analyze_node(), analyze_prisma(), analyze_python(), COMPOSE_FILES, ENV_FILES (+41 more)

### Community 1 - "ServicesMode"
Cohesion: 0.40
Nodes (3): ServicesMode, Shared, Vm

### Community 2 - ".drop"
Cohesion: 0.23
Nodes (6): new_backup_id(), OpError, Conflict, Failed, NotFound, stopped_info()

### Community 3 - "result"
Cohesion: 0.24
Nodes (6): provision(), provision(), ServicesConfig, provision(), provision(), provision()

### Community 4 - "state.rs"
Cohesion: 0.06
Nodes (43): Config, a_node_heap_error_is_found_in_the_console(), a_vm_created_again_waits_until_the_old_one_is_completely_removed(), an_app_that_is_down_waits_for_its_database_and_is_given_up_in_the_end(), APP_BOOT_ATTEMPTS, BUILD_LOG_LINES, build_outcomes(), BuildOutcome (+35 more)

### Community 5 - "AppState"
Cohesion: 0.06
Nodes (88): info(), create(), list(), list_services(), delete_kept_data(), host_of(), info(), wanted_kinds() (+80 more)

### Community 6 - "CreateVmRequest"
Cohesion: 0.12
Nodes (15): ActiveLink, allow(), Dependency, Down, Running, DownVm, Inner, ParkedVm (+7 more)

### Community 7 - "builder/src/lib.rs"
Cohesion: 0.09
Nodes (38): app_mounts_dropin(), APP_UNIT, bake(), BakeSpec, BUILD_COMMAND_FILE, build_command_file(), build_files_record_the_result_and_reboot(), BUILD_SCRIPT (+30 more)

### Community 8 - "mcp/src/main.rs"
Cohesion: 0.21
Nodes (10): api(), call_tool(), Ctx, DEFAULT_PROTOCOL, main(), rpc_error(), rpc_result(), SERVER_NAME (+2 more)

### Community 9 - "Cmd"
Cohesion: 0.12
Nodes (16): Cmd, Analyze, Backups, Create, Delete, Deploy, Deployments, Logs (+8 more)

### Community 10 - "control_plane.rs"
Cohesion: 0.07
Nodes (69): Running, a_backup_is_made_every_day_and_old_ones_are_deleted(), a_delete_that_failed_halfway_can_be_finished_or_undone(), a_deploy_interrupted_while_building_builds_again_after_a_restart(), a_failed_boot_is_recorded_with_its_error(), a_failed_build_reports_its_output_and_the_previous_deployment_keeps_serving(), a_lost_storage_vm_is_repaired_and_a_cut_off_delete_can_be_finished(), a_missing_database_image_or_a_database_that_never_starts_fails_the_deploy() (+61 more)

### Community 11 - "process.rs"
Cohesion: 0.15
Nodes (8): Adopted, only_the_saved_process_is_taken_over(), Process, Adopted, Child, start_time(), start_time_in(), the_start_time_is_read_from_proc()

### Community 12 - "deploy.rs"
Cohesion: 0.11
Nodes (26): app_size(), append_logs(), clear_current_if(), event(), fail_deployment(), fail_or_transition(), get_deployment(), get_project() (+18 more)

### Community 14 - "firecracker/src/vm.rs"
Cohesion: 0.29
Nodes (12): adopt(), api_socket_in(), api_socket_of(), DEFAULT_BOOT_ARGS, find_orphans(), NetSpec, path_str(), spawn_and_boot() (+4 more)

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

### Community 24 - "AppState"
Cohesion: 0.12
Nodes (6): router(), AppState, Disk, Fresh, Keep, StopAllResult

### Community 26 - "hostagent/src/routes.rs"
Cohesion: 0.14
Nodes (38): ApiResult, check_backup_id(), check_id(), check_image(), check_mount(), check_size(), create_backup(), create_vm() (+30 more)

### Community 28 - "network/src/lib.rs"
Cohesion: 0.19
Nodes (20): a_link_allows_one_port_from_one_tap_to_another(), allow_link(), create_tap(), default_route_iface(), delete_tap(), ensure_rule(), every_index_gets_its_own_subnet_tap_and_mac(), index_matches_fcnet_setup_convention() (+12 more)

### Community 29 - "Engine"
Cohesion: 0.21
Nodes (13): GARAGE, DATA_MOUNT, Engine, engine(), ENGINES, FERRETDB, ferretdb_serves_mongodb_clients(), MYSQL (+5 more)

### Community 30 - "specs.rs"
Cohesion: 0.16
Nodes (7): load_all(), path(), remove(), save(), SavedSpec, specs_round_trip(), Restored

### Community 31 - "secrets.rs"
Cohesion: 0.07
Nodes (10): AppError, Refused, aad(), delete_scope(), get(), get_or_create(), SecretKey, the_key_file_is_created_once_and_private() (+2 more)

### Community 32 - "hostagent.rs"
Cohesion: 0.08
Nodes (48): attached_to(), check_mount(), delete_data(), mount_points(), put(), RESERVED, all_sources(), DAILY (+40 more)

### Community 33 - "build-runtime.sh"
Cohesion: 0.70
Nodes (3): add_pgdg(), in_chroot(), build-runtime.sh script

### Community 34 - "run_once"
Cohesion: 0.18
Nodes (10): classify_vm_ids(), connect(), touch_host(), upsert_host(), vm_services(), warn_deployment(), start(), Report (+2 more)

### Community 35 - "db.rs"
Cohesion: 0.10
Nodes (41): Manifest, resize(), app_volumes(), AppVolumeRow, bucket_count(), bucket_in_use(), BucketService, clear_stopped_current() (+33 more)

### Community 36 - "VolumeInfo"
Cohesion: 0.08
Nodes (26): a_volume_is_restored_from_its_backup_and_never_shrinks(), Backups, debugfs(), check_fs(), copy_disk(), MAX_MIB, Meta, MIN_MIB (+18 more)

### Community 37 - "models.rs"
Cohesion: 0.11
Nodes (20): ActionType, FlushMetrics, InstanceStart, SendCtrlAltDel, BootSource, Drive, InstanceAction, MachineConfig (+12 more)

### Community 38 - "DeploymentStatus"
Cohesion: 0.14
Nodes (11): set_deployment_status(), DeploymentStatus, Booting, Building, Cancelled, Failed, .IN_PROGRESS, Provisioning (+3 more)

### Community 40 - "LogKind"
Cohesion: 0.29
Nodes (6): latest_with_logs(), read_logs(), LogKind, Build, Deploy, Runtime

### Community 41 - "AppError"
Cohesion: 0.26
Nodes (3): AppError, ARTIFACT_MISSING, IMAGE_MISSING

### Community 42 - "jobs.rs"
Cohesion: 0.17
Nodes (16): cancel(), cancel_queued(), cancel_queued_in(), claim(), complete(), EndOnDrop, enqueue_deploy(), fail() (+8 more)

### Community 46 - "python-photos/main.py"
Cohesion: 0.13
Nodes (12): finish_upload(), get(), link(), links(), other(), page(), Photo, photos() (+4 more)

### Community 47 - "Deployment"
Cohesion: 0.22
Nodes (11): DeploymentRow, deployments_in_status(), latest_deployment(), latest_deployment_with_vm(), list_deployments(), list_projects(), set_deployment_build(), to_project() (+3 more)

### Community 48 - "context"
Cohesion: 0.36
Nodes (4): provision(), ident_is_sql_safe(), random_hex(), sql_ident()

### Community 49 - "helpers.sh"
Cohesion: 0.20
Nodes (8): app(), appip(), ca(), CA_DATABASE_URL, dbip(), lastbackup(), probe(), helpers.sh script

### Community 50 - "services/src/storage.rs"
Cohesion: 0.27
Nodes (7): ADMIN_PORT, app_env(), apps_get_the_names_s3_libraries_read(), bucket_name(), every_project_name_gives_a_valid_bucket_name(), REGION, VM_ID

### Community 51 - "hostagent/src/main.rs"
Cohesion: 0.60
Nodes (4): CLOSE_WITHIN, machine_is_going_down(), main(), shutdown_signal()

### Community 55 - "api/src/storage.rs"
Cohesion: 0.07
Nodes (50): get_service(), ServiceRow, ensure_vm(), ERROR_TAIL_LINES, password(), PROBE_INTERVAL, provision(), Provisioned (+42 more)

### Community 56 - "Json"
Cohesion: 0.10
Nodes (3): Handler, Handler, root()

### Community 57 - "cli/src/main.rs"
Cohesion: 0.18
Nodes (8): Format, Json, Text, main(), parse_size(), print_backups(), print_output(), sizes()

### Community 58 - "run"
Cohesion: 0.30
Nodes (11): call(), Cli, exit_for(), Failure, Output, Backups, Json, Lines (+3 more)

### Community 59 - "WorkloadKind"
Cohesion: 0.29
Nodes (5): wait_healthy(), WorkloadKind, Service, Web, Worker

### Community 60 - "Provisioned"
Cohesion: 0.29
Nodes (5): provision(), Provisioned, Pending, Ready, provision()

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

### Community 71 - "Kind"
Cohesion: 0.67
Nodes (3): Kind, Web, Worker

## Knowledge Gaps
- **101 isolated node(s):** `Ready`, `Never`, `Exited`, `Crashloop`, `Text` (+96 more)
  These have ≤1 connection - possible missing edges. (Counts symbols only; 372 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **17 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `AppState` connect `AppState` to `hostagent.rs`, `run_once`, `db.rs`, `jobs.rs`, `control_plane.rs`, `deploy.rs`, `duration`, `api/src/auth.rs`, `api/src/storage.rs`, `WorkloadKind`?**
  _High betweenness centrality (0.064) - this node is a cross-community bridge._
- **What connects `Ready`, `Never`, `Exited` to the rest of the system?**
  _101 weakly-connected nodes found - possible missing edges._
- **Should `analyzer/src/lib.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.059562841530054644 - nodes in this community are weakly interconnected._
- **Why does `VmInfo` connect `api/src/storage.rs` to `hostagent.rs`, `.drop`, `db.rs`, `state.rs`, `AppState`, `CreateVmRequest`, `control_plane.rs`, `Deployment`, `AppState`, `hostagent/src/routes.rs`, `WorkloadKind`, `specs.rs`?**
  _High betweenness centrality (0.057) - this node is a cross-community bridge._
- **Should `state.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.05868118572292801 - nodes in this community are weakly interconnected._
- **Why does `AppState` connect `AppState` to `.drop`, `state.rs`, `VolumeInfo`, `CreateVmRequest`, `hostagent/src/routes.rs`, `specs.rs`?**
  _High betweenness centrality (0.043) - this node is a cross-community bridge._
- **Should `AppState` be split into smaller, more focused modules?**
  _Cohesion score 0.05727136431784108 - nodes in this community are weakly interconnected._
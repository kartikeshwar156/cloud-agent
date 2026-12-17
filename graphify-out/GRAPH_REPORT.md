# Graph Report - cloud-agent  (2026-12-18)

## Corpus Check
- 70 files · ~42,657 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 8 file(s) not represented in the graph (top: (none) 4, .example 3, .prisma 1)

## Summary
- 771 nodes · 1759 edges · 30 communities (21 shown, 9 thin omitted)
- Extraction: 98% EXTRACTED · 2% INFERRED · 0% AMBIGUOUS · INFERRED: 30 edges (avg confidence: 0.85)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `2ac9dc7a`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- analyzer/src/lib.rs
- vm.rs
- db.rs
- result
- hostagent/src/routes.rs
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
- network/src/lib.rs
- mcp/src/main.rs
- build-runtime.sh

## God Nodes (most connected - your core abstractions)
1. `AppState` - 38 edges
2. `AppState` - 33 edges
3. `DeploymentStatus` - 25 edges
4. `run()` - 22 edges
5. `ServiceKind` - 19 edges
6. `Deployment` - 19 edges
7. `harness()` - 18 edges
8. `VmInfo` - 18 edges
9. `ServicesConfig` - 18 edges
10. `logs()` - 17 edges

## Surprising Connections (you probably didn't know these)
- `missing_directory_is_an_error()` --calls--> `analyze()`  [INFERRED]
  crates/analyzer/tests/fixtures.rs → crates/analyzer/src/lib.rs
- `python_without_dependencies_needs_no_build()` --calls--> `analyze()`  [INFERRED]
  crates/analyzer/tests/fixtures.rs → crates/analyzer/src/lib.rs
- `ServiceStatus` --references--> `ServiceKind`  [EXTRACTED]
  crates/proto/src/lib.rs → crates/analyzer/src/lib.rs
- `provision()` --references--> `ServiceKind`  [EXTRACTED]
  crates/services/src/lib.rs → crates/analyzer/src/lib.rs
- `Provisioned` --references--> `ServiceKind`  [EXTRACTED]
  crates/services/src/lib.rs → crates/analyzer/src/lib.rs

## Import Cycles
- None detected.

## Communities (30 total, 9 thin omitted)

### Community 0 - "analyzer/src/lib.rs"
Cohesion: 0.06
Nodes (46): analyze(), analyze_compose(), analyze_env_files(), analyze_node(), analyze_prisma(), analyze_python(), COMPOSE_FILES, ENV_FILES (+38 more)

### Community 1 - "vm.rs"
Cohesion: 0.06
Nodes (27): ActionType, FlushMetrics, InstanceStart, SendCtrlAltDel, BootSource, Drive, InstanceAction, MachineConfig (+19 more)

### Community 2 - "db.rs"
Cohesion: 0.06
Nodes (60): Manifest, append_logs(), classify_vm_ids(), clear_current_if(), connect(), delete_project(), DEPLOYMENT_COLUMNS, DeploymentRow (+52 more)

### Community 3 - "result"
Cohesion: 0.11
Nodes (17): Config, main(), provision(), provision(), provision(), Provisioned, Pending, Ready (+9 more)

### Community 4 - "hostagent/src/routes.rs"
Cohesion: 0.06
Nodes (55): agent_error(), build(), create_vm(), delete_build(), delete_vm(), json(), list_vms(), logs() (+47 more)

### Community 5 - "api/src/routes.rs"
Cohesion: 0.09
Nodes (33): latest_with_logs(), read_logs(), agent_url_for(), stop_current(), ApiResult, AppState, LOCAL_HOST, Report (+25 more)

### Community 6 - "Scheduler"
Cohesion: 0.26
Nodes (5): full_hosts_are_never_picked(), Host, host(), picks_least_loaded_host_with_room(), Scheduler

### Community 7 - "builder/src/lib.rs"
Cohesion: 0.11
Nodes (32): APP_UNIT, bake(), BakeSpec, BUILD_COMMAND_FILE, build_command_file(), build_files_record_the_result_and_reboot(), BUILD_SCRIPT, BUILD_SCRIPT_CONTENT (+24 more)

### Community 8 - "mcp/src/main.rs"
Cohesion: 0.12
Nodes (3): Handler, check_database(), index()

### Community 9 - "cli/src/main.rs"
Cohesion: 0.09
Nodes (32): call(), Cli, Cmd, Analyze, Create, Deploy, Deployments, Logs (+24 more)

### Community 10 - "control_plane.rs"
Cohesion: 0.11
Nodes (31): Running, a_deploy_interrupted_while_building_builds_again_after_a_restart(), a_failed_boot_is_recorded_with_its_error(), a_failed_build_reports_its_output_and_the_previous_deployment_keeps_serving(), a_missing_runtime_image_is_reported_with_its_code(), an_app_that_never_answers_fails_its_health_check_and_keeps_its_console(), bad_requests_are_rejected_before_queueing(), config() (+23 more)

### Community 11 - "jobs.rs"
Cohesion: 0.21
Nodes (13): cancel_queued(), cancel_queued_in(), claim(), complete(), enqueue_deploy(), fail(), has_running(), Job (+5 more)

### Community 13 - "analyzer"
Cohesion: 0.25
Nodes (11): analyzer, api, builder, cli, firecracker, hostagent, mcp, network (+3 more)

### Community 14 - "proto/src/lib.rs"
Cohesion: 0.09
Nodes (15): BOOT_FAILED, BUILD_FAILED, CONFLICT, DEPLOY_FAILED, ErrorBody, HEALTH_CHECK_FAILED, HOST_GATEWAY_PLACEHOLDER, IMAGE_MISSING (+7 more)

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

### Community 28 - "network/src/lib.rs"
Cohesion: 0.11
Nodes (19): create_tap(), default_route_iface(), delete_tap(), ensure_rule(), every_index_gets_its_own_subnet_tap_and_mac(), index_matches_fcnet_setup_convention(), run(), setup_host_networking() (+11 more)

### Community 29 - "mcp/src/main.rs"
Cohesion: 0.11
Nodes (13): AppError, ARTIFACT_MISSING, IMAGE_MISSING, api(), call_tool(), Ctx, DEFAULT_PROTOCOL, main() (+5 more)

## Knowledge Gaps
- **70 isolated node(s):** `Postgres`, `Mysql`, `Redis`, `Mongo`, `ObjectStorage` (+65 more)
  These have ≤1 connection - possible missing edges. (Counts symbols only; 231 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **9 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `AppState` connect `api/src/routes.rs` to `db.rs`, `result`, `Scheduler`, `control_plane.rs`, `jobs.rs`, `api/src/auth.rs`?**
  _High betweenness centrality (0.050) - this node is a cross-community bridge._
- **What connects `Postgres`, `Mysql`, `Redis` to the rest of the system?**
  _70 weakly-connected nodes found - possible missing edges._
- **Should `analyzer/src/lib.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.06390977443609022 - nodes in this community are weakly interconnected._
- **Why does `DeploymentStatus` connect `db.rs` to `jobs.rs`, `api/src/routes.rs`, `proto/src/lib.rs`?**
  _High betweenness centrality (0.035) - this node is a cross-community bridge._
- **Should `vm.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.06294326241134751 - nodes in this community are weakly interconnected._
- **Why does `WorkloadKind` connect `db.rs` to `hostagent/src/routes.rs`, `api/src/routes.rs`, `control_plane.rs`, `jobs.rs`, `proto/src/lib.rs`?**
  _High betweenness centrality (0.033) - this node is a cross-community bridge._
- **Should `db.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.06227106227106227 - nodes in this community are weakly interconnected._
//! The analyzer on small but realistic projects in `tests/fixtures/`.

use std::path::PathBuf;

use analyzer::{analyze, Manifest, Runtime, ServiceKind as S};

fn fixture(name: &str) -> Manifest {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
    analyze(&dir).unwrap_or_else(|e| panic!("analyzing {name}: {e:#}"))
}

fn kinds(m: &Manifest) -> Vec<S> {
    m.services.iter().map(|s| s.kind).collect()
}

#[test]
fn node_express_with_mongo_storage_and_email() {
    let m = fixture("node-express-mongo");
    assert_eq!(m.name, "node-express-mongo");
    assert_eq!(m.runtime, Runtime::Node);
    assert_eq!(m.port, 3000);
    assert_eq!(m.start_command.as_deref(), Some("node src/server.js"), "falls back to package.json main");
    assert_eq!(m.build_command.as_deref(), Some("npm ci"), "lockfile present, no build script");
    assert_eq!(m.image.as_deref(), Some("node22"));
    assert_eq!(kinds(&m), vec![S::Mongo, S::ObjectStorage, S::Email]);
    assert_eq!(m.env_keys, vec!["MONGODB_URI", "S3_BUCKET", "SMTP_HOST"]);
    // Evidence from both package.json and .env.example is kept.
    let mongo = &m.services[0].evidence;
    assert!(mongo.iter().any(|e| e.contains("mongoose")), "{mongo:?}");
    assert!(mongo.iter().any(|e| e.contains("MONGODB_URI")), "{mongo:?}");
}

#[test]
fn nextjs_with_prisma_postgres_auth_and_redis() {
    let m = fixture("nextjs-prisma-auth");
    assert_eq!(m.runtime, Runtime::Node);
    assert_eq!(m.start_command.as_deref(), Some("npx next start -p 3000"));
    assert_eq!(m.build_command.as_deref(), Some("npm install && npm run build"), "no lockfile; has a build script");
    assert_eq!(kinds(&m), vec![S::Postgres, S::Redis, S::Auth]);
    assert!(m.services[0].evidence.iter().any(|e| e.contains("prisma datasource provider \"postgresql\"")));
}

#[test]
fn fastapi_with_postgres_and_redis() {
    let m = fixture("python-fastapi-postgres-redis");
    assert_eq!(m.runtime, Runtime::Python);
    assert_eq!(m.port, 8000);
    assert_eq!(m.start_command.as_deref(), Some("uvicorn main:app --host 0.0.0.0 --port 8000"));
    assert_eq!(kinds(&m), vec![S::Postgres, S::Redis]);
    assert_eq!(m.build_command.as_deref(), Some("python3 -m venv .venv && .venv/bin/pip install -r requirements.txt"));
    assert_eq!(m.image.as_deref(), Some("python312"));
}

#[test]
fn flask_with_mysql_and_valkey_from_compose() {
    let m = fixture("flask-mysql-compose");
    assert_eq!(m.runtime, Runtime::Python);
    assert_eq!(m.start_command.as_deref(), Some("flask --app app run --host 0.0.0.0 --port 8000"));
    assert_eq!(kinds(&m), vec![S::Mysql, S::Redis]);
    let mysql = &m.services[0].evidence;
    assert!(mysql.iter().any(|e| e.contains("pymysql")), "requirement names are case-insensitive");
    assert!(mysql.iter().any(|e| e.contains("docker-compose.yml image \"mysql:8\"")));
}

#[test]
fn django_uses_manage_py() {
    let m = fixture("django-app");
    assert_eq!(m.start_command.as_deref(), Some("python3 manage.py runserver 0.0.0.0:8000"));
    assert_eq!(kinds(&m), vec![S::Postgres], "psycopg[binary] is psycopg");
}

#[test]
fn static_site_is_served_by_python() {
    let m = fixture("static-site");
    assert_eq!(m.runtime, Runtime::Static);
    assert_eq!(m.port, 8000);
    assert_eq!(m.start_command.as_deref(), Some("python3 -m http.server 8000"));
    assert!(m.services.is_empty());
    assert_eq!(m.build_command, None, "nothing to install");
    assert_eq!(m.image, None, "the base rootfs has python3");
}

#[test]
fn dockerfile_expose_sets_the_port() {
    let m = fixture("dockerfile-only");
    assert_eq!(m.runtime, Runtime::Docker);
    assert_eq!(m.port, 9090);
    assert_eq!(m.start_command, None);
}

#[test]
fn unknown_project_asks_for_a_start_command() {
    let m = fixture("empty-dir");
    assert_eq!(m.runtime, Runtime::Unknown);
    assert_eq!(m.start_command, None);
    assert!(m.notes.iter().any(|n| n.contains("could not detect a start command")));
}

#[test]
fn python_without_dependencies_needs_no_build() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/hello-python");
    let m = analyze(&dir).unwrap();
    assert_eq!(m.start_command.as_deref(), Some("python3 app.py"));
    assert_eq!(m.build_command, None);
    assert_eq!(m.image.as_deref(), Some("python312"));
}

#[test]
fn missing_directory_is_an_error() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/does-not-exist");
    assert!(analyze(&dir).is_err());
}

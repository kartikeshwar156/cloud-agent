//! Reads a project directory and produces a [`Manifest`]: runtime, start command, port and the
//! services (SQL, NoSQL, cache, storage, email, auth) the code expects.
//!
//! This is deliberately deterministic. The user's AI agent sees the manifest through MCP and
//! can override anything that was guessed wrong; no LLM runs inside the platform.
//!
//! Signals used: package.json, requirements.txt / pyproject.toml / Pipfile, prisma/schema.prisma,
//! docker-compose files, Dockerfile, and `.env.example`-style files. Real `.env` files are
//! never read, because they hold the user's secrets.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceKind {
    Postgres,
    Mysql,
    /// Served by Valkey, so `valkey` is accepted as a name too.
    #[serde(alias = "valkey")]
    Redis,
    Mongo,
    ObjectStorage,
    Email,
    Auth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Runtime {
    Node,
    Python,
    Go,
    Rust,
    Static,
    Docker,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceRequirement {
    pub kind: ServiceKind,
    /// Why we think the app needs it, e.g. `package.json dependency "pg"`.
    pub evidence: Vec<String>,
}

impl Runtime {
    /// The runtime image apps of this runtime boot from (`images/build-runtime.sh <name>`).
    /// None: the base rootfs is enough.
    pub fn image(self) -> Option<&'static str> {
        match self {
            Runtime::Node => Some("node22"),
            Runtime::Python => Some("python312"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub name: String,
    pub runtime: Runtime,
    /// Runtime image to build and boot from, e.g. `python312` (see [`Runtime::image`]).
    #[serde(default)]
    pub image: Option<String>,
    /// Installs dependencies (and builds) inside a build VM before the app boots, e.g.
    /// `npm ci && npm run build`. None: nothing to install.
    #[serde(default)]
    pub build_command: Option<String>,
    pub start_command: Option<String>,
    pub port: u16,
    pub services: Vec<ServiceRequirement>,
    /// Env var names the app expects (from `.env.example` etc.).
    pub env_keys: Vec<String>,
    pub notes: Vec<String>,
}

impl Manifest {
    pub fn needs(&self, kind: ServiceKind) -> bool {
        self.services.iter().any(|s| s.kind == kind)
    }
}

use ServiceKind as S;

const NODE_DEPS: &[(&str, ServiceKind)] = &[
    ("pg", S::Postgres),
    ("postgres", S::Postgres),
    ("@neondatabase/serverless", S::Postgres),
    ("@vercel/postgres", S::Postgres),
    ("pgvector", S::Postgres),
    ("mysql", S::Mysql),
    ("mysql2", S::Mysql),
    ("mongoose", S::Mongo),
    ("mongodb", S::Mongo),
    ("redis", S::Redis),
    ("ioredis", S::Redis),
    ("bullmq", S::Redis),
    ("@upstash/redis", S::Redis),
    ("@aws-sdk/client-s3", S::ObjectStorage),
    ("aws-sdk", S::ObjectStorage),
    ("multer-s3", S::ObjectStorage),
    ("nodemailer", S::Email),
    ("resend", S::Email),
    ("@sendgrid/mail", S::Email),
    ("postmark", S::Email),
    ("next-auth", S::Auth),
    ("@auth/core", S::Auth),
    ("better-auth", S::Auth),
    ("passport", S::Auth),
    ("lucia", S::Auth),
];

const PYTHON_DEPS: &[(&str, ServiceKind)] = &[
    ("psycopg", S::Postgres),
    ("psycopg2", S::Postgres),
    ("psycopg2-binary", S::Postgres),
    ("asyncpg", S::Postgres),
    ("pg8000", S::Postgres),
    ("pgvector", S::Postgres),
    ("pymysql", S::Mysql),
    ("mysqlclient", S::Mysql),
    ("aiomysql", S::Mysql),
    ("mysql-connector-python", S::Mysql),
    ("pymongo", S::Mongo),
    ("motor", S::Mongo),
    ("mongoengine", S::Mongo),
    ("beanie", S::Mongo),
    ("redis", S::Redis),
    ("rq", S::Redis),
    ("boto3", S::ObjectStorage),
    ("fastapi-mail", S::Email),
    ("sendgrid", S::Email),
    ("resend", S::Email),
    ("authlib", S::Auth),
    ("fastapi-users", S::Auth),
    ("django-allauth", S::Auth),
    ("flask-login", S::Auth),
];

/// Not services, but they decide the start command.
/// Creates the app's virtualenv (see the build command in `analyze_python`).
const VENV: &str = "python3 -m venv .venv";

const PYTHON_FRAMEWORKS: &[&str] =&["fastapi", "uvicorn", "flask", "django"];

const ENV_FILES:&[&str] = &[".env.example", ".env.sample", ".env.template", ".env.local.example"];
const COMPOSE_FILES: &[&str] = &[
    "docker-compose.yml",
    "docker-compose.yaml",
    "compose.yml",
    "compose.yaml",
];

#[derive(Default)]
struct Findings {
    services: BTreeMap<ServiceKind, BTreeSet<String>>,
    env_keys: BTreeSet<String>,
    notes: Vec<String>,
}

impl Findings {
    fn add(&mut self, kind: ServiceKind, evidence: impl Into<String>) {
        self.services.entry(kind).or_default().insert(evidence.into());
    }
}

pub fn analyze(dir: &Path) -> Result<Manifest> {
    let dir = dir
        .canonicalize()
        .with_context(|| format!("project path {} not found", dir.display()))?;
    if !dir.is_dir() {
        bail!("{} is not a directory", dir.display());
    }
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "app".into());

    let mut f = Findings::default();
    let mut runtime = Runtime::Unknown;
    let mut start_command = None;
    let mut build_command = None;
    let mut port = 8080;

    if let Some(pkg) = read(&dir, "package.json") {
        runtime = Runtime::Node;
        port = 3000;
        (start_command, build_command) = analyze_node(&dir, &pkg, &mut f);
    } else if ["requirements.txt", "pyproject.toml", "Pipfile", "main.py", "app.py", "manage.py"]
        .iter()
        .any(|file| dir.join(file).exists())
    {
        runtime = Runtime::Python;
        port = 8000;
        (start_command, build_command) = analyze_python(&dir, &mut f);
    } else if dir.join("go.mod").exists() {
        runtime = Runtime::Go;
        f.notes.push("Go: build with `go build -o app .` and start `./app` (builder TODO)".into());
    } else if dir.join("Cargo.toml").exists() {
        runtime = Runtime::Rust;
        f.notes.push("Rust: build with `cargo build --release` (builder TODO)".into());
    } else if dir.join("index.html").exists() {
        runtime = Runtime::Static;
        port = 8000;
        start_command = Some("python3 -m http.server 8000".into());
    }

    if let Some(dockerfile) = read(&dir, "Dockerfile") {
        if runtime == Runtime::Unknown {
            runtime = Runtime::Docker;
        }
        f.notes.push("Dockerfile found: a future builder can build from it directly".into());
        if let Some(p) = dockerfile.lines().find_map(|l| {
            let l = l.trim();
            l.strip_prefix("EXPOSE ")
                .and_then(|rest| rest.split_whitespace().next())
                .and_then(|p| p.split('/').next())
                .and_then(|p| p.parse().ok())
        }) {
            port = p;
        }
    }

    analyze_prisma(&dir, &mut f);
    analyze_compose(&dir, &mut f);
    analyze_env_files(&dir, &mut f);

    if start_command.is_none() {
        f.notes.push("could not detect a start command; pass one when deploying".into());
    }

    Ok(Manifest {
        name,
        runtime,
        image: runtime.image().map(str::to_owned),
        build_command,
        start_command,
        port,
        services: f
            .services
            .into_iter()
            .map(|(kind, evidence)| ServiceRequirement {
                kind,
                evidence: evidence.into_iter().collect(),
            })
            .collect(),
        env_keys: f.env_keys.into_iter().collect(),
        notes: f.notes,
    })
}

/// Returns (start command, build command).
fn analyze_node(dir: &Path, pkg: &str, f: &mut Findings) -> (Option<String>, Option<String>) {
    let json: serde_json::Value = match serde_json::from_str(pkg) {
        Ok(v) => v,
        Err(e) => {
            f.notes.push(format!("package.json is not valid JSON: {e}"));
            return (None, None);
        }
    };
    let mut deps = BTreeSet::new();
    for section in ["dependencies", "devDependencies"] {
        if let Some(obj) = json[section].as_object() {
            deps.extend(obj.keys().cloned());
        }
    }
    for (dep, kind) in NODE_DEPS {
        if deps.contains(*dep) {
            f.add(*kind, format!("package.json dependency \"{dep}\""));
        }
    }

    // `npm ci` needs a lockfile; other package managers' lockfiles are ignored by npm.
    let install = if dir.join("package-lock.json").exists() || dir.join("npm-shrinkwrap.json").exists() {
        "npm ci"
    } else {
        if dir.join("yarn.lock").exists() || dir.join("pnpm-lock.yaml").exists() {
            f.notes.push("yarn/pnpm lockfile found; installing with npm (the lockfile is not used)".into());
        }
        "npm install"
    };
    let build = if json["scripts"]["build"].is_string() {
        format!("{install} && npm run build")
    } else {
        install.to_string()
    };

    let start = if json["scripts"]["start"].is_string() {
        Some("npm start".into())
    } else if deps.contains("next") {
        Some("npx next start -p 3000".into())
    } else if let Some(main) = json["main"].as_str() {
        Some(format!("node {main}"))
    } else {
        ["server.js", "index.js", "app.js"]
            .iter()
            .find(|file| dir.join(file).exists())
            .map(|file| format!("node {file}"))
    };
    (start, Some(build))
}

/// Returns (start command, build command).
fn analyze_python(dir: &Path, f: &mut Findings) -> (Option<String>, Option<String>) {
    let mut deps = BTreeSet::new();
    if let Some(req) = read(dir, "requirements.txt") {
        for line in req.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() || line.starts_with('-') {
                continue;
            }
            let name: String = line
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                .collect();
            deps.insert(name.to_lowercase().replace('_', "-"));
        }
    }
    for file in ["pyproject.toml", "Pipfile"] {
        if let Some(text) = read(dir, file) {
            let text = text.to_lowercase();
            let names = PYTHON_DEPS.iter().map(|(dep, _)| *dep).chain(PYTHON_FRAMEWORKS.iter().copied());
            for dep in names {
                let quoted = format!("\"{dep}");
                let (spaced, assigned) = (format!("{dep} "), format!("{dep}="));
                let in_table = text.lines().any(|l| {
                    let l = l.trim_start();
                    l.starts_with(&spaced) || l.starts_with(&assigned)
                });
                if text.contains(&quoted) || in_table {
                    deps.insert(dep.to_string());
                }
            }
        }
    }
    for (dep, kind) in PYTHON_DEPS {
        if deps.contains(*dep) {
            f.add(*kind, format!("python dependency \"{dep}\""));
        }
    }
    // Installed into a virtualenv at /app/.venv, not system-wide: the image's Python already has
    // packages from apt (uvicorn, pydantic, ...) that pip may not upgrade ("Cannot uninstall ...
    // installed by debian"). The build and app units put /app/.venv/bin first on PATH, so the
    // start command (`uvicorn`, `python3`) runs from the virtualenv.
    let build = if dir.join("requirements.txt").exists() {
        Some(format!("{VENV} && .venv/bin/pip install -r requirements.txt"))
    } else if dir.join("pyproject.toml").exists() {
        Some(format!("{VENV} && .venv/bin/pip install ."))
    } else if dir.join("Pipfile").exists() {
        // `--system` installs into the first python3 on PATH: the virtualenv's.
        Some(format!("{VENV} && .venv/bin/pip install pipenv && .venv/bin/pipenv install --system --deploy"))
    } else {
        None
    };

    let entry = ["main.py", "app.py"].into_iter().find(|p| dir.join(p).exists());
    let start = if dir.join("manage.py").exists() {
        Some("python3 manage.py runserver 0.0.0.0:8000".into())
    } else if deps.contains("fastapi") || deps.contains("uvicorn") {
        entry.map(|e| format!("uvicorn {}:app --host 0.0.0.0 --port 8000", e.trim_end_matches(".py")))
    } else if deps.contains("flask") {
        entry.map(|e| format!("flask --app {} run --host 0.0.0.0 --port 8000", e.trim_end_matches(".py")))
    } else {
        entry.map(|e| format!("python3 {e}"))
    };
    (start, build)
}

fn analyze_prisma(dir: &Path, f: &mut Findings) {
    let Some(schema) = read(dir, "prisma/schema.prisma") else {
        return;
    };
    let mut in_datasource = false;
    for line in schema.lines() {
        let line = line.trim();
        if line.starts_with("datasource ") {
            in_datasource = true;
        } else if line.starts_with('}') {
            in_datasource = false;
        } else if in_datasource && line.starts_with("provider") {
            let value = line.split('"').nth(1).unwrap_or("");
            let evidence = format!("prisma datasource provider \"{value}\"");
            match value {
                "postgresql" | "postgres" | "cockroachdb" => f.add(S::Postgres, evidence),
                "mysql" => f.add(S::Mysql, evidence),
                "mongodb" => f.add(S::Mongo, evidence),
                "sqlite" => f
                    .notes
                    .push("prisma uses sqlite: keep its file on an app volume (`ca volume NAME add /data`), or migrate to Postgres".into()),
                _ => {}
            }
        }
    }
}

fn analyze_compose(dir: &Path, f: &mut Findings) {
    for file in COMPOSE_FILES {
        let Some(text) = read(dir, file) else { continue };
        for line in text.lines() {
            let Some(image) = line.trim().strip_prefix("image:") else {
                continue;
            };
            let image = image.trim().trim_matches(|c| c == '"' || c == '\'').to_lowercase();
            let evidence = format!("{file} image \"{image}\"");
            if image.contains("postgres") || image.contains("postgis") {
                f.add(S::Postgres, evidence);
            } else if image.contains("mysql") || image.contains("mariadb") {
                f.add(S::Mysql, evidence);
            } else if image.contains("mongo") {
                f.add(S::Mongo, evidence);
            } else if image.contains("redis") || image.contains("valkey") {
                f.add(S::Redis, evidence);
            } else if image.contains("minio") {
                f.add(S::ObjectStorage, evidence);
            } else if image.contains("mailhog") || image.contains("mailpit") {
                f.add(S::Email, evidence);
            } else if image.contains("keycloak") {
                f.add(S::Auth, evidence);
            }
        }
    }
}

fn analyze_env_files(dir: &Path, f: &mut Findings) {
    for file in ENV_FILES {
        let Some(text) = read(dir, file) else { continue };
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim().trim_start_matches("export ").trim().to_string();
            let value = value.trim().trim_matches(|c| c == '"' || c == '\'').to_lowercase();
            let evidence = format!("{file} key {key}");
            let upper = key.to_uppercase();

            if value.starts_with("postgres") {
                f.add(S::Postgres, evidence);
            } else if value.starts_with("mysql") {
                f.add(S::Mysql, evidence);
            } else if value.starts_with("mongodb") {
                f.add(S::Mongo, evidence);
            } else if value.starts_with("redis") || value.starts_with("rediss") {
                f.add(S::Redis, evidence);
            } else if upper.contains("POSTGRES") || upper.starts_with("PG") {
                f.add(S::Postgres, evidence);
            } else if upper.contains("MONGO") {
                f.add(S::Mongo, evidence);
            } else if upper.contains("REDIS") || upper == "KV_URL" {
                f.add(S::Redis, evidence);
            } else if upper.starts_with("S3_") || upper.contains("BUCKET") || upper.starts_with("AWS_S3") {
                f.add(S::ObjectStorage, evidence);
            } else if upper.starts_with("SMTP_")
                || upper.starts_with("MAIL_")
                || upper.contains("RESEND")
                || upper.contains("SENDGRID")
                || upper.contains("POSTMARK")
            {
                f.add(S::Email, evidence);
            } else if upper.starts_with("NEXTAUTH")
                || upper.starts_with("BETTER_AUTH")
                || upper == "AUTH_SECRET"
                || upper.ends_with("_CLIENT_ID")
            {
                f.add(S::Auth, evidence);
            }
            f.env_keys.insert(key);
        }
    }
}

fn read(dir: &Path, file: &str) -> Option<String> {
    fs::read_to_string(dir.join(file)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_project(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ca-analyzer-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for (path, content) in files {
            let full = dir.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, content).unwrap();
        }
        dir
    }

    #[test]
    fn pgvector_means_postgres() {
        let dir = temp_project("pyvec", &[("requirements.txt", "fastapi\npgvector==0.3\n"), ("main.py", "")]);
        assert!(analyze(&dir).unwrap().needs(ServiceKind::Postgres));
        let dir = temp_project("nodevec", &[("package.json", r#"{"dependencies":{"pgvector":"0.2"}}"#)]);
        assert!(analyze(&dir).unwrap().needs(ServiceKind::Postgres));
    }

    #[test]
    fn node_app_with_prisma_postgres_and_redis() {
        let dir = temp_project(
            "node",
            &[
                (
                    "package.json",
                    r#"{"scripts":{"start":"node server.js"},"dependencies":{"@prisma/client":"5","ioredis":"5","nodemailer":"6"}}"#,
                ),
                (
                    "prisma/schema.prisma",
                    "generator client {\n provider = \"prisma-client-js\"\n}\ndatasource db {\n provider = \"postgresql\"\n url = env(\"DATABASE_URL\")\n}\n",
                ),
            ],
        );
        let m = analyze(&dir).unwrap();
        assert_eq!(m.runtime, Runtime::Node);
        assert_eq!(m.start_command.as_deref(), Some("npm start"));
        assert_eq!(m.port, 3000);
        assert!(m.needs(ServiceKind::Postgres));
        assert!(m.needs(ServiceKind::Redis));
        assert!(m.needs(ServiceKind::Email));
        assert!(!m.needs(ServiceKind::Mongo));
    }

    #[test]
    fn python_app_with_mongo_from_env_example() {
        let dir = temp_project(
            "python",
            &[
                ("requirements.txt", "fastapi==0.110\nuvicorn[standard]\n"),
                ("main.py", "app = None\n"),
                (".env.example", "MONGODB_URI=mongodb://localhost:27017/app\nGOOGLE_CLIENT_ID=\n"),
            ],
        );
        let m = analyze(&dir).unwrap();
        assert_eq!(m.runtime, Runtime::Python);
        assert_eq!(
            m.start_command.as_deref(),
            Some("uvicorn main:app --host 0.0.0.0 --port 8000")
        );
        assert!(m.needs(ServiceKind::Mongo));
        assert!(m.needs(ServiceKind::Auth));
        assert_eq!(m.env_keys, vec!["GOOGLE_CLIENT_ID", "MONGODB_URI"]);
    }
}

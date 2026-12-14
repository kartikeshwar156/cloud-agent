use services::ServicesConfig;

#[derive(Clone)]
pub struct Config {
    pub listen: String,
    pub hostagent_url: String,
    /// e.g. `apps.example.com` -> apps get `https://<name>.apps.example.com` (edge proxy TODO).
    pub apps_domain: Option<String>,
    /// Shared secret for the CLI / MCP server until real OAuth exists (see auth.rs).
    pub api_token: Option<String>,
    pub services: ServicesConfig,
}

impl Config {
    pub fn from_env() -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Self {
            listen: var("CA_API_LISTEN").unwrap_or_else(|| "127.0.0.1:8080".into()),
            hostagent_url: var("CA_HOSTAGENT_URL").unwrap_or_else(|| "http://127.0.0.1:7070".into()),
            apps_domain: var("CA_APPS_DOMAIN"),
            api_token: var("CA_API_TOKEN"),
            services: ServicesConfig {
                postgres_admin_url: var("CA_POSTGRES_ADMIN_URL"),
                postgres_port: var("CA_POSTGRES_PORT")
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(5432),
            },
        }
    }
}

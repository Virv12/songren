use std::{
    collections::BTreeMap,
    fmt,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::{Component, Path, PathBuf},
};

use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};

/// Validate that a service name is safe for filesystem paths, Docker container
/// names, and Nginx/dnsmasq config filenames.
pub fn validate_service_name(name: &str) -> Result<()> {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        bail!("Service name cannot be empty");
    };
    if name.len() > 63 {
        bail!("Service name must be at most 63 characters");
    }
    if !first.is_ascii_lowercase() && !first.is_ascii_digit() {
        bail!("Service name must start with a lowercase ASCII letter or digit: {name}");
    }
    if !chars
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_' || c == '.')
    {
        bail!(
            "Service name '{name}' contains invalid characters (allowed: lowercase a-z, 0-9, '-', '_', '.')"
        );
    }

    Ok(())
}

/// DNS record type (e.g. "A", "AAAA", "CNAME", "TXT", "MX", "SRV", etc.).
/// Stored as an uppercase string so any DNS record type is supported.
#[derive(Debug, Eq, PartialEq, Clone)]
pub struct DnsRecordType(String);

impl DnsRecordType {
    pub fn from_string(mut raw: String) -> Result<Self> {
        if raw.is_empty() || !raw.chars().all(|c| c.is_ascii_alphanumeric()) {
            bail!("Invalid DNS record type: '{raw}'");
        }
        raw.make_ascii_uppercase();
        Ok(Self(raw))
    }

    #[cfg(test)]
    pub fn parse(raw: &str) -> Result<Self> {
        Self::from_string(raw.to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Serialize for DnsRecordType {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for DnsRecordType {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::from_string(s).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Serialize, Deserialize, Eq, PartialEq, Clone)]
pub struct ContainerConfig {
    pub image: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub environment: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volumes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entrypoint: Vec<String>,
    #[serde(default = "default_restart")]
    pub restart: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    pub user: Option<String>,
    pub working_dir: Option<String>,
    pub network_mode: Option<String>,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub tty: bool,
    pub stop_signal: Option<String>,
    /// Songren update strategy: when true (default), stop the existing container
    /// before starting the new one (safe for stateful/single-instance services).
    /// Set to false for zero-downtime blue/green cutovers.
    #[serde(default = "default_stop_first")]
    pub stop_first: bool,
    /// Seconds to wait for container healthcheck readiness before aborting (default: 120).
    #[serde(default = "default_readiness_timeout_secs")]
    pub readiness_timeout_secs: u64,
}

fn default_restart() -> String {
    "unless-stopped".to_owned()
}

fn default_stop_first() -> bool {
    true
}

fn default_readiness_timeout_secs() -> u64 {
    120
}

#[derive(Debug, Serialize, Deserialize, Eq, PartialEq, Clone)]
pub struct GitConfig {
    pub repo: String,
    pub branch: Option<String>,
    /// Optional custom clone destination. Defaults to `<sites_dir>/<service>/<name>`.
    pub path: Option<PathBuf>,
}

#[derive(Debug, Serialize, Deserialize, Eq, PartialEq, Clone)]
pub struct NginxConfig {
    /// Raw Nginx configuration. Supports `{docker.<name>.ip}` and `{git.<name>.site}` placeholders.
    pub content: String,
}

#[derive(Debug, Serialize, Deserialize, Eq, PartialEq, Clone)]
pub struct DnsmasqConfig {
    #[serde(rename = "type")]
    pub record_type: DnsRecordType,
    pub host: String,
    pub target: String,
}

#[derive(Debug, Serialize, Deserialize, Eq, PartialEq, Clone)]
pub struct NamecomConfig {
    #[serde(rename = "type")]
    pub record_type: DnsRecordType,
    pub domain: String,
    pub host: String,
    pub answer: String,
}

#[derive(Debug, Serialize, Deserialize, Eq, PartialEq, Default, Clone)]
pub struct ServiceConfig {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub containers: BTreeMap<String, ContainerConfig>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub git: BTreeMap<String, GitConfig>,
    pub nginx: Option<NginxConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dnsmasq: Vec<DnsmasqConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub namecom: Vec<NamecomConfig>,
}

fn ensure_token(field: &str, v: &str) -> Result<()> {
    ensure!(
        !v.is_empty()
            && !v.starts_with('-')
            && !v.chars().any(|c| c.is_whitespace() || c.is_control()),
        "Invalid {field}: '{v}'"
    );
    Ok(())
}

fn is_valid_git_repo(repo: &str) -> bool {
    if ["https://", "http://", "ssh://", "git://"]
        .iter()
        .any(|s| repo.starts_with(s))
    {
        return true;
    }
    matches!(
        repo.split_once(':').and_then(|(uh, p)| uh.split_once('@').map(|(u, h)| (uh, u, h, p))),
        Some((uh, u, h, p))
            if !u.is_empty() && !h.is_empty() && !p.is_empty()
                && !p.starts_with(':') && !u.starts_with('-') && !h.starts_with('-') && !uh.contains('/')
    )
}

fn validate_git_path(path: &Path) -> Result<()> {
    const PROTECTED: &[&str] = &[
        "/bin", "/boot", "/dev", "/etc", "/lib", "/lib64", "/proc", "/root", "/run", "/sbin",
        "/sys", "/usr",
    ];
    const PROTECTED_EXACT: &[&str] = &["/", "/home", "/opt", "/srv", "/tmp", "/var"];

    ensure!(
        path.is_absolute(),
        "git.path must be absolute: {}",
        path.display()
    );
    ensure!(
        !path.components().any(|c| matches!(c, Component::ParentDir)),
        "git.path cannot contain '..'"
    );
    ensure!(
        !path
            .to_str()
            .is_some_and(|s| s.chars().any(char::is_control)),
        "git.path contains control chars"
    );
    ensure!(
        !PROTECTED_EXACT.iter().any(|p| path == Path::new(p))
            && !PROTECTED.iter().any(|p| path.starts_with(p)),
        "git.path points to protected directory: {}",
        path.display()
    );
    Ok(())
}

impl ContainerConfig {
    pub fn validate(&self, name: &str) -> Result<()> {
        ensure_token(&format!("containers.{name}.image"), &self.image)?;
        ensure_token(&format!("containers.{name}.restart"), &self.restart)?;
        if let Some(net) = &self.network_mode {
            ensure_token(&format!("containers.{name}.network_mode"), net)?;
        }
        Ok(())
    }
}

impl GitConfig {
    pub fn validate(&self, name: &str) -> Result<()> {
        ensure_token(&format!("git.{name}.repo"), &self.repo)?;
        ensure!(
            is_valid_git_repo(&self.repo),
            "Invalid git.{name}.repo URL: '{}'",
            self.repo
        );
        if let Some(branch) = &self.branch {
            ensure_token(&format!("git.{name}.branch"), branch)?;
            ensure!(
                !branch.contains(".."),
                "git.{name}.branch cannot contain '..'"
            );
        }
        if let Some(path) = &self.path {
            validate_git_path(path)?;
        }
        Ok(())
    }
}

impl DnsmasqConfig {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.host.is_empty()
                && !self
                    .host
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control() || matches!(c, ',' | '"')),
            "Invalid dnsmasq.host: '{}'",
            self.host
        );
        ensure!(
            !self.target.is_empty() && !self.target.chars().any(char::is_control),
            "Invalid dnsmasq.target"
        );
        match self.record_type.as_str() {
            "A" => {
                self.target
                    .parse::<Ipv4Addr>()
                    .map_err(|_| anyhow::anyhow!("Invalid IPv4: '{}'", self.target))?;
            }
            "AAAA" => {
                self.target
                    .parse::<Ipv6Addr>()
                    .map_err(|_| anyhow::anyhow!("Invalid IPv6: '{}'", self.target))?;
            }
            "TXT" => {}
            "CAA" => ensure!(
                !self.target.chars().any(|c| c.is_whitespace() || c == '"'),
                "Invalid CAA target"
            ),
            "CNAME" | "PTR" => ensure!(
                !self
                    .target
                    .chars()
                    .any(|c| c.is_whitespace() || matches!(c, ',' | '"')),
                "Invalid dnsmasq.target"
            ),
            other => bail!("Unsupported dnsmasq record type: {other}"),
        }
        Ok(())
    }
}

impl NamecomConfig {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.domain.is_empty()
                && !self.domain.starts_with(['.', '-'])
                && !self.domain.ends_with(['.', '-'])
                && !self.domain.contains("..")
                && self
                    .domain
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.')),
            "Invalid namecom.domain: '{}'",
            self.domain
        );
        ensure!(
            !self
                .host
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '?' | '#')),
            "Invalid namecom.host: '{}'",
            self.host
        );
        ensure!(
            !self.answer.is_empty() && !self.answer.chars().any(char::is_control),
            "Invalid namecom.answer"
        );
        Ok(())
    }
}

impl ServiceConfig {
    pub fn validate(&self) -> Result<()> {
        for (name, c) in &self.containers {
            validate_service_name(name)?;
            c.validate(name)?;
        }
        for (name, g) in &self.git {
            validate_service_name(name)?;
            g.validate(name)?;
        }
        for d in &self.dnsmasq {
            d.validate()?;
        }
        for n in &self.namecom {
            n.validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize, Eq, PartialEq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Slot {
    A,
    B,
}

impl Slot {
    pub fn next(self) -> Self {
        match self {
            Slot::A => Slot::B,
            Slot::B => Slot::A,
        }
    }
}

impl fmt::Display for Slot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Slot::A => "a",
            Slot::B => "b",
        })
    }
}

#[derive(Debug, Serialize, Deserialize, Eq, PartialEq, Clone)]
pub struct NamecomCredentials {
    pub username: String,
    pub token: String,
}

#[derive(Debug, Serialize, Deserialize, Eq, PartialEq, Clone)]
pub struct GlobalConfig {
    pub listen_on: String,
    #[serde(default = "default_docker_network")]
    pub docker_network: String,
    pub auth_token: Option<String>,
    pub namecom: Option<NamecomCredentials>,
    #[serde(default)]
    pub services_dir: PathBuf,
    #[serde(default)]
    pub state_dir: PathBuf,
    #[serde(default)]
    pub worktrees_dir: PathBuf,
    #[serde(default)]
    pub repos_dir: PathBuf,
    #[serde(default)]
    pub nginx_dir: PathBuf,
    #[serde(default)]
    pub dnsmasq_dir: PathBuf,
}

impl GlobalConfig {
    pub fn resolve_dirs(&mut self, base: &std::path::Path) {
        if self.services_dir.as_os_str().is_empty() {
            self.services_dir = base.join("services");
        }
        if self.state_dir.as_os_str().is_empty() {
            self.state_dir = base.join("state");
        }
        if self.worktrees_dir.as_os_str().is_empty() {
            self.worktrees_dir = base.join("worktrees");
        }
        if self.repos_dir.as_os_str().is_empty() {
            self.repos_dir = base.join("repos");
        }
        if self.nginx_dir.as_os_str().is_empty() {
            self.nginx_dir = base.join("nginx");
        }
        if self.dnsmasq_dir.as_os_str().is_empty() {
            self.dnsmasq_dir = base.join("dnsmasq");
        }
    }

    pub fn desired_path(&self, service: &str) -> PathBuf {
        self.services_dir.join(format!("{service}.toml"))
    }

    pub fn applied_path(&self, service: &str) -> PathBuf {
        self.state_dir.join(format!("{service}.toml"))
    }

    pub fn validate(&self) -> Result<()> {
        ensure_token("docker_network", &self.docker_network)?;
        if let Some(token) = &self.auth_token {
            ensure!(
                !token.is_empty() && !token.chars().any(char::is_control),
                "Invalid auth_token"
            );
        }
        Ok(())
    }
}

fn default_docker_network() -> String {
    "songren".to_owned()
}

#[derive(Debug, Serialize, Deserialize, Eq, PartialEq, Clone, Default)]
pub struct AppliedContainer {
    pub active_slot: Option<Slot>,
    pub ip: Option<IpAddr>,
}

#[derive(Debug, Serialize, Deserialize, Eq, PartialEq, Clone)]
pub struct AppliedNamecomRecord {
    pub config: NamecomConfig,
    pub id: i32,
}

#[derive(Debug, Serialize, Deserialize, Eq, PartialEq, Clone, Default)]
pub struct AppliedState {
    pub config: ServiceConfig,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub containers: BTreeMap<String, AppliedContainer>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub namecom: Vec<AppliedNamecomRecord>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_service_names() {
        for valid in [
            "app",
            "my-app",
            "app_1",
            "0service",
            "my.app",
            "app.example.com",
        ] {
            assert!(
                validate_service_name(valid).is_ok(),
                "{valid} should be valid"
            );
        }

        for invalid in [
            "",
            "../etc",
            "app/sub",
            "MyApp",
            "-app",
            "_app",
            ".app",
            &"a".repeat(64),
        ] {
            assert!(
                validate_service_name(invalid).is_err(),
                "{invalid} should be invalid"
            );
        }
    }

    #[test]
    fn parses_service_config_toml() {
        let raw = r#"
[containers.web]
image = "ghcr.io/virv12/myapp:latest"
volumes = ["/data/myapp:/app/data"]
read_only = true
tty = true
stop_signal = "SIGKILL"
stop_first = false

[containers.web.environment]
RUST_LOG = "info"

[containers.db]
image = "postgres:16"

[nginx]
content = """
server {
    listen 80;
    server_name app.example.com;
    location / {
        proxy_pass http://{docker.web.ip}:8080;
    }
}
"""

[[dnsmasq]]
type = "A"
host = "app.internal"
target = "192.168.1.10"

[[dnsmasq]]
type = "AAAA"
host = "app.internal"
target = "::1"

[[namecom]]
type = "A"
domain = "example.com"
host = "app"
answer = "203.0.113.10"

[git.site]
repo = "https://github.com/virv12/site.git"
branch = "main"
path = "/var/www/site"
"#;

        let cfg: ServiceConfig = toml::from_str(raw).unwrap();
        let web = cfg.containers.get("web").unwrap();
        assert_eq!(web.image, "ghcr.io/virv12/myapp:latest");
        assert_eq!(web.volumes, vec!["/data/myapp:/app/data"]);
        assert_eq!(web.restart, "unless-stopped");
        assert!(web.read_only);
        assert!(web.tty);
        assert_eq!(web.stop_signal.as_deref(), Some("SIGKILL"));
        assert!(!web.stop_first);
        assert_eq!(
            web.environment.get("RUST_LOG").map(String::as_str),
            Some("info")
        );

        let db = cfg.containers.get("db").unwrap();
        assert!(db.stop_first);

        assert!(cfg
            .nginx
            .as_ref()
            .unwrap()
            .content
            .contains("proxy_pass http://{docker.web.ip}:8080;"));
        assert_eq!(cfg.dnsmasq.len(), 2);
        assert_eq!(
            cfg.dnsmasq[0].record_type,
            DnsRecordType::parse("A").unwrap()
        );
        assert_eq!(cfg.namecom.len(), 1);
        assert_eq!(cfg.namecom[0].host, "app");
        let git = cfg.git.get("site").unwrap();
        assert_eq!(git.repo, "https://github.com/virv12/site.git");
        assert_eq!(git.branch.as_deref(), Some("main"));
        assert_eq!(
            git.path.as_deref(),
            Some(std::path::Path::new("/var/www/site"))
        );
    }

    #[test]
    fn parses_arbitrary_dns_record_types() {
        #[derive(Deserialize)]
        struct Wrapper {
            t: DnsRecordType,
        }

        let txt: Wrapper = toml::from_str(r#"t = "txt""#).unwrap();
        assert_eq!(txt.t.as_str(), "TXT");

        let caa: Wrapper = toml::from_str(r#"t = "CAA""#).unwrap();
        assert_eq!(caa.t.as_str(), "CAA");

        assert!(toml::from_str::<Wrapper>(r#"t = """#).is_err());
        assert!(toml::from_str::<Wrapper>(r#"t = "bad type!""#).is_err());
    }

    #[test]
    fn slot_cycles_between_a_and_b() {
        assert_eq!(Slot::A.next(), Slot::B);
        assert_eq!(Slot::B.next(), Slot::A);
    }

    #[test]
    fn parses_global_config_with_defaults() {
        let cfg: GlobalConfig = toml::from_str(r#"listen_on = "127.0.0.1:8000""#).unwrap();
        assert_eq!(cfg.listen_on, "127.0.0.1:8000");
        assert_eq!(cfg.docker_network, "songren");
        assert!(cfg.auth_token.is_none());
        assert!(cfg.namecom.is_none());

        assert!(toml::from_str::<GlobalConfig>("").is_err());

        let custom: GlobalConfig = toml::from_str(
            r#"
listen_on = "0.0.0.0:9000"
auth_token = "secret"

[namecom]
username = "user"
token = "tok"
"#,
        )
        .unwrap();
        assert_eq!(custom.listen_on, "0.0.0.0:9000");
        assert_eq!(custom.auth_token.as_deref(), Some("secret"));
        assert_eq!(custom.namecom.as_ref().unwrap().username, "user");
        assert!(custom.validate().is_ok());
    }

    #[test]
    fn rejects_unsafe_config_values() {
        let mut global: GlobalConfig = toml::from_str(r#"listen_on = "127.0.0.1:8000""#).unwrap();
        assert!(global.validate().is_ok());
        global.auth_token = Some(String::new());
        assert!(global.validate().is_err());
        global.auth_token = Some("bad\ntoken".to_owned());
        assert!(global.validate().is_err());
        global.auth_token = None;
        global.docker_network = "--bad".to_owned();
        assert!(global.validate().is_err());

        let valid_git = GitConfig {
            repo: "https://github.com/example/site.git".to_owned(),
            branch: Some("main".to_owned()),
            path: Some(PathBuf::from("/var/www/site")),
        };
        assert!(valid_git.validate("site").is_ok());

        let mut scp_git = valid_git.clone();
        scp_git.repo = "git@github.com:example/site.git".to_owned();
        assert!(scp_git.validate("site").is_ok());

        for bad_repo in [
            "--upload-pack=id",
            "ext::sh -c id",
            "git@github.com::evil",
            "file:///etc/passwd",
            "https://example.com/a b.git",
        ] {
            let mut g = valid_git.clone();
            g.repo = bad_repo.to_owned();
            assert!(g.validate("site").is_err(), "{bad_repo} should fail");
        }

        for bad_path in [
            "relative/path",
            "/",
            "/etc",
            "/etc/nginx",
            "/var",
            "/var/www/../etc",
        ] {
            let mut g = valid_git.clone();
            g.path = Some(PathBuf::from(bad_path));
            assert!(g.validate("site").is_err(), "{bad_path} should fail");
        }

        let mut bad_branch = valid_git.clone();
        bad_branch.branch = Some("--flag".to_owned());
        assert!(bad_branch.validate("site").is_err());

        let bad_dns = DnsmasqConfig {
            record_type: DnsRecordType::parse("A").unwrap(),
            host: "app.internal\ndhcp-script=/bin/sh".to_owned(),
            target: "192.168.1.10".to_owned(),
        };
        assert!(bad_dns.validate().is_err());

        let bad_ip = DnsmasqConfig {
            record_type: DnsRecordType::parse("A").unwrap(),
            host: "app.internal".to_owned(),
            target: "not-an-ip".to_owned(),
        };
        assert!(bad_ip.validate().is_err());

        let valid_caa = DnsmasqConfig {
            record_type: DnsRecordType::parse("CAA").unwrap(),
            host: "example.com".to_owned(),
            target: "0,issue,letsencrypt.org".to_owned(),
        };
        assert!(valid_caa.validate().is_ok());

        let valid_txt_with_quotes = DnsmasqConfig {
            record_type: DnsRecordType::parse("TXT").unwrap(),
            host: "app.internal".to_owned(),
            target: "v=\"1\"".to_owned(),
        };
        assert!(valid_txt_with_quotes.validate().is_ok());

        let bad_txt = DnsmasqConfig {
            record_type: DnsRecordType::parse("TXT").unwrap(),
            host: "app.internal".to_owned(),
            target: "v=1\nconf-file=/etc/evil".to_owned(),
        };
        assert!(bad_txt.validate().is_err());

        let bad_namecom = NamecomConfig {
            record_type: DnsRecordType::parse("A").unwrap(),
            domain: "example.com/../../other".to_owned(),
            host: "app".to_owned(),
            answer: "1.2.3.4".to_owned(),
        };
        assert!(bad_namecom.validate().is_err());

        let bad_container = ContainerConfig {
            image: "--privileged".to_owned(),
            environment: Default::default(),
            volumes: Vec::new(),
            ports: Vec::new(),
            command: Vec::new(),
            entrypoint: Vec::new(),
            restart: "unless-stopped".to_owned(),
            labels: Default::default(),
            user: None,
            working_dir: None,
            network_mode: None,
            read_only: false,
            tty: false,
            stop_signal: None,
            stop_first: true,
            readiness_timeout_secs: 120,
        };
        assert!(bad_container.validate("web").is_err());

        let mut container_net = bad_container.clone();
        container_net.image = "nginx:alpine".to_owned();
        container_net.network_mode = Some("container:vpn".to_owned());
        assert!(container_net.validate("web").is_ok());

        let mut bad_net = bad_container;
        bad_net.image = "nginx:alpine".to_owned();
        bad_net.network_mode = Some("--bad".to_owned());
        assert!(bad_net.validate("web").is_err());
    }
}

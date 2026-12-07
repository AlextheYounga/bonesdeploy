use bonesdeploy_core::framework::RuntimeCapability;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServerPlan {
    pub name: String,
    pub label: String,
    pub installers: Vec<RuntimeInstaller>,
    pub nginx_template: Option<String>,
    pub command: String,
    pub exec_paths: Vec<String>,
    pub writable_paths: Vec<String>,
    pub shared_directories: Vec<String>,
    pub tcp_port: Option<u16>,
    pub socket_path: Option<String>,
    pub apparmor_network: String,
    pub capabilities: Vec<RuntimeCapability>,
    pub project_services: Vec<ProjectServicePlan>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RuntimeInstaller {
    Node { version: String },
    Python { version: String },
    Ruby { version: String },
    Apt { packages: Vec<String> },
}

impl RuntimeInstaller {
    #[must_use]
    pub fn managed_runtime(&self) -> Option<(&str, &str)> {
        match self {
            Self::Node { version } => Some(("node", version)),
            Self::Python { version } => Some(("python", version)),
            Self::Ruby { version } => Some(("ruby", version)),
            Self::Apt { .. } => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectServicePlan {
    pub name: String,
    pub label: String,
    pub command: String,
    pub exec_paths: Vec<String>,
    pub writable_paths: Vec<String>,
    pub start_when: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PhpFpmPlan {
    pub version: String,
    pub extensions: Vec<String>,
    pub composer: bool,
    pub packages: Vec<String>,
    pub nginx_template: Option<String>,
    pub shared_directories: Vec<String>,
    pub services: Vec<ProjectServicePlan>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RuntimePlan {
    Custom,
    Static { root: String },
    Server(ServerPlan),
    PhpFpm(PhpFpmPlan),
}

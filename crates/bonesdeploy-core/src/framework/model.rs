use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Framework {
    pub schema: u16,
    pub id: String,
    pub name: String,
    /// Project-specific answers to this framework's declared questions.
    #[serde(default)]
    pub settings: BTreeMap<String, FrameworkValue>,
    /// Public application build inputs supplied by this framework.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub build_env: BTreeMap<String, String>,
    #[serde(default)]
    pub defaults: Defaults,
    #[serde(default)]
    pub questions: Vec<Question>,
    #[serde(default)]
    pub permissions: Vec<Permission>,
    #[serde(default)]
    pub shared: Vec<SharedDirectory>,
    /// APT packages installed in the build container.
    #[serde(default)]
    pub build_packages: Vec<String>,
    #[serde(default)]
    pub build_php_extensions: Vec<String>,
    #[serde(default = "default_build_corepack")]
    pub build_corepack: bool,
    pub variants: Vec<Variant>,
}

fn default_build_corepack() -> bool {
    true
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Defaults {
    pub node_version: Option<String>,
    pub values: BTreeMap<String, FrameworkValue>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameworkValue {
    String(String),
    Bool(bool),
    Integer(i64),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub key: String,
    pub label: String,
    pub kind: QuestionKind,
    #[serde(default)]
    pub validation: Option<ValueValidation>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuestionKind {
    Text { default: String },
    Bool { default: bool },
    Choice { values: Vec<String>, default: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValueValidation {
    Identifier { hyphen: bool },
    NumericVersion { components: u8 },
    WsgiModule,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Permission {
    Directory { path: String, mode: u16, recursive: bool },
    File { path: String, mode: u16, recursive: bool },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedDirectory {
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    #[serde(default)]
    pub when: Option<Condition>,
    pub web_root: String,
    #[serde(default)]
    pub install: Vec<Installer>,
    pub web: Web,
    #[serde(default)]
    pub services: Vec<Service>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Condition {
    Bool { key: String, equals: bool },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Installer {
    Node { version: String },
    Python,
    PythonVersion { version: String },
    Ruby,
    RubyVersion { version: String },
    Php { version: String, extensions: Vec<String>, composer: bool },
    Apt { packages: Vec<String> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Web {
    Static,
    Proxy { service: String, template: Option<String> },
    FastCgi { version: String, template: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    pub name: String,
    pub label: String,
    pub command: Command,
    pub listener: Listener,
    #[serde(default)]
    pub executable_paths: Vec<String>,
    #[serde(default)]
    pub writable_paths: Vec<String>,
    #[serde(default)]
    pub start_when: Option<String>,
    #[serde(default)]
    pub capabilities: Vec<RuntimeCapability>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeCapability {
    Python,
    SharedLibraries,
    SharedEnvironment,
    NodeNativeAddons,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub executable: String,
    #[serde(default)]
    pub arguments: Vec<String>,
    #[serde(default)]
    pub environment: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Listener {
    None,
    Unix { name: String },
    Tcp { port: String },
}

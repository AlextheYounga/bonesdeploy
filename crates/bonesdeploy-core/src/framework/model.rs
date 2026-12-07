use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Framework {
    pub schema: u16,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub defaults: Defaults,
    #[serde(default)]
    pub questions: Vec<Question>,
    #[serde(default)]
    pub permissions: Vec<Permission>,
    #[serde(default)]
    pub shared: Vec<SharedDirectory>,
    /// APT packages installed in the build container. `None` means the
    /// installed definition predates the field; the built-in package supplies
    /// its value so existing projects keep building.
    #[serde(default, deserialize_with = "optional_sequence")]
    pub build_packages: Option<Vec<String>>,
    #[serde(default, deserialize_with = "optional_sequence")]
    pub build_php_extensions: Option<Vec<String>>,
    #[serde(default = "default_build_corepack")]
    pub build_corepack: bool,
    pub variants: Vec<Variant>,
}

fn default_build_corepack() -> bool {
    true
}

/// Reads an absent declaration as `None` while keeping the natural RON form
/// (`build_packages: ["unzip"]`) instead of requiring `Some([...])`.
fn optional_sequence<'de, D>(deserializer: D) -> Result<Option<Vec<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Vec::<String>::deserialize(deserializer).map(Some)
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

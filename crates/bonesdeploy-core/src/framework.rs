//! Declarative framework package contract shared by initialization and provisioning.

pub mod assets;
pub mod built_in;
mod model;

pub use model::*;

use std::collections::BTreeSet;
use std::iter::once;
use std::path::{Component, Path};

use anyhow::{Context, Result, bail};

pub const SCHEMA_VERSION: u16 = 1;
pub const DEFINITION_PATH: &str = "infra/framework/framework.ron";

impl Framework {
    /// Parses and validates one framework definition.
    ///
    /// # Errors
    /// Returns an error for malformed RON, unsupported schemas, unsafe paths,
    /// invalid identifiers, or inconsistent references.
    pub fn from_ron(source: &str) -> Result<Self> {
        let framework = ron::from_str::<Self>(source)
            .context("Invalid framework.ron; refresh the installed framework package with `bonesdeploy update`")?;
        framework.validate()?;
        Ok(framework)
    }

    /// Validates the definition independently from its serialization format.
    ///
    /// # Errors
    /// Returns an error when the definition cannot be interpreted safely.
    pub fn validate(&self) -> Result<()> {
        if self.schema != SCHEMA_VERSION {
            bail!("Unsupported framework schema {}; expected {SCHEMA_VERSION}", self.schema);
        }
        identifier(&self.id, "framework id")?;
        if self.name.trim().is_empty() {
            bail!("framework name may not be empty");
        }
        if self.variants.is_empty() {
            bail!("framework must declare at least one variant");
        }

        let mut keys = BTreeSet::new();
        for question in &self.questions {
            config_key(&question.key, "question key")?;
            if !keys.insert(question.key.as_str()) {
                bail!("duplicate framework question: {}", question.key);
            }
            question.validate()?;
        }
        for key in self.defaults.values.keys() {
            config_key(key, "default value key")?;
            if !keys.insert(key) {
                bail!("framework value {key} is declared as both a question and a default");
            }
        }
        for (key, value) in &self.defaults.values {
            if matches!(value, FrameworkValue::String(value) if value.chars().any(char::is_control)) {
                bail!("framework default {key} may not contain control characters");
            }
        }
        for permission in &self.permissions {
            validate_relative(permission.path(), "permission path")?;
            validate_mode(permission.mode())?;
        }
        for shared in &self.shared {
            validate_relative(&shared.path, "shared path")?;
        }
        for variant in &self.variants {
            variant.validate(self)?;
        }
        Ok(())
    }

    #[must_use]
    pub fn question(&self, key: &str) -> Option<&Question> {
        self.questions.iter().find(|question| question.key == key)
    }
}

impl Question {
    fn validate(&self) -> Result<()> {
        if self.label.trim().is_empty() {
            bail!("question {} has an empty label", self.key);
        }
        if let QuestionKind::Choice { values, default } = &self.kind
            && (values.is_empty() || !values.contains(default))
        {
            bail!("question {} has an invalid choice default", self.key);
        }
        self.validate_value(&self.default_value())
    }

    #[must_use]
    pub fn default_value(&self) -> FrameworkValue {
        match &self.kind {
            QuestionKind::Text { default } | QuestionKind::Choice { default, .. } => {
                FrameworkValue::String(default.clone())
            }
            QuestionKind::Bool { default } => FrameworkValue::Bool(*default),
        }
    }

    /// Validates one supplied answer against the question type and rule.
    ///
    /// # Errors
    /// Returns an error for a wrong type, unknown choice, or invalid value.
    pub fn validate_value(&self, value: &FrameworkValue) -> Result<()> {
        if matches!(value, FrameworkValue::String(value) if value.chars().any(char::is_control)) {
            bail!("framework question {} may not contain control characters", self.key);
        }
        match (&self.kind, value) {
            (QuestionKind::Text { .. }, FrameworkValue::String(_))
            | (QuestionKind::Bool { .. }, FrameworkValue::Bool(_)) => {}
            (QuestionKind::Choice { values, .. }, FrameworkValue::String(value)) if values.contains(value) => {}
            _ => bail!("invalid value for framework question {}", self.key),
        }
        if let Some(validation) = &self.validation {
            validation.validate(value, &self.key)?;
        }
        Ok(())
    }
}

impl ValueValidation {
    fn validate(&self, value: &FrameworkValue, key: &str) -> Result<()> {
        match (self, value) {
            (Self::Identifier { hyphen }, FrameworkValue::String(value)) => {
                let valid = !value.is_empty()
                    && value
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || (*hyphen && byte == b'-'));
                if !valid {
                    bail!("{key} contains unsupported characters");
                }
            }
            (Self::NumericVersion { components }, FrameworkValue::String(value)) => {
                let parts = value.split('.').collect::<Vec<_>>();
                if parts.len() != usize::from(*components)
                    || !parts.iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
                {
                    bail!("{key} must contain {components} numeric dot-separated components");
                }
            }
            (Self::WsgiModule, FrameworkValue::String(value)) => validate_wsgi(value, key)?,
            _ => bail!("invalid value for {key}"),
        }
        Ok(())
    }
}

impl Permission {
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::Directory { path, .. } | Self::File { path, .. } => path,
        }
    }

    #[must_use]
    pub fn mode(&self) -> u16 {
        match self {
            Self::Directory { mode, .. } | Self::File { mode, .. } => *mode,
        }
    }
}

impl Variant {
    fn validate(&self, framework: &Framework) -> Result<()> {
        validate_relative(&self.web_root, "web root")?;
        if let Some(Condition::Bool { key, .. }) = &self.when {
            let Some(question) = framework.question(key) else {
                bail!("variant references unknown question {key}");
            };
            if !matches!(question.kind, QuestionKind::Bool { .. }) {
                bail!("variant condition {key} must reference a boolean question");
            }
        }
        for installer in &self.install {
            installer.validate(framework)?;
        }
        let mut services = BTreeSet::new();
        for service in &self.services {
            service.validate(framework)?;
            if !services.insert(service.name.as_str()) {
                bail!("duplicate service name: {}", service.name);
            }
        }
        match &self.web {
            Web::Static => {
                if !self.install.is_empty() || !self.services.is_empty() {
                    bail!("static variants may not declare runtime installers or services");
                }
            }
            Web::Proxy { service, template } => {
                if !services.contains(service.as_str()) {
                    bail!("proxy references unknown service {service}");
                }
                validate_optional_template(template)?;
            }
            Web::FastCgi { version, template } => {
                validate_value_reference(framework, version)?;
                validate_optional_template(template)?;
            }
        }
        Ok(())
    }
}

impl Installer {
    fn validate(&self, framework: &Framework) -> Result<()> {
        match self {
            Self::Node { version } | Self::PythonVersion { version } | Self::RubyVersion { version } => {
                validate_value_reference(framework, version)
            }
            Self::Python | Self::Ruby => Ok(()),
            Self::Php { version, extensions, .. } => {
                validate_value_reference(framework, version)?;
                if extensions.iter().any(|extension| !safe_package_name(extension)) {
                    bail!("PHP installer contains an invalid extension name");
                }
                Ok(())
            }
            Self::Apt { packages } => {
                if packages.is_empty() || packages.iter().any(|package| !safe_package_name(package)) {
                    bail!("apt installer contains an invalid package name");
                }
                Ok(())
            }
        }
    }
}

impl Service {
    fn validate(&self, framework: &Framework) -> Result<()> {
        identifier(&self.name, "service name")?;
        if self.label.trim().is_empty() {
            bail!("service {} has an empty label", self.name);
        }
        if self.label.chars().any(char::is_control) {
            bail!("service {} label may not contain control characters", self.name);
        }
        self.command.validate(framework)?;
        for path in self.executable_paths.iter().chain(&self.writable_paths) {
            validate_service_path(path)?;
        }
        if let Some(path) = &self.start_when
            && path
                .chars()
                .any(|character| !(character.is_ascii_alphanumeric() || matches!(character, '/' | '_' | '-' | '.')))
        {
            bail!("service {} start condition contains unsupported characters", self.name);
        }
        if let Some(path) = &self.start_when {
            validate_relative(path, "service start condition")?;
        }
        if let Listener::Tcp { port } = &self.listener {
            validate_value_reference(framework, port)?;
        }
        if let Listener::Unix { name } = &self.listener {
            validate_relative(name, "socket name")?;
        }
        Ok(())
    }
}

impl Command {
    fn validate(&self, framework: &Framework) -> Result<()> {
        if self.executable.trim().is_empty() {
            bail!("service command executable may not be empty");
        }
        for value in once(&self.executable).chain(self.arguments.iter()).chain(self.environment.values()) {
            if value.chars().any(char::is_control) {
                bail!("service command values may not contain control characters");
            }
            validate_interpolations(value, framework)?;
        }
        if self.environment.keys().any(|key| {
            key.is_empty()
                || !key.bytes().all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
        }) {
            bail!("service environment contains an invalid variable name");
        }
        Ok(())
    }
}

fn validate_interpolations(value: &str, framework: &Framework) -> Result<()> {
    let mut remainder = value;
    while let Some(start) = remainder.find('{') {
        let after = &remainder[start + 1..];
        let Some(end) = after.find('}') else {
            bail!("unterminated framework value reference in {value}");
        };
        let key = &after[..end];
        if !matches!(
            key,
            "current"
                | "releases"
                | "shared"
                | "socket"
                | "runtime_dir"
                | "port"
                | "site_url"
                | "site_logs"
                | "node"
                | "python"
                | "ruby"
        ) {
            validate_value_reference(framework, key)?;
        }
        remainder = &after[end + 1..];
    }
    if remainder.contains('}') {
        bail!("unmatched closing brace in {value}");
    }
    Ok(())
}

fn validate_value_reference(framework: &Framework, key: &str) -> Result<()> {
    if key == "node_version" || framework.question(key).is_some() || framework.defaults.values.contains_key(key) {
        return Ok(());
    }
    bail!("framework references unknown value {key}")
}

fn validate_optional_template(template: &Option<String>) -> Result<()> {
    if let Some(template) = template {
        validate_relative(template, "framework template")?;
    }
    Ok(())
}

fn validate_relative(value: &str, label: &str) -> Result<()> {
    let path = Path::new(value);
    if value.is_empty()
        || path.is_absolute()
        || value.chars().any(char::is_control)
        || path.components().any(|component| !matches!(component, Component::Normal(_)))
    {
        bail!("{label} must be a non-empty relative path: {value}");
    }
    Ok(())
}

fn validate_mode(mode: u16) -> Result<()> {
    if mode > 777 || mode.to_string().bytes().any(|digit| !matches!(digit, b'0'..=b'7')) {
        bail!("permission mode must contain only octal permission digits up to 777");
    }
    Ok(())
}

fn identifier(value: &str, label: &str) -> Result<()> {
    if value.is_empty()
        || !value.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        || !value.as_bytes()[0].is_ascii_lowercase()
    {
        bail!("{label} must start with a lowercase letter and contain only lowercase letters, digits, and hyphens");
    }
    Ok(())
}

fn config_key(value: &str, label: &str) -> Result<()> {
    if value.is_empty()
        || !value.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        || !value.as_bytes()[0].is_ascii_lowercase()
    {
        bail!("{label} must start with a lowercase letter and contain only lowercase letters, digits, and underscores");
    }
    Ok(())
}

fn validate_wsgi(value: &str, key: &str) -> Result<()> {
    let Some((module, callable)) = value.split_once(':') else {
        bail!("{key} must use the form package.module:callable");
    };
    if !python_identifier(callable) || !module.split('.').all(python_identifier) {
        bail!("{key} must use the form package.module:callable");
    }
    Ok(())
}

fn python_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    chars.next().is_some_and(|ch| ch == '_' || ch.is_ascii_alphabetic())
        && chars.all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
}

fn safe_package_name(value: &str) -> bool {
    value.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'.' | b'-'))
}

fn validate_service_path(value: &str) -> Result<()> {
    const ALLOWED_PATH_CHARS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789/_.*-{}";
    let path = Path::new(value);
    if value.is_empty()
        || value.chars().any(|character| !ALLOWED_PATH_CHARS.contains(character))
        || path.components().any(|component| matches!(component, Component::ParentDir | Component::CurDir))
    {
        bail!("service path contains unsupported characters: {value}");
    }
    let allowed_root = [
        "/usr/bin/",
        "/bin/",
        "{current}/",
        "{releases}/",
        "{shared}/",
        "{runtime_dir}/",
        "{site_logs}",
        "{node}",
        "{python}",
        "{ruby}",
    ];
    if !allowed_root.iter().any(|root| value.starts_with(root)) {
        bail!("service path must use a managed application or runtime root: {value}");
    }
    Ok(())
}

//! Declarative framework package contract shared by initialization and provisioning.

pub mod assets;
pub mod built_in;
mod model;
mod validation;

pub use model::*;

use crate::names::{MANAGED_ENV_PREFIX, NODE_VERSION};
use crate::paths;
use anyhow::{Context, Result, bail};
use std::collections::BTreeSet;
use std::iter::once;

use validation::{
    config_key, identifier, safe_package_name, validate_interpolations, validate_mode, validate_optional_template,
    validate_relative, validate_service_path, validate_value_reference, validate_wsgi,
};

pub const SCHEMA_VERSION: u16 = 1;
pub const DEFINITION_PATH: &str = paths::LOCAL_INFRA_FRAMEWORK_DEFINITION;

impl Framework {
    /// Minimal project-owned framework used when initialization does not select
    /// a built-in package.
    #[must_use]
    pub fn custom() -> Self {
        Self {
            schema: SCHEMA_VERSION,
            id: "custom".to_owned(),
            name: "Custom".to_owned(),
            settings: Default::default(),
            build_env: Default::default(),
            defaults: Default::default(),
            questions: Vec::new(),
            permissions: Vec::new(),
            shared: Vec::new(),
            build_packages: Vec::new(),
            build_php_extensions: Vec::new(),
            build_corepack: true,
            variants: vec![Variant {
                when: None,
                web_root: "public".to_owned(),
                install: Vec::new(),
                web: Web::Static,
                services: Vec::new(),
            }],
        }
    }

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
        for (key, value) in &self.settings {
            config_key(key, "framework setting key")?;
            if key == NODE_VERSION {
                if !matches!(value, FrameworkValue::String(version) if !version.is_empty()) {
                    bail!("framework setting node_version must be a string");
                }
                continue;
            }
            let question = self.question(key);
            if question.is_none() && !self.defaults.values.contains_key(key) {
                bail!("framework setting {key} is not declared");
            }
            if let Some(question) = question {
                question.validate_value(value)?;
            }
        }
        for (key, value) in &self.build_env {
            if !valid_environment_name(key)
                || key.starts_with(MANAGED_ENV_PREFIX)
                || value.chars().any(char::is_control)
            {
                bail!("framework build environment contains an invalid or reserved value");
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
        if self.build_packages.iter().chain(self.build_php_extensions.iter()).any(|package| !safe_package_name(package))
        {
            bail!("build package declarations contain an invalid package name");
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

    /// Returns the sole variant selected by saved framework settings.
    ///
    /// # Errors
    /// Returns an error when settings select zero or multiple variants.
    pub fn selected_variant(&self) -> Result<&Variant> {
        let matches = self
            .variants
            .iter()
            .filter(|variant| match &variant.when {
                None => true,
                Some(Condition::Bool { key, equals }) => {
                    let value =
                        self.settings.get(key).cloned().or_else(|| self.question(key).map(Question::default_value));
                    matches!(value, Some(FrameworkValue::Bool(value)) if value == *equals)
                }
            })
            .collect::<Vec<_>>();
        match matches.as_slice() {
            [variant] => Ok(*variant),
            [] => bail!("framework settings do not select a runtime variant"),
            _ => bail!("framework settings select more than one runtime variant"),
        }
    }
}

fn valid_environment_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|character| character.is_ascii_alphabetic() || character == '_')
        && chars.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// Replaces the framework example placeholders with values derived for one
/// deployment. `{shared}` is the site's real shared root, not a fixed parent
/// path.
#[must_use]
pub fn render_environment_example(source: &str, project_name: &str, shared: &str, site_url: &str) -> String {
    source.replace("{project_name}", project_name).replace("{site_url}", site_url).replace("{shared}", shared)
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

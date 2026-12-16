//! Framework value resolution and command-template rendering.
//!
//! Definitions declare values indirectly: through defaults, questions, and
//! `{{placeholder}}` templates. This module resolves those values against the
//! provisioning context and renders service commands and paths from them.

use std::collections::BTreeMap;
use std::path::{Component, Path};

use anyhow::{Context, Result, bail};
use bonesdeploy_core::framework::{Command, Framework, FrameworkValue, Service};
use bonesdeploy_core::shell_quote;
use bonesdeploy_core::{mise, names, paths};

use crate::ProvisioningContext;

pub(super) fn render_paths(
    service: &Service,
    renderer: &Renderer<'_>,
    context: &ProvisioningContext,
    executable: bool,
) -> Result<Vec<String>> {
    let paths = if executable { &service.executable_paths } else { &service.writable_paths };
    let rendered = paths.iter().map(|path| renderer.value(path)).collect::<Result<Vec<_>>>()?;
    validate_rendered_paths(&rendered, context)?;
    Ok(rendered)
}

pub(super) fn validate_rendered_paths(paths: &[String], context: &ProvisioningContext) -> Result<()> {
    let allowed_roots = [
        context.paths.current.as_str(),
        context.paths.releases.as_str(),
        context.paths.shared.as_str(),
        context.paths.runtime_socket_dir.as_str(),
        context.paths.site_log_dir.as_str(),
        "/usr/bin",
        "/bin",
        &paths::joined(&context.paths.project_root, "runtimes"),
    ];
    for path in paths {
        if path.chars().any(|character| {
            !(character.is_ascii_alphanumeric() || matches!(character, '/' | '_' | '-' | '.' | '*' | '?'))
        }) || Path::new(path)
            .components()
            .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
            || !allowed_roots.iter().any(|root| path == *root || path.starts_with(&format!("{root}/")))
        {
            bail!("resolved service path is outside supported runtime roots: {path}");
        }
    }
    Ok(())
}

pub(super) struct Values<'a> {
    pub(super) context: &'a ProvisioningContext,
    pub(super) framework: &'a Framework,
    defaults: BTreeMap<String, FrameworkValue>,
}

impl<'a> Values<'a> {
    pub(super) fn new(context: &'a ProvisioningContext, framework: &'a Framework) -> Self {
        let mut defaults = framework.defaults.values.clone();
        defaults.extend(framework.questions.iter().map(|question| (question.key.clone(), question.default_value())));
        Self { context, framework, defaults }
    }

    fn value(&self, key: &str) -> Result<FrameworkValue> {
        if key == names::NODE_VERSION {
            return Ok(FrameworkValue::String(self.context.node_version.clone()));
        }
        if let Some(value) = self.context.extra.get(key) {
            let value = match value {
                serde_json::Value::String(value) => FrameworkValue::String(value.clone()),
                serde_json::Value::Bool(value) => FrameworkValue::Bool(*value),
                serde_json::Value::Number(value) => FrameworkValue::Integer(
                    value.as_i64().with_context(|| format!("framework value {key} is outside the integer range"))?,
                ),
                _ => bail!("framework value {key} must be a string, boolean, or integer"),
            };
            if let Some(question) = self.framework.question(key) {
                question.validate_value(&value)?;
            }
            return Ok(value);
        }
        self.defaults.get(key).cloned().with_context(|| format!("framework value {key} is missing"))
    }

    pub(super) fn string(&self, key: &str) -> Result<String> {
        match self.value(key)? {
            FrameworkValue::String(value) => Ok(value),
            _ => bail!("framework value {key} must be a string"),
        }
    }

    pub(super) fn boolean(&self, key: &str) -> Result<bool> {
        match self.value(key)? {
            FrameworkValue::Bool(value) => Ok(value),
            _ => bail!("framework value {key} must be a boolean"),
        }
    }

    pub(super) fn port(&self, key: &str) -> Result<u16> {
        match self.value(key)? {
            FrameworkValue::Integer(value) => {
                u16::try_from(value).ok().filter(|value| *value != 0).context("framework TCP port is invalid")
            }
            _ => bail!("framework value {key} must be an integer"),
        }
    }
}

pub(super) struct Renderer<'a> {
    pub(super) context: &'a ProvisioningContext,
    pub(super) values: &'a Values<'a>,
    pub(super) service: &'a Service,
    pub(super) tcp_port: Option<u16>,
    pub(super) socket_path: Option<&'a str>,
}

impl<'a> Renderer<'a> {
    pub(super) fn command(&self, command: &Command) -> Result<String> {
        let executable = shell_quote::quote(&self.value(&command.executable)?);
        let arguments = command
            .arguments
            .iter()
            .map(|argument| self.value(argument).map(|value| shell_quote::quote(&value)))
            .collect::<Result<Vec<_>>>()?;
        let environment = command
            .environment
            .iter()
            .map(|(key, value)| self.value(value).map(|value| format!("{key}={}", shell_quote::quote(&value))))
            .collect::<Result<Vec<_>>>()?;
        let mut parts = vec!["/usr/bin/env".to_owned()];
        parts.extend(environment);
        parts.push(executable);
        parts.extend(arguments);
        Ok(parts.join(" "))
    }

    pub(super) fn value(&self, template: &str) -> Result<String> {
        let mut rendered = template.to_owned();
        for (key, value) in [
            ("current", self.context.paths.current.clone()),
            ("releases", self.context.paths.releases.clone()),
            ("shared", self.context.paths.shared.clone()),
            (names::RUNTIME_DIR, self.context.paths.runtime_service_dir(&self.service.name)),
            (
                names::SITE_URL,
                if self.context.domain.is_empty() {
                    "https://localhost".to_owned()
                } else {
                    format!("{}{}", names::HTTPS_PREFIX, self.context.domain)
                },
            ),
            (names::SITE_LOGS, self.context.paths.site_log_dir.clone()),
            ("node", mise::site_binary(&self.context.paths.project_root, "node")),
            ("python", mise::site_binary(&self.context.paths.project_root, "python")),
            ("ruby", mise::site_binary(&self.context.paths.project_root, "ruby")),
            ("socket", self.socket_path.unwrap_or_default().to_owned()),
            ("port", self.tcp_port.map_or_else(String::new, |port| port.to_string())),
        ] {
            rendered = rendered.replace(&format!("{{{key}}}"), &value);
        }
        for question in &self.framework_questions() {
            let value = match self.values.value(question)? {
                FrameworkValue::String(value) => value,
                FrameworkValue::Bool(value) => value.to_string(),
                FrameworkValue::Integer(value) => value.to_string(),
            };
            rendered = rendered.replace(&format!("{{{question}}}"), &value);
        }
        Ok(rendered)
    }

    fn framework_questions(&self) -> Vec<String> {
        self.values
            .framework
            .questions
            .iter()
            .map(|question| question.key.clone())
            .chain(self.values.framework.defaults.values.keys().cloned())
            .collect()
    }
}

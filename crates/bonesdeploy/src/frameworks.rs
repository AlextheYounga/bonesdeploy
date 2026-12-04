use std::fmt;

use anyhow::{Context, Result, bail};
use bonesdeploy_core::config::{Bones, Runtime};
use bonesdeploy_core::framework::{Condition, FrameworkValue, Permission, Variant};
use serde_json::{Map, Value, json};

use crate::assets::frameworks::FrameworkPackage;

pub use bonesdeploy_core::framework::{Question, QuestionKind};

#[derive(Clone, Debug)]
pub struct Framework {
    package: FrameworkPackage,
}

impl Framework {
    pub fn parse(selector: &str) -> Result<Self> {
        Ok(Self { package: FrameworkPackage::load(selector)? })
    }

    #[must_use]
    pub fn id(&self) -> &str {
        &self.package.definition.id
    }

    #[must_use]
    pub fn display_name(&self) -> &str {
        &self.package.definition.name
    }

    #[must_use]
    pub fn questions(&self) -> &[Question] {
        &self.package.definition.questions
    }

    #[must_use]
    pub fn package(&self) -> &FrameworkPackage {
        &self.package
    }

    pub fn validate_answers(&self, answers: &Map<String, Value>) -> Result<()> {
        for (key, value) in answers {
            let question =
                self.package.definition.question(key).with_context(|| format!("Unknown framework variable: {key}"))?;
            question.validate_value(&json_to_framework_value(value)?)?;
        }
        Ok(())
    }

    pub fn runtime_defaults(&self) -> Result<Map<String, Value>> {
        let mut values = serde_json::to_value(Runtime::default())?
            .as_object()
            .cloned()
            .context("Failed to serialize base runtime defaults")?;
        values.insert("template".to_owned(), Value::String(self.id().to_owned()));
        if let Some(node_version) = &self.package.definition.defaults.node_version {
            values.insert("node_version".to_owned(), Value::String(node_version.clone()));
        }
        for (key, value) in &self.package.definition.defaults.values {
            values.insert(key.clone(), framework_value_to_json(value));
        }
        for question in self.questions() {
            values.insert(question.key.clone(), framework_value_to_json(&question.default_value()));
        }
        values.insert("permissions".to_owned(), permissions_json(&self.package.definition.permissions));
        let variant = select_variant(&self.package.definition.variants, &values)?;
        values.insert("web_root".to_owned(), Value::String(variant.web_root.clone()));
        Ok(values)
    }

    pub fn configure(&self, config: &mut Bones) -> Result<()> {
        let values = runtime_values(&config.runtime);
        let variant = select_variant(&self.package.definition.variants, &values)?;
        config.runtime.web_root = variant.web_root.clone();
        Ok(())
    }

    pub fn environment_example(&self, project_name: &str, domain: &str) -> Result<Option<String>> {
        let Some(source) = self.package.asset_text(".env.example")? else {
            return Ok(None);
        };
        Ok(Some(render(source, &[("project_name", project_name.to_owned()), ("site_url", site_url(domain))])))
    }

    pub fn build_environment_example(&self, runtime: &Runtime) -> Result<Option<String>> {
        let Some(source) = self.package.asset_text(".env.build.example")? else {
            return Ok(None);
        };
        let mut replacements = vec![("node_version", runtime.node_version.clone())];
        replacements.extend(
            runtime
                .extra
                .iter()
                .filter_map(|(key, value)| value.as_str().map(|value| (key.as_str(), value.to_owned()))),
        );
        Ok(Some(render(source, &replacements)))
    }
}

impl fmt::Display for Framework {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.id())
    }
}

fn select_variant<'a>(variants: &'a [Variant], values: &Map<String, Value>) -> Result<&'a Variant> {
    let matches = variants
        .iter()
        .filter(|variant| match &variant.when {
            None => true,
            Some(Condition::Bool { key, equals }) => values.get(key).and_then(Value::as_bool) == Some(*equals),
        })
        .collect::<Vec<_>>();
    match matches.as_slice() {
        [selected] => Ok(selected),
        [] => bail!("framework configuration does not select a runtime variant"),
        _ => bail!("framework configuration selects more than one runtime variant"),
    }
}

fn runtime_values(runtime: &Runtime) -> Map<String, Value> {
    let mut values = Map::new();
    values.insert("node_version".to_owned(), Value::String(runtime.node_version.clone()));
    values.extend(runtime.extra.iter().map(|(key, value)| {
        let value = serde_json::to_value(value).unwrap_or(Value::Null);
        (key.clone(), value)
    }));
    values
}

fn permissions_json(permissions: &[Permission]) -> Value {
    Value::Array(
        permissions
            .iter()
            .map(|permission| match permission {
                Permission::Directory { path, mode, recursive } => {
                    json!({"path": path, "type": "dir", "mode": mode, "recursive": recursive})
                }
                Permission::File { path, mode, recursive } => {
                    json!({"path": path, "type": "file", "mode": mode, "recursive": recursive})
                }
            })
            .collect(),
    )
}

fn json_to_framework_value(value: &Value) -> Result<FrameworkValue> {
    match value {
        Value::String(value) => Ok(FrameworkValue::String(value.clone())),
        Value::Bool(value) => Ok(FrameworkValue::Bool(*value)),
        Value::Number(value) => {
            value.as_i64().map(FrameworkValue::Integer).context("framework integer is outside the supported range")
        }
        _ => bail!("framework values must be strings, booleans, or integers"),
    }
}

fn framework_value_to_json(value: &FrameworkValue) -> Value {
    match value {
        FrameworkValue::String(value) => Value::String(value.clone()),
        FrameworkValue::Bool(value) => Value::Bool(*value),
        FrameworkValue::Integer(value) => Value::Number((*value).into()),
    }
}

fn render(mut source: String, replacements: &[(&str, String)]) -> String {
    for (name, value) in replacements {
        source = source.replace(&format!("{{{name}}}"), value);
    }
    source
}

fn site_url(domain: &str) -> String {
    if domain.is_empty() { String::new() } else { format!("https://{domain}") }
}

//! Shared connector that records provisioning commands and uploads for assertions.

use std::fs;
use std::path::Path;
use std::sync::Mutex;

use anyhow::Result;
use bonesinfra::provisioning::ProvisioningPlan;
use rustinfra::api::{CommandBit, Config, Inventory, RsyncCommand, State, StringCommand};
use rustinfra::connectors::{
    CommandOutput, CommandResult, Connector, ConnectorError, ConnectorFuture, ConnectorTransferFuture,
    FileTransferOptions, LocalConnector, RunOptions,
};
use rustinfra::operations::{DeployRuntime, ExecutionStrategy};

/// Runs every deployment chain in a provisioning plan against one inventory.
pub async fn run_plan(plan: &ProvisioningPlan, runtime: &DeployRuntime, inventory: &Inventory) -> Result<()> {
    for phase in plan.phases() {
        for chain in phase {
            let mut state = State::new(inventory.clone(), Config::default());
            runtime.execute(&mut state, chain.deploy(), ExecutionStrategy::Lockstep).await?;
        }
    }
    Ok(())
}

#[derive(Default)]
pub struct RecordingConnector {
    pub commands: Mutex<Vec<String>>,
    pub uploads: Mutex<Vec<(String, Vec<u8>)>>,
    pub links: Vec<String>,
    pub responses: Mutex<Vec<(String, String)>>,
    /// Commands that must exit unsuccessfully when the recorded command
    /// contains the matching string.
    pub failures: Mutex<Vec<String>>,
    /// Responses that only apply after an earlier command containing the first
    /// string has run. Each entry is `(after_command, matching_command, output)`.
    pub deferred_responses: Mutex<Vec<(String, String, String)>>,
    pub existing_secret: Option<(String, String)>,
}

impl Connector for RecordingConnector {
    fn connect(&self) -> ConnectorTransferFuture<'_> {
        Box::pin(async { Ok(()) })
    }
    fn disconnect(&self) -> ConnectorTransferFuture<'_> {
        Box::pin(async { Ok(()) })
    }
    fn run_shell_command<'a>(&'a self, command: StringCommand, _options: &'a RunOptions) -> ConnectorFuture<'a> {
        let raw = command.raw_value();
        self.commands.lock().unwrap_or_else(|e| e.into_inner()).push(raw.clone());
        let scripted = self
            .responses
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(needle, _)| raw.contains(needle))
            .map(|(_, output)| output.clone())
            .or_else(|| {
                let commands = self.commands.lock().unwrap_or_else(|e| e.into_inner());
                self.deferred_responses
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .iter()
                    .find(|(after, needle, _)| {
                        raw.contains(needle) && commands.iter().any(|command| command.contains(after))
                    })
                    .map(|(_, _, output)| output.clone())
            });
        let is_link = raw.starts_with("! (test -e ") && self.links.iter().any(|path| raw.contains(path));
        let response = match raw.as_str() {
            "uname -m" => Some("x86_64".to_owned()),
            command if command.starts_with("cd /etc/ && for file in") => {
                Some("/etc/os-release\nID=debian\nVERSION_ID=12\nVERSION_CODENAME=bookworm\n---".to_owned())
            }
            _ => self.existing_secret.as_ref().and_then(|(path, hash)| {
                if !raw.contains(path) {
                    return None;
                }
                if raw.contains("sha256sum < ") {
                    Some(hash.clone())
                } else if raw.starts_with("! (test -e ") {
                    Some("user=root group=root mode=-rw------- atime=0 mtime=0 ctime=0 size=6 secret".to_owned())
                } else {
                    None
                }
            }),
        };
        Box::pin(async move {
            if self.failures.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|needle| raw.contains(needle)) {
                return Ok(CommandResult { success: false, exit_code: Some(1), output: CommandOutput::default() });
            }
            if let Some(output) = scripted {
                let result = LocalConnector
                    .run_shell_command(
                        StringCommand::new([format!(
                            "printf '%s' {}",
                            StringCommand::new([CommandBit::quoted(output)]).raw_value()
                        )]),
                        &RunOptions::default(),
                    )
                    .await?;
                return Ok(result);
            }
            if is_link || response.is_some() {
                let line = response.unwrap_or_else(|| {
                    "user=root group=root mode=lrwxrwxrwx atime=0 mtime=0 ctime=0 size=1 link -> target".to_owned()
                });
                let result = LocalConnector
                    .run_shell_command(StringCommand::new([format!("printf '%s\\n' '{line}'")]), &RunOptions::default())
                    .await?;
                return Ok(result);
            }
            Ok(CommandResult { success: true, exit_code: Some(0), output: CommandOutput::default() })
        })
    }
    fn put_file<'a>(
        &'a self,
        source: &'a Path,
        destination: &'a str,
        _options: FileTransferOptions<'a>,
    ) -> ConnectorTransferFuture<'a> {
        Box::pin(async move {
            let content =
                fs::read(source).map_err(|error| ConnectorError::Connection { message: error.to_string() })?;
            self.uploads.lock().unwrap_or_else(|e| e.into_inner()).push((destination.to_owned(), content));
            Ok(())
        })
    }
    fn get_file<'a>(
        &'a self,
        _source: &'a str,
        _destination: &'a Path,
        _options: FileTransferOptions<'a>,
    ) -> ConnectorTransferFuture<'a> {
        Box::pin(async { Ok(()) })
    }
    fn rsync<'a>(&'a self, _command: &'a RsyncCommand, _options: &'a RunOptions) -> ConnectorTransferFuture<'a> {
        Box::pin(async { Ok(()) })
    }
}

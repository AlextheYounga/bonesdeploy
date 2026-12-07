//! Phased provisioning plans for a single target host.
//!
//! A plan is a sequence of phases. Chains inside one phase may run
//! concurrently over independent connections; each chain keeps its operations
//! in registration order. A phase starts only after every chain in the previous
//! phase succeeded, so dependency barriers are expressed as phase boundaries.

use std::future::Future;

use anyhow::Result;
use rustinfra::operations::PreparedDeploy;
use tokio::task::JoinSet;

use crate::ProvisioningReport;

/// One named sequence of operations executed over its own connection.
pub struct ProvisioningChain {
    name: &'static str,
    deploy: PreparedDeploy,
}

impl ProvisioningChain {
    #[must_use]
    pub fn new(name: &'static str, deploy: PreparedDeploy) -> Self {
        Self { name, deploy }
    }

    #[must_use]
    pub fn name(&self) -> &'static str {
        self.name
    }

    #[must_use]
    pub fn deploy(&self) -> &PreparedDeploy {
        &self.deploy
    }
}

/// Ordered phases of independent provisioning chains.
pub struct ProvisioningPlan {
    phases: Vec<Vec<ProvisioningChain>>,
}

impl ProvisioningPlan {
    #[must_use]
    pub fn new() -> Self {
        Self { phases: Vec::new() }
    }

    /// Plans one sequential chain.
    #[must_use]
    pub fn single(name: &'static str, deploy: PreparedDeploy) -> Self {
        Self::new().phase(vec![ProvisioningChain::new(name, deploy)])
    }

    /// Appends a phase whose chains may run concurrently.
    #[must_use]
    pub fn phase(mut self, chains: Vec<ProvisioningChain>) -> Self {
        self.phases.push(chains);
        self
    }

    #[must_use]
    pub fn phases(&self) -> &[Vec<ProvisioningChain>] {
        &self.phases
    }

    /// Operation display names in phase and chain order.
    #[must_use]
    pub fn operation_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        for chain in self.phases.iter().flatten() {
            for operation in &chain.deploy().plan().operations {
                if let Some(prepared) = chain.deploy().operation(&operation.id) {
                    names.push(prepared.display_name().to_owned());
                }
            }
        }
        names
    }

    /// Executes each phase in order, running that phase's chains concurrently.
    ///
    /// Every chain in a phase is allowed to finish before a failure is
    /// returned, so independent connections are always closed cleanly.
    ///
    /// # Errors
    /// Returns the first chain failure with its chain name as context. Later
    /// phases do not run.
    pub async fn execute_with<F, Fut>(self, run: F) -> Result<ProvisioningReport>
    where
        F: Fn(&'static str, PreparedDeploy) -> Fut + Clone + Send + 'static,
        Fut: Future<Output = Result<ProvisioningReport>> + Send + 'static,
    {
        let mut report = ProvisioningReport::default();
        for phase in self.phases {
            let mut tasks = JoinSet::new();
            for chain in phase {
                let run = run.clone();
                tasks.spawn(async move {
                    let name = chain.name;
                    (name, run(name, chain.deploy).await)
                });
            }

            let mut failure = None;
            while let Some(joined) = tasks.join_next().await {
                match joined {
                    Ok((_, Ok(chain_report))) => report.merge(chain_report),
                    Ok((name, Err(error))) => {
                        if failure.is_none() {
                            failure = Some(error.context(format!("provisioning chain '{name}' failed")));
                        }
                    }
                    Err(error) => {
                        if failure.is_none() {
                            failure = Some(anyhow::Error::new(error).context("provisioning chain task failed"));
                        }
                    }
                }
            }
            if let Some(error) = failure {
                return Err(error);
            }
        }
        Ok(report)
    }
}

impl Default for ProvisioningPlan {
    fn default() -> Self {
        Self::new()
    }
}

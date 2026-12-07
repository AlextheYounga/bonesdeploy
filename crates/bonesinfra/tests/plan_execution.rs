use std::sync::{Arc, Mutex};

use anyhow::Result;
use bonesdeploy_core::config::Bones;
use bonesinfra::provisioning::{ProvisioningChain, ProvisioningPlan};
use bonesinfra::{HostProvisioningReport, ProvisioningReport, ProvisioningRuntime, ServerContext};
use rustinfra::operations::server::{Shell, ShellCommands};
use rustinfra::operations::{OperationOptions, PreparedDeploy};
use tokio::task::yield_now;

fn runtime() -> Result<ProvisioningRuntime> {
    let mut config = Bones::for_site("example");
    config.host = "server.example.com".to_owned();
    let server = ServerContext::from_bones(&config)?;
    ProvisioningRuntime::new(&server)
}

fn chain(runtime: &ProvisioningRuntime, name: &'static str) -> Result<ProvisioningChain> {
    let deploy = runtime.prepare(|host| {
        let options = OperationOptions { name: Some(name.to_owned()), ..OperationOptions::default() };
        host.add_with_options(Shell, ShellCommands::from("true"), options)?;
        Ok(())
    })?;
    Ok(ProvisioningChain::new(name, deploy))
}

fn single_host_report(operations: usize) -> ProvisioningReport {
    ProvisioningReport {
        hosts: vec![HostProvisioningReport {
            host: "example".to_owned(),
            operations,
            successful_operations: operations,
            error_operations: 0,
            ignored_error_operations: 0,
            partial_operations: 0,
        }],
    }
}

fn events() -> Arc<Mutex<Vec<String>>> {
    Arc::new(Mutex::new(Vec::new()))
}

fn recorded(events: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
    events.lock().unwrap_or_else(|error| error.into_inner()).clone()
}

fn position(events: &[String], event: &str) -> Option<usize> {
    events.iter().position(|recorded| recorded == event)
}

#[tokio::test]
async fn chains_sharing_a_phase_run_concurrently_before_the_next_phase() -> Result<()> {
    let runtime = runtime()?;
    let plan = ProvisioningPlan::new()
        .phase(vec![chain(&runtime, "alpha")?, chain(&runtime, "beta")?])
        .phase(vec![chain(&runtime, "gamma")?]);
    let events = events();

    let merged = plan
        .execute_with({
            let events = Arc::clone(&events);
            move |name: &'static str, _deploy: PreparedDeploy| {
                let events = Arc::clone(&events);
                async move {
                    events.lock().unwrap_or_else(|error| error.into_inner()).push(format!("start:{name}"));
                    yield_now().await;
                    events.lock().unwrap_or_else(|error| error.into_inner()).push(format!("end:{name}"));
                    Ok(single_host_report(1))
                }
            }
        })
        .await?;

    let events = recorded(&events);
    let starts: Vec<usize> =
        ["start:alpha", "start:beta"].into_iter().filter_map(|event| position(&events, event)).collect();
    let ends: Vec<usize> = ["end:alpha", "end:beta"].into_iter().filter_map(|event| position(&events, event)).collect();
    let gamma_start = position(&events, "start:gamma").ok_or_else(|| anyhow::anyhow!("finish chain did not start"))?;

    assert_eq!(starts.len(), 2, "both first-phase chains should start: {events:?}");
    assert_eq!(ends.len(), 2, "both first-phase chains should end: {events:?}");
    assert!(starts.iter().all(|start| *start < gamma_start), "phase barrier was crossed early: {events:?}");
    assert!(ends.iter().all(|end| *end < gamma_start), "phase barrier was crossed early: {events:?}");

    let first_end = ends.iter().min().copied().ok_or_else(|| anyhow::anyhow!("no chain finished"))?;
    assert!(starts.iter().all(|start| *start < first_end), "chains did not overlap: {events:?}");

    assert_eq!(merged.hosts.len(), 1);
    assert_eq!(merged.hosts[0].operations, 3);
    Ok(())
}

#[tokio::test]
async fn a_failing_chain_is_named_and_later_phases_do_not_run() -> Result<()> {
    let runtime = runtime()?;
    let plan = ProvisioningPlan::new()
        .phase(vec![chain(&runtime, "healthy")?, chain(&runtime, "broken")?])
        .phase(vec![chain(&runtime, "later")?]);
    let events = events();

    let error = plan
        .execute_with({
            let events = Arc::clone(&events);
            move |name: &'static str, _deploy: PreparedDeploy| {
                let events = Arc::clone(&events);
                async move {
                    events.lock().unwrap_or_else(|error| error.into_inner()).push(format!("start:{name}"));
                    if name == "broken" {
                        anyhow::bail!("simulated provisioning failure");
                    }
                    Ok(single_host_report(1))
                }
            }
        })
        .await
        .err()
        .ok_or_else(|| anyhow::anyhow!("a failing chain should surface an error"))?;

    let message = format!("{error:#}");
    assert!(message.contains("provisioning chain 'broken' failed"), "{message}");
    assert!(message.contains("simulated provisioning failure"), "{message}");

    let events = recorded(&events);
    assert!(position(&events, "start:healthy").is_some(), "sibling chain should still run: {events:?}");
    assert!(position(&events, "start:later").is_none(), "later phase ran after a failure: {events:?}");
    Ok(())
}

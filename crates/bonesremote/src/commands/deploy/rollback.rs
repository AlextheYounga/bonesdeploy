use anyhow::Result;

use crate::privileges;
use crate::release::SiteMutation;
use crate::release::rollback;
use crate::runtime::service;

pub fn rollback(site: &str) -> Result<()> {
    privileges::ensure_root("bonesremote release rollback")?;
    // Rollback mutates live site state, so it must be serialized with deploy,
    // cancellation, pruning, and config receive like every other mutation.
    let mutation = SiteMutation::acquire(site)?;
    let outcome = rollback::run(&mutation, || service::run_for_release(&mutation))?;

    println!("Rollback complete: {} -> {}", outcome.current, outcome.previous);
    Ok(())
}

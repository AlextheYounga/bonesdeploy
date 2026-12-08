use crate::{control_plane, privileges};
use anyhow::Result;

pub fn sync(site: &str) -> Result<()> {
    privileges::ensure_root("bonesremote config sync")?;
    let content = control_plane::read_stdin_config()?;
    control_plane::sync(site, &content)
}

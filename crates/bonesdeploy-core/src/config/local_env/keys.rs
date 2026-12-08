use crate::names::MANAGED_ENV_PREFIX;

/// Reserved prefix for local BonesDeploy values in the root `.env`.
pub(crate) const MANAGED_PREFIX: &str = MANAGED_ENV_PREFIX;

pub(super) const HOST: &str = "HOST";
pub(super) const DOMAIN: &str = "DOMAIN";
pub(super) const EMAIL: &str = "EMAIL";
pub(super) const BORG_PASSPHRASE: &str = "BORG_PASSPHRASE";

pub(super) const LOCAL: &[&str] = &[HOST, DOMAIN, EMAIL, BORG_PASSPHRASE];

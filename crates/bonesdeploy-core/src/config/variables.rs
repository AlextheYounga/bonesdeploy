//! Environment-variable vocabulary shared by deployment scripts and containers.

pub const PROJECT_NAME: &str = "PROJECT_NAME";
pub const PROJECT_ROOT: &str = "PROJECT_ROOT";
pub const REPO_PATH: &str = "REPO_PATH";
pub const WEB_ROOT: &str = "WEB_ROOT";
pub const SERVICE_USER: &str = "SERVICE_USER";
pub const BUILD_CACHE_DIR: &str = "BUILD_CACHE_DIR";
pub const BUILD_APT_PACKAGES: &str = "BONES_BUILD_APT_PACKAGES";
pub const BUILD_PHP_EXTENSIONS: &str = "BONES_BUILD_PHP_EXTENSIONS";
pub const BUILD_COREPACK: &str = "BONES_BUILD_COREPACK";

pub const CONTAINER_CONTROLLED: &[&str] = &[
    PROJECT_NAME,
    PROJECT_ROOT,
    REPO_PATH,
    WEB_ROOT,
    SERVICE_USER,
    BUILD_CACHE_DIR,
    BUILD_APT_PACKAGES,
    BUILD_PHP_EXTENSIONS,
    BUILD_COREPACK,
];

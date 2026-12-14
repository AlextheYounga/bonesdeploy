use std::env;
use std::path::{Path, PathBuf};

use crate::names::{HOME, LOCAL_DATA_DIR, XDG_DATA_HOME};

mod deployment;

pub use deployment::DeploymentPaths;

pub const DEFAULT_PROJECT_ROOT_PARENT: &str = "/srv/sites";
pub const DEFAULT_CONF_ROOT_PARENT: &str = "/srv/conf";
pub const CONF_MAINTENANCE_DIR: &str = "maintenance";
pub const DEFAULT_WEB_ROOT: &str = "public";

pub const DEPLOY_USER: &str = "deploy";
pub const DEFAULT_GROUP: &str = "www-data";

pub const ETC_NGINX_SITES_AVAILABLE: &str = "/etc/nginx/sites-available";
pub const ETC_NGINX_SITES_ENABLED: &str = "/etc/nginx/sites-enabled";
pub const ETC_SYSTEMD_SYSTEM: &str = "/etc/systemd/system";
pub const ETC_APPARMOR_D: &str = "/etc/apparmor.d";
pub const ETC_LETSENCRYPT_LIVE: &str = "/etc/letsencrypt/live";
pub const ETC_LETSENCRYPT_ARCHIVE: &str = "/etc/letsencrypt/archive";
pub const ETC_LETSENCRYPT_RENEWAL: &str = "/etc/letsencrypt/renewal";
pub const ETC_SSL_CERTS: &str = "/etc/ssl/certs";
pub const ETC_SSL_PRIVATE: &str = "/etc/ssl/private";
pub const ETC_SUDOERS_D: &str = "/etc/sudoers.d";
pub const ETC_SSH_SSHD_CONFIG_D: &str = "/etc/ssh/sshd_config.d";
pub const ETC_OS_RELEASE: &str = "/etc/os-release";
pub const ETC_PASSWD: &str = "/etc/passwd";
pub const ETC_GROUP: &str = "/etc/group";
pub const APPARMOR_ENABLED_PARAM: &str = "/sys/module/apparmor/parameters/enabled";
pub const APPARMOR_PROFILES: &str = "/sys/kernel/security/apparmor/profiles";
pub const USR_LOCAL_BIN: &str = "/usr/local/bin";
pub const BONESDEPLOY_LOG_ROOT: &str = "/var/log/bonesdeploy";
pub const RUNTIME_SOCKET_PARENT: &str = "/run";

pub const OLD_BONES_DIR: &str = ".bones";
pub const LOCAL_INFRA_DIR: &str = "infra";
pub const LOCAL_INFRA_DEPLOYMENT_DIR: &str = "infra/deployment";
pub const LOCAL_INFRA_TEMPLATES_DIR: &str = "infra/templates";
pub const LOCAL_INFRA_SECRETS_DIR: &str = "infra/secrets";
pub const LOCAL_INFRA_ENV_SECRET: &str = "infra/secrets/.env.gpg";
pub const DOT_ENV: &str = ".env";
pub const CONFIG_FILE: &str = "infra/config.ron";
pub const CONTROL_PLANE_CONFIG_FILE: &str = "config.ron";
/// BonesRemote control-plane previous-format snapshot that a successful
/// `config sync` removes.
pub const CONTROL_PLANE_PREVIOUS_SNAPSHOT: &str = "bones.json";

pub const BONES_DIR: &str = "bones";
pub const NGINX_CONF: &str = "nginx.conf";
pub const INDEX_HTML: &str = "index.html";
pub const GIT_HEAD: &str = "HEAD";
pub const DEPLOYMENT_DIR: &str = "deployment";
pub const DEPLOYMENT_FUNCTIONS_FILE: &str = "functions.sh";
pub const DEPLOYMENT_MISE_FILE: &str = "mise.sh";
pub const DEPLOYMENT_BUILD_DIR: &str = "build";
pub const DEPLOYMENT_PREPARE_DIR: &str = "prepare";
pub const RELEASES_DIR: &str = "releases";
pub const SHARED_DIR: &str = "shared";
pub const BUILD_DIR: &str = "build";
pub const WORKSPACE_DIR: &str = "workspace";
pub const LOGS_DIR: &str = "logs";
pub const CURRENT_LINK: &str = "current";
pub const STAGED_RELEASE_FILE: &str = "staged-release";
pub const ACTIVE_DEPLOYMENT_FILE: &str = "active-deployment.json";
pub const DEPLOYMENT_STATE_FILE: &str = "deployment.json";
pub const DEPLOYMENT_LOCK_FILE: &str = "deployment.lock";
pub const RECOVERY_DIR: &str = "recovery";
pub const TMP_BUILDS_DIR: &str = "tmp";
pub const PLACEHOLDER_RELEASE_NAME: &str = "19700101_000000";
pub const SUDOERS_FILE: &str = "bonesdeploy";
pub const SUDOERS_PATH: &str = "/etc/sudoers.d/bonesdeploy";
pub const BONESDEPLOY_BINARY: &str = "bonesdeploy";
pub const BONESREMOTE_BINARY: &str = "bonesremote";
pub const BONESREMOTE_CONFIG_DIR: &str = "/root/.config/bonesremote";
pub const BONESREMOTE_SITES_DIR: &str = "sites";
pub const BACKUPS_ROOT: &str = "/var/lib/bonesdeploy/backups";
pub const BORG_PASSPHRASE_FILE: &str = ".borg_passphrase";
pub const BONESDEPLOY_USERS_ROOT: &str = "/var/lib/bonesdeploy/users";
pub const IMAGE_STORE_GRAPH_ROOT: &str = "/var/lib/bonesdeploy/image-store";
pub const IMAGE_STORE_RUN_ROOT: &str = "/run/bonesdeploy/image-store";
pub const IMAGE_STORE_STORAGE_CONF: &str = "/etc/bonesdeploy/image-store-storage.conf";
pub const IMAGE_STORE_BASE_IMAGE: &str = "docker.io/library/buildpack-deps:bookworm-curl@sha256:47829a8a72a39ce95fd43d0676572a3e6b7488caa2d6cadae9fe90b0ff77e755";
pub const IMAGE_STORE_BASE_IMAGE_DIGEST: &str =
    "sha256:47829a8a72a39ce95fd43d0676572a3e6b7488caa2d6cadae9fe90b0ff77e755";
pub const BUILD_CACHE_DIR: &str = "cache";
pub const NGINX_SOCKET: &str = "nginx.sock";
pub const NGINX_PID: &str = "nginx.pid";
pub const DEFAULT_NGINX_SITE: &str = "default";
pub const BONESDEPLOY_NGINX_DEFAULT_DENY_SITE: &str = "00-bonesdeploy-default-deny.conf";
pub const BONESDEPLOY_NGINX_DEFAULT_DENY_CERT: &str = "bonesdeploy-default-deny.crt";
pub const BONESDEPLOY_NGINX_DEFAULT_DENY_KEY: &str = "bonesdeploy-default-deny.key";
pub const SYSTEMD_TARGET_SUFFIX: &str = ".target";
pub const SYSTEMD_SERVICE_SUFFIX: &str = ".service";

#[must_use]
pub fn joined(root: &str, child: &str) -> String {
    Path::new(root).join(child).display().to_string()
}

pub const HOOKS_DIR: &str = "hooks";
pub const KIT_DEPLOYMENT_DIR: &str = "deployment/";
pub const BONES_CONFIG_PROJECTS_DIR: &str = "projects";
pub const BONESDEPLOY_DIR: &str = "bonesdeploy";
pub const GITIGNORE_FILE: &str = ".gitignore";

/// Legacy project-root configuration rejected on load; settings live in
/// [`CONFIG_FILE`] under `infra/` instead.
pub const LEGACY_PROJECT_CONFIG_FILE: &str = "config.ron";
/// Legacy project-root JSON configuration rejected on load.
pub const LEGACY_PROJECT_CONFIG_JSON: &str = "bonesdeploy.json";
/// Legacy root build-environment file rejected on load; values live in
/// `deployment.build.env` inside [`CONFIG_FILE`].
pub const LEGACY_BUILD_ENV_FILE: &str = ".env.build";

pub const LOCAL_INFRA_FRAMEWORK_DIR: &str = "infra/framework";
pub const LOCAL_INFRA_FRAMEWORK_TEMPLATES_DIR: &str = "infra/framework/templates";
pub const LOCAL_INFRA_FRAMEWORK_DEFINITION: &str = "infra/framework/framework.ron";
pub const LOCAL_INFRA_FRAMEWORK_ENV_EXAMPLE: &str = "infra/framework/.env.example";

pub const COMPOSE_BASE_FILES: [&str; 4] = ["compose.yaml", "compose.yml", "docker-compose.yaml", "docker-compose.yml"];
pub const COMPOSE_OVERRIDE_YAML: &str = "compose.override.yaml";
pub const COMPOSE_OVERRIDE_YML: &str = "compose.override.yml";
pub const COMPOSE_OVERRIDE_FILES: [&str; 2] = [COMPOSE_OVERRIDE_YAML, COMPOSE_OVERRIDE_YML];
/// Release-carried generated Compose override (dotted so it is not mistaken
/// for a project file).
pub const COMPOSE_RELEASE_OVERRIDE_FILE: &str = ".bonesdeploy-compose.override.yaml";
pub const COMPOSE_IMAGE_INVENTORY_FILE: &str = ".bonesdeploy-compose-images.json";
pub const COMPOSE_IMAGE_ARCHIVE_FILE: &str = ".bonesdeploy-compose-images.tar";

pub const LOCAL_BUILD_LOCK_FILE: &str = "local-build.lock";

/// Proc filesystem root used to inspect live processes.
pub const PROC_FS: &str = "/proc";
pub const APT_AUTO_UPGRADES: &str = "/etc/apt/apt.conf.d/20auto-upgrades";
pub const APT_UNATTENDED_UPGRADES: &str = "/etc/apt/apt.conf.d/50unattended-upgrades";
pub const ETC_APT_KEYRINGS: &str = "/etc/apt/keyrings";
pub const ETC_APT_SOURCES_LIST_D: &str = "/etc/apt/sources.list.d";
pub const CLOUDFLARED_APT_GPG_KEY: &str = "/etc/apt/keyrings/cloudflare-main.gpg";
pub const CLOUDFLARED_APT_SOURCES: &str = "/etc/apt/sources.list.d/cloudflared.list";
pub const DOCKER_APT_GPG_KEY: &str = "/etc/apt/keyrings/docker.asc";
pub const DOCKER_APT_SOURCES: &str = "/etc/apt/sources.list.d/docker.sources";
pub const PHP_SURY_GPG_KEYRING: &str = "/usr/share/keyrings/deb.sury.org-php.gpg";
pub const PHP_SURY_KEYRING_DOWNLOAD: &str = "/tmp/debsuryorg-archive-keyring.deb";
pub const ETC_FAIL2BAN_JAIL_LOCAL: &str = "/etc/fail2ban/jail.local";
pub const ETC_MODPROBE_DISABLE_ALGIF: &str = "/etc/modprobe.d/disable-algif.conf";
pub const ETC_STARSHIP_CONFIG: &str = "/etc/starship.toml";
pub const ETC_PROFILE_D_BONESINFRA_SHELL: &str = "/etc/profile.d/bonesinfra-shell.sh";
pub const ETC_XDG_NVIM: &str = "/etc/xdg/nvim";
pub const USR_LOCAL_LIB_BONESINFRA: &str = "/usr/local/lib/bonesinfra";
pub const BONESINFRA_SERVICES_ROOT: &str = "/etc/bonesinfra/services";
pub const BONESDEPLOY_RUNTIME_IMAGES_ROOT: &str = "/var/lib/bonesdeploy/runtime-images";
pub const MISE_ROOT: &str = "/opt/bonesdeploy/mise";
pub const MISE_INSTALLS: &str = "/opt/bonesdeploy/mise/data/installs";
pub const NOLOGIN_SHELL: &str = "/usr/sbin/nologin";
pub const DEFAULT_DOCKER_HOST: &str = "unix:///var/run/docker.sock";

/// bonesinfra source assets installed to the host by provisioning.
pub const ASSET_INSTALL_DEBIAN_ALIASES: &str = "scripts/install-debian-aliases.sh";
pub const ASSET_INSTALL_NEOVIM: &str = "scripts/install-neovim.sh";
pub const ASSET_INSTALL_NEOVIM_CONFIG: &str = "scripts/install-neovim-config.sh";
pub const ASSET_INSTALL_MISE_RUNTIME: &str = "scripts/install-mise-runtime.sh";
pub const ASSET_STARSHIP_TOML: &str = "starship.toml";
pub const ASSET_BONESINFRA_SHELL_PROFILE: &str = "profile.d/bonesinfra-shell.sh";

// Managed template names rendered from the project's `infra/templates/`
// snapshot. Paths are relative to that snapshot's root.
pub const TEMPLATE_APPARMOR_APP: &str = "apparmor/app-profile.j2";
pub const TEMPLATE_APPARMOR_PROJECT_NGINX: &str = "apparmor/project-nginx-profile.j2";
pub const TEMPLATE_APT_CLOUDFLARED_LIST: &str = "apt/cloudflared.list.j2";
pub const TEMPLATE_APT_DOCKER_SOURCES: &str = "apt/docker.sources.j2";
pub const TEMPLATE_CRON_BACKUP: &str = "cron/backup.cron.j2";
pub const TEMPLATE_FAIL2BAN_JAIL_LOCAL: &str = "fail2ban/jail.local.j2";
pub const TEMPLATE_MODPROBE_DISABLE_ALGIF: &str = "modprobe/disable-algif.conf.j2";
pub const TEMPLATE_NGINX_APP_SITE: &str = "nginx/app-site-nginx.conf.j2";
pub const TEMPLATE_NGINX_CLOUDFLARED: &str = "nginx/cloudflared.conf.j2";
pub const TEMPLATE_NGINX_COMPOSE_SITE: &str = "nginx/compose-site-nginx.conf.j2";
pub const TEMPLATE_NGINX_DEFAULT_DENY: &str = "nginx/default-deny.conf.j2";
pub const TEMPLATE_NGINX_INDEX: &str = "nginx/index.html.j2";
pub const TEMPLATE_NGINX_MAINTENANCE: &str = "nginx/maintenance.html.j2";
pub const TEMPLATE_NGINX_PHP_SITE: &str = "nginx/php-site-nginx.conf.j2";
pub const TEMPLATE_NGINX_ROUTER: &str = "nginx/router.conf.j2";
pub const TEMPLATE_NGINX_SITE_SERVICE: &str = "nginx/site-nginx.service.j2";
pub const TEMPLATE_NGINX_STATIC_SITE: &str = "nginx/static-site-nginx.conf.j2";
pub const TEMPLATE_PHP_FPM_POOL: &str = "php/php-fpm-pool.conf.j2";
pub const TEMPLATE_SCRIPTS_CLEANUP_ORPHANED_PHP_POOLS: &str = "scripts/cleanup-orphaned-php-pools.sh.j2";
pub const TEMPLATE_SCRIPTS_COPY_SSH_AUTHORIZED_KEYS: &str = "scripts/copy-ssh-authorized-keys.sh.j2";
pub const TEMPLATE_SCRIPTS_ENSURE_DEFAULT_DENY_SSL: &str = "scripts/ensure-default-deny-ssl.sh.j2";
pub const TEMPLATE_SCRIPTS_ETCKEEPER_RECORD: &str = "scripts/etckeeper-record.sh.j2";
pub const TEMPLATE_SCRIPTS_INSTALL_BONESREMOTE: &str = "scripts/install-bonesremote.sh.j2";
pub const TEMPLATE_SSHD_ROOT_LOGIN: &str = "sshd/99-bonesdeploy-root-login.conf.j2";
pub const TEMPLATE_SUDOERS_BONESDEPLOY: &str = "sudoers/bonesdeploy.j2";
pub const TEMPLATE_SYSTEMD_APP: &str = "systemd/app.service.j2";
pub const TEMPLATE_SYSTEMD_CLOUDFLARED: &str = "systemd/cloudflared.service.j2";
pub const TEMPLATE_SYSTEMD_COMPOSE: &str = "systemd/compose.service.j2";
pub const TEMPLATE_SYSTEMD_PROJECT: &str = "systemd/project.service.j2";
pub const TEMPLATE_SYSTEMD_SITE_TARGET: &str = "systemd/site.target.j2";
pub const TEMPLATE_UNATTENDED_UPGRADES_20: &str = "unattended-upgrades/20auto-upgrades.j2";
pub const TEMPLATE_UNATTENDED_UPGRADES_50: &str = "unattended-upgrades/50unattended-upgrades.j2";

#[must_use]
pub fn default_project_root_for(project_name: &str) -> String {
    Path::new(DEFAULT_PROJECT_ROOT_PARENT).join(project_name).display().to_string()
}

/// Root-controlled directory holding one site's privileged runtime
/// configuration (`nginx.conf` and BonesRemote's control-plane snapshot).
#[must_use]
pub fn conf_root_for(project_name: &str) -> PathBuf {
    Path::new(DEFAULT_CONF_ROOT_PARENT).join(project_name)
}

/// Deliberately runtime-owned subtree of [`conf_root_for`] containing the
/// maintenance page and its enabled marker.
#[must_use]
pub fn conf_maintenance_dir_for(project_name: &str) -> PathBuf {
    conf_root_for(project_name).join(CONF_MAINTENANCE_DIR)
}

#[must_use]
pub fn default_web_root() -> String {
    DEFAULT_WEB_ROOT.to_string()
}

#[must_use]
pub fn branch_ref(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

#[must_use]
pub fn ssl_certificate_path(domain: &str) -> String {
    Path::new(ETC_LETSENCRYPT_LIVE).join(domain).join("fullchain.pem").display().to_string()
}

#[must_use]
pub fn ssl_certificate_key_path(domain: &str) -> String {
    Path::new(ETC_LETSENCRYPT_LIVE).join(domain).join("privkey.pem").display().to_string()
}

#[must_use]
pub fn site_target_name(project_name: &str) -> String {
    format!("{project_name}.target")
}

/// Nginx configuration filename for a project's site.
#[must_use]
pub fn nginx_site_config_name(project_name: &str) -> String {
    format!("{project_name}.conf")
}

/// Cloudflared tunnel nginx configuration filename for a project's site.
#[must_use]
pub fn cloudflared_site_config_name(project_name: &str) -> String {
    format!("bonesdeploy-cloudflared-{project_name}.conf")
}

#[must_use]
pub fn bonesremote_sites_root() -> PathBuf {
    bonesremote_config_root().join(BONESREMOTE_SITES_DIR)
}

#[must_use]
pub fn bonesremote_site_root(site: &str) -> PathBuf {
    bonesremote_sites_root().join(site)
}

/// The per-site deployment lock shared by BonesRemote and the CLI rebuild guard.
#[must_use]
pub fn deployment_lock_path(sites_root: &Path, site: &str) -> PathBuf {
    sites_root.join(format!(".{site}.{DEPLOYMENT_LOCK_FILE}"))
}

#[must_use]
pub fn bonesremote_staged_release_path(site: &str) -> PathBuf {
    bonesremote_site_root(site).join(STAGED_RELEASE_FILE)
}

#[must_use]
pub fn bonesremote_tmp_builds_root(site: &str) -> PathBuf {
    bonesremote_site_root(site).join(TMP_BUILDS_DIR)
}

#[must_use]
pub fn bonesremote_site_logs(site: &str) -> PathBuf {
    bonesremote_site_root(site).join(LOGS_DIR)
}

#[must_use]
pub fn site_backup_repository_path(site: &str) -> PathBuf {
    Path::new(BACKUPS_ROOT).join(format!("{site}.borg"))
}

/// A deleted site's key remains outside its removable registration directory.
#[must_use]
pub fn retained_borg_passphrase_filename(site: &str) -> String {
    format!(".{site}.borg-passphrase")
}

#[must_use]
pub fn bonesremote_site_passphrase_path(site: &str) -> PathBuf {
    bonesremote_site_root(site).join(BORG_PASSPHRASE_FILE)
}

#[must_use]
pub fn bonesdeploy_user_home(user: &str) -> PathBuf {
    Path::new(BONESDEPLOY_USERS_ROOT).join(user)
}

#[must_use]
pub fn bonesdeploy_user_cache(user: &str) -> PathBuf {
    bonesdeploy_user_home(user).join(BUILD_CACHE_DIR)
}

#[must_use]
pub fn bonesremote_sites_root_resolved() -> PathBuf {
    if let Some(root) = env::var_os("BONESREMOTE_SITES_ROOT") {
        let raw = root.to_string_lossy().to_string();
        if !raw.trim().is_empty() {
            return PathBuf::from(raw);
        }
    }
    bonesremote_sites_root()
}

#[must_use]
pub fn bonesremote_global_link() -> PathBuf {
    Path::new(USR_LOCAL_BIN).join(BONESREMOTE_BINARY)
}

fn home_dir() -> PathBuf {
    env::var(HOME).map_or_else(|_| PathBuf::from("/root"), PathBuf::from)
}

#[must_use]
pub fn bones_config_root() -> PathBuf {
    if let Some(dir) = env::var("XDG_CONFIG_HOME").ok().filter(|v| !v.is_empty()) {
        Path::new(&dir).join("bonesdeploy")
    } else {
        home_dir().join(".config/bonesdeploy")
    }
}

#[must_use]
pub fn bones_projects_root() -> PathBuf {
    bones_config_root().join(BONES_CONFIG_PROJECTS_DIR)
}

#[must_use]
pub fn bones_data_root() -> PathBuf {
    if let Some(dir) = env::var(XDG_DATA_HOME).ok().filter(|v| !v.is_empty()) {
        return Path::new(&dir).join(BONESDEPLOY_DIR);
    }
    home_dir().join(LOCAL_DATA_DIR).join(BONESDEPLOY_DIR)
}

#[must_use]
pub fn bones_cache_root() -> PathBuf {
    if let Some(dir) = env::var("XDG_CACHE_HOME").ok().filter(|v| !v.is_empty()) {
        return Path::new(&dir).join(BONESDEPLOY_DIR);
    }
    home_dir().join(".cache").join(BONESDEPLOY_DIR)
}

#[must_use]
pub fn bones_state_root() -> PathBuf {
    if let Some(dir) = env::var("XDG_STATE_HOME").ok().filter(|v| !v.is_empty()) {
        Path::new(&dir).join("bonesdeploy")
    } else {
        home_dir().join(".local/state/bonesdeploy")
    }
}
#[must_use]
pub fn bonesremote_config_root() -> PathBuf {
    PathBuf::from(BONESREMOTE_CONFIG_DIR)
}

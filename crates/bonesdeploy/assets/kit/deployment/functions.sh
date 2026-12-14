#!/usr/bin/env bash

source "$(dirname -- "${BASH_SOURCE[0]}")/mise.sh"
COREPACK_COMPAT_VERSION="0.31.0"
COREPACK_MODERN_VERSION="0.34.5"

log() {
	echo "[bonesdeploy] $*"
}

die() {
	echo "[bonesdeploy] $*" >&2
	exit 1
}

install_build_packages() {
	local -a packages=()
	local package
	read -r -a packages <<<"${BONES_BUILD_APT_PACKAGES:-}"
	packages+=("$@")
	[ "${#packages[@]}" -gt 0 ] || return 0
	for package in "${packages[@]}"; do
		[[ "$package" =~ ^[[:alnum:]][[:alnum:]+.-]*$ ]] || die "Invalid build package: $package"
	done
	apt-get update
	DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "${packages[@]}"
}

on_error() {
	local status=$?
	echo "[bonesdeploy] Failed at line $LINENO: $BASH_COMMAND (status $status)" >&2
	exit "$status"
}

trap on_error ERR

configure_build_cache() {
	[ -n "${BUILD_CACHE_DIR:-}" ] || return 0

	local directory
	for directory in \
		"$BUILD_CACHE_DIR/corepack" \
		"$BUILD_CACHE_DIR/npm" \
		"$BUILD_CACHE_DIR/pnpm" \
		"$BUILD_CACHE_DIR/yarn/cache" \
		"$BUILD_CACHE_DIR/yarn/global" \
		"$BUILD_CACHE_DIR/composer" \
		"$BUILD_CACHE_DIR/bundler" \
		"$BUILD_CACHE_DIR/mise/bin" \
		"$BUILD_CACHE_DIR/mise/data" \
		"$BUILD_CACHE_DIR/mise/cache" \
		"$BUILD_CACHE_DIR/mise/config"; do
		mkdir -p "$directory"
	done

	export COREPACK_HOME="$BUILD_CACHE_DIR/corepack"
	export NPM_CONFIG_CACHE="$BUILD_CACHE_DIR/npm"
	export PNPM_STORE_DIR="$BUILD_CACHE_DIR/pnpm"
	export YARN_CACHE_FOLDER="$BUILD_CACHE_DIR/yarn/cache"
	export YARN_GLOBAL_FOLDER="$BUILD_CACHE_DIR/yarn/global"
	export COMPOSER_CACHE_DIR="$BUILD_CACHE_DIR/composer"
	export BUNDLE_USER_CACHE="$BUILD_CACHE_DIR/bundler"
	BUILD_MISE_ROOT="$BUILD_CACHE_DIR/mise"
}

node_read_version_from_package_json() {
	local version

	version="$(awk '
		$0 ~ /"volta"[[:space:]]*:[[:space:]]*{/ {
			in_section = 1
		}

		in_section {
			line = $0
			if (sub(/.*"node"[[:space:]]*:[[:space:]]*"/, "", line)) {
				sub(/".*/, "", line)
				print line
				exit
			}
		}

		in_section && $0 ~ /}/ {
			in_section = 0
		}
	' package.json)"

	if [ -n "$version" ]; then
		echo "$version"
		return
	fi

	awk '
		$0 ~ /"engines"[[:space:]]*:[[:space:]]*{/ {
			in_section = 1
		}

		in_section {
			line = $0
			if (sub(/.*"node"[[:space:]]*:[[:space:]]*"/, "", line)) {
				sub(/".*/, "", line)
				print line
				exit
			}
		}

		in_section && $0 ~ /}/ {
			in_section = 0
		}
	' package.json
}

node_read_version() {
	if [ -n "${NODE_VERSION:-}" ]; then
		echo "$NODE_VERSION"
		return
	fi

	if [ -f .node-version ]; then
		head -n 1 .node-version
		return
	fi

	if [ -f .nvmrc ]; then
		head -n 1 .nvmrc
		return
	fi

	if [ -f .tool-versions ]; then
		awk '$1 == "nodejs" || $1 == "node" { print $2; exit }' .tool-versions
		return
	fi

	node_read_version_from_package_json
}

node_resolve_version() {
	node_read_version |
		head -n 1 |
		sed -e 's/#.*$//' -e 's/\r$//' -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//' -e 's/^v//' || true
}

node_assert_exact_version() {
	local version="$1"

	if [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$ ]]; then
		return
	fi

	die "Node requires an exact pinned version. Set NODE_VERSION or use .node-version, .nvmrc, .tool-versions, or package.json volta."
}

node_configure_paths() {
	local version="$1"

	: "${BUILD_CACHE_DIR:?BUILD_CACHE_DIR must be set by bonesremote}"

	NODE_DIR="$BUILD_MISE_ROOT/data/installs/node/$version"
	NODE_BIN="$NODE_DIR/bin/node"

	export NODE_DIR NODE_BIN
}

node_is_installed() {
	local version="$1"

	[ -x "$NODE_BIN" ] && "$NODE_BIN" --version | grep -Fxq "v$version"
}

node_corepack_version() {
	local node_version major minor
	node_version="$(node --version)"
	node_version="${node_version#v}"
	major="${node_version%%.*}"
	minor="${node_version#*.}"
	minor="${minor%%.*}"

	# Corepack 0.25+ requires Node >= 18.17 / >= 20.10 (uses URL.canParse).
	if [ "$major" -lt 18 ] ||
		{ [ "$major" -eq 18 ] && [ "$minor" -lt 17 ]; } ||
		{ [ "$major" -eq 20 ] && [ "$minor" -lt 10 ]; }; then
		echo "0.24.1"
	elif [ "$major" -eq 18 ]; then
		echo "$COREPACK_COMPAT_VERSION"
	else
		echo "$COREPACK_MODERN_VERSION"
	fi
}

node_ensure_corepack() {
	export PATH="$NODE_DIR/bin:$PATH"
	[ "${BONES_BUILD_COREPACK:-true}" = "true" ] || return 0

	local target_version installed_version
	target_version="$(node_corepack_version)"
	# Corepack stores its resolved executable path in the package-manager cache.
	# Keep caches versioned so an upgrade cannot reuse incompatible metadata.
	export COREPACK_HOME="$BUILD_CACHE_DIR/corepack/$target_version"
	mkdir -p "$COREPACK_HOME"
	installed_version="$(corepack --version 2>/dev/null || true)"
	if [ "$installed_version" != "$target_version" ]; then
		log "Installing Corepack ${target_version}..."
		MISE_SKIP_RESHIM=1 npm install --global --prefix "$NODE_DIR" "corepack@${target_version}"
	fi

	corepack enable --install-directory "$NODE_DIR/bin" 2>/dev/null || true
}

install_node_dependencies() {
	local version major

	version="$(node_resolve_version)"
	node_assert_exact_version "$version"
	node_configure_paths "$version"
	major="${version%%.*}"
	major="${major#"${major%%[!0]*}"}"
	major="${major:-0}"
	if [ "${#major}" -gt 2 ] || [ "$major" -ge 25 ]; then
		apt-get update
		DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends libatomic1
	fi

	if node_is_installed "$version"; then
		log "Using cached Node v${version}..."
	else
		mise_install_runtime node "$version"
		node_is_installed "$version" || die "mise did not install Node $version"
	fi

	node_ensure_corepack
	log "Node: $(node --version)"
	log "npm:  $(npm --version)"
}

node_enable_toolchain() {
	local version

	version="$(node_resolve_version)"
	node_assert_exact_version "$version"
	node_configure_paths "$version"

	export PATH="$NODE_DIR/bin:$PATH"
	command -v node >/dev/null 2>&1 || die "node not found"
	command -v npm >/dev/null 2>&1 || die "npm not found"
	node_is_installed "$version" || die "Cached Node installation is missing or has the wrong version"
	node_ensure_corepack
}

configure_build_cache

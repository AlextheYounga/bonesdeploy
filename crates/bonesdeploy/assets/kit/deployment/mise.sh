#!/usr/bin/env bash
# Sourced by functions.sh; installer policy is supplied by the Rust build contract.
mise_bootstrap() {
	local binary="$BUILD_MISE_ROOT/bin/mise"
	: "${BONES_MISE_VERSION:?Missing managed mise policy}"
	: "${BONES_MISE_BINARY_URL:?Missing managed mise URL}"
	: "${BONES_MISE_BINARY_SHA256:?Missing managed mise checksum}"
	if printf '%s  %s\n' "$BONES_MISE_BINARY_SHA256" "$binary" | sha256sum --check --status - 2>/dev/null; then
		return
	fi
	local temporary_dir temporary_binary
	temporary_dir="$(mktemp -d "$BUILD_MISE_ROOT/bin/.mise.XXXXXX")"
	temporary_binary="$temporary_dir/mise"
	if ! curl -fsSL --retry 3 -o "$temporary_binary" "$BONES_MISE_BINARY_URL" ||
		! printf '%s  %s\n' "$BONES_MISE_BINARY_SHA256" "$temporary_binary" | sha256sum --check --status -; then
		rm -f "$temporary_binary"
		rmdir "$temporary_dir"
		die "mise download or checksum verification failed"
	fi
	chmod 0755 "$temporary_binary"
	if [[ "$("$temporary_binary" --version | awk '{print $1}')" != "$BONES_MISE_VERSION" ]]; then
		rm -f "$temporary_binary"
		rmdir "$temporary_dir"
		die "Unexpected mise version"
	fi
	mv -f "$temporary_binary" "$binary"
	rmdir "$temporary_dir"
}

mise_export_environment() {
	export MISE_DATA_DIR="$BUILD_MISE_ROOT/data"
	export MISE_INSTALLS_DIR="$BUILD_MISE_ROOT/data/installs"
	export MISE_CACHE_DIR="$BUILD_MISE_ROOT/cache"
	export MISE_CONFIG_DIR="$BUILD_MISE_ROOT/config"
	export MISE_CONFIG_FILE="$BUILD_MISE_ROOT/config/config.toml"
	export MISE_GLOBAL_CONFIG_FILE="$BUILD_MISE_ROOT/config/config.toml"
	export MISE_SYSTEM_CONFIG_FILE="$BUILD_MISE_ROOT/config/config.toml"
	export MISE_AUTO_UPDATE=false MISE_NO_HOOKS=true MISE_SAFE=true
	export MISE_OVERRIDE_CONFIG_FILENAMES=.bonesdeploy-mise-disabled
	export MISE_OVERRIDE_TOOL_VERSIONS_FILENAMES=none
	# Runtime installs add RubyGems plugins that call `mise reshim`, so the
	# managed binary must stay reachable for every later gem operation.
	export PATH="$BUILD_MISE_ROOT/bin:$PATH"
}

mise_install_runtime() {
	local tool="$1" version="$2"
	if [[ "$tool" = node ]]; then
		node_assert_exact_version "$version"
	else
		[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "$tool requires an exact X.Y.Z version in config.ron"
	fi
	mise_bootstrap
	# Never discover or execute project mise configuration, hooks, or plugins.
	(
		cd /
		env -i HOME=/root PATH=/usr/local/bin:/usr/bin:/bin \
			MISE_DATA_DIR="$BUILD_MISE_ROOT/data" MISE_INSTALLS_DIR="$BUILD_MISE_ROOT/data/installs" \
			MISE_CACHE_DIR="$BUILD_MISE_ROOT/cache" MISE_CONFIG_DIR="$BUILD_MISE_ROOT/config" \
			MISE_CONFIG_FILE="$BUILD_MISE_ROOT/config/config.toml" \
			MISE_GLOBAL_CONFIG_FILE="$BUILD_MISE_ROOT/config/config.toml" \
			MISE_SYSTEM_CONFIG_FILE="$BUILD_MISE_ROOT/config/config.toml" \
			MISE_ALL_COMPILE=false MISE_NODE_COMPILE=false MISE_PYTHON_COMPILE=false MISE_RUBY_COMPILE=false \
			MISE_REGISTRY_FLOATING=false MISE_AUTO_UPDATE=false MISE_NO_HOOKS=true MISE_SAFE=true \
			MISE_OVERRIDE_CONFIG_FILENAMES=.bonesdeploy-mise-disabled MISE_OVERRIDE_TOOL_VERSIONS_FILENAMES=none \
			MISE_SLSA=true MISE_GITHUB_ATTESTATIONS=true \
			"$BUILD_MISE_ROOT/bin/mise" install "$tool@$version"
	)
}

ruby_enable_toolchain() {
	local version="${RUBY_VERSION:-}"
	[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "Ruby requires an exact X.Y.Z version in config.ron"
	RUBY_DIR="$BUILD_MISE_ROOT/data/installs/ruby/$version"
	RUBY_BIN="$RUBY_DIR/bin/ruby"
	if [ ! -x "$RUBY_BIN" ]; then
		mise_install_runtime ruby "$version"
	fi
	[[ "$("$RUBY_BIN" -e 'print RUBY_VERSION')" = "$version" ]] || die "Ruby runtime version mismatch"
	export RUBY_DIR RUBY_BIN
	mise_export_environment
	export PATH="$RUBY_DIR/bin:$PATH"
	log "Ruby: $("$RUBY_BIN" --version)"
}

python_enable_toolchain() {
	local version="${PYTHON_VERSION:-}"
	[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "Python requires an exact X.Y.Z version in config.ron"
	PYTHON_DIR="$BUILD_MISE_ROOT/data/installs/python/$version"
	PYTHON_BIN="$PYTHON_DIR/bin/python"
	if [ ! -x "$PYTHON_BIN" ]; then
		mise_install_runtime python "$version"
	fi
	[[ "$("$PYTHON_BIN" --version)" = "Python $version" ]] || die "Python runtime version mismatch"
	export PYTHON_DIR PYTHON_BIN
	export PATH="$PYTHON_DIR/bin:$PATH"
	log "Python: $("$PYTHON_BIN" --version)"
}

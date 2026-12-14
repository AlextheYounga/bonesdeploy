#!/usr/bin/env bash
set -euo pipefail
tool="${1:?Runtime tool required}"
version="${2:?Exact runtime version required}"
link_path="${3:?Site runtime link required}"
mise_version="${4:?mise version required}"
mise_url="${5:?mise URL required}"
mise_sha256="${6:?mise checksum required}"
root="${7:?mise root required}"
case "$tool" in node | python | ruby) ;; *) exit 1 ;; esac
version_pattern='^[0-9]+\.[0-9]+\.[0-9]+$'
if [[ "$tool" = node ]]; then
	version_pattern='^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$'
fi
[[ "$version" =~ $version_pattern ]] || {
	echo "Runtime version must be an exact X.Y.Z version: $version" >&2
	exit 1
}
install -d -o root -g root -m 0755 "$root" "$root/bin" "$root/data" "$root/cache" "$root/config"
exec 9>"$root/install.lock"
flock 9
binary="$root/bin/mise"
temporary_binary=""
temporary_link=""
trap 'rm -f -- "$temporary_binary" "$temporary_link"' EXIT
if ! printf '%s  %s\n' "$mise_sha256" "$binary" | sha256sum --check --status - 2>/dev/null; then
	temporary_binary="$(mktemp "$root/bin/.mise.XXXXXX")"
	curl -fsSL --retry 3 -o "$temporary_binary" "$mise_url"
	printf '%s  %s\n' "$mise_sha256" "$temporary_binary" | sha256sum --check --status -
	install -o root -g root -m 0755 "$temporary_binary" "$binary"
fi
[[ "$("$binary" --version | awk '{print $1}')" = "$mise_version" ]]
cd /
env -i HOME=/root PATH=/usr/local/bin:/usr/bin:/bin \
	MISE_DATA_DIR="$root/data" MISE_INSTALLS_DIR="$root/data/installs" MISE_CACHE_DIR="$root/cache" \
	MISE_CONFIG_DIR="$root/config" MISE_CONFIG_FILE="$root/config/config.toml" \
	MISE_GLOBAL_CONFIG_FILE="$root/config/config.toml" MISE_SYSTEM_CONFIG_FILE="$root/config/config.toml" \
	MISE_ALL_COMPILE=false MISE_NODE_COMPILE=false MISE_PYTHON_COMPILE=false MISE_RUBY_COMPILE=false \
	MISE_REGISTRY_FLOATING=false MISE_AUTO_UPDATE=false MISE_NO_HOOKS=true MISE_SAFE=true \
	MISE_OVERRIDE_CONFIG_FILENAMES=.bonesdeploy-mise-disabled MISE_OVERRIDE_TOOL_VERSIONS_FILENAMES=none \
	MISE_SLSA=true MISE_GITHUB_ATTESTATIONS=true \
	"$binary" install "$tool@$version"
runtime_root="$root/data/installs/$tool/$version"
[[ -x "$runtime_root/bin/$tool" ]]
case "$tool" in
node) [[ "$("$runtime_root/bin/node" --version)" = "v$version" ]] ;;
python) [[ "$("$runtime_root/bin/python" --version)" = "Python $version" ]] ;;
ruby) [[ "$("$runtime_root/bin/ruby" -e 'print RUBY_VERSION')" = "$version" ]] ;;
esac
chown -R root:root "$runtime_root"
chmod -R go-w "$runtime_root"
install -d -o root -g root -m 0755 "$(dirname "$link_path")"
temporary_link="${link_path}.tmp.$$"
ln -s "$runtime_root" "$temporary_link"
mv -Tf "$temporary_link" "$link_path"

#!/usr/bin/env bash
set -Eeuo pipefail

packages=()
read -r -a declared <<<"${BONES_BUILD_APT_PACKAGES:-}"
for package in "${declared[@]}"; do
	[[ "$package" =~ ^[[:alnum:]][[:alnum:]+.-]*$ ]] || {
		echo "Invalid build package: $package" >&2
		exit 1
	}
	packages+=("$package")
done
[ "${#packages[@]}" -gt 0 ] || exit 0

apt-get update
DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "${packages[@]}"

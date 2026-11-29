#!/usr/bin/env bash

set -euo pipefail

if [[ $# -ne 1 ]]; then
	echo "Usage: ./scripts/update_version.sh <version>" >&2
	echo "Example: ./scripts/update_version.sh 1.2.0" >&2
	exit 2
fi

repository_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repository_root"

version="$1"

cargo set-version "$version" \
	--workspace \
	--exclude cleancode \
	--exclude e2e

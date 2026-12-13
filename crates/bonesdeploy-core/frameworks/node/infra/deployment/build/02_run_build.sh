#!/usr/bin/env bash

set -Eeuo pipefail

source /workspace/deployment/functions.sh

node_enable_toolchain

if [ -f pnpm-lock.yaml ]; then
	corepack pnpm install --store-dir "$PNPM_STORE_DIR" --frozen-lockfile
	corepack pnpm run build
elif [ -f yarn.lock ]; then
	corepack yarn install --frozen-lockfile
	corepack yarn run build
elif [ -f package-lock.json ]; then
	npm ci --include=optional
	npm run build
else
	echo "$LOG_PREFIX No Node lockfile found. Commit package-lock.json, pnpm-lock.yaml, or yarn.lock." >&2
	exit 1
fi

rm -rf deployment/build

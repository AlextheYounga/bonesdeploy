#!/usr/bin/env bash

set -Eeuo pipefail

source /workspace/deployment/functions.sh

node_enable_toolchain

if [ -f pnpm-lock.yaml ]; then
	corepack pnpm install --store-dir "$PNPM_STORE_DIR" --frozen-lockfile
	corepack pnpm run build
elif [ -f yarn.lock ]; then
	YARN_NODE_LINKER=node-modules corepack yarn install --frozen-lockfile
	YARN_NODE_LINKER=node-modules corepack yarn run build
elif [ -f package-lock.json ]; then
	npm ci --include=optional
	npm run build
else
	die "Commit package-lock.json, pnpm-lock.yaml, or yarn.lock to build Hono."
fi

if [ ! -f dist/index.js ]; then
	die "The Hono build must produce dist/index.js."
fi

rm -rf deployment/build

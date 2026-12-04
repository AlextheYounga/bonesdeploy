#!/usr/bin/env bash

set -Eeuo pipefail

source /workspace/deployment/functions.sh

skip_unless_rails_project() {
	if [ ! -f Gemfile ]; then
		log "Gemfile not found; skipping Rails build."
		exit 0
	fi
}

install_application_packages() {
	apt-get update
	DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
		build-essential \
		default-libmysqlclient-dev \
		git \
		libpq-dev \
		libyaml-dev \
		libsqlite3-dev \
		pkg-config
}

install_bundle_dependencies() {
	local bundler_version
	[ -f Gemfile.lock ] || die "Gemfile.lock is required to build a Rails artifact"
	bundler_version="$(awk '/^BUNDLED WITH$/ { getline; print $1; exit }' Gemfile.lock)"
	[[ "$bundler_version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "Gemfile.lock must declare an exact Bundler version"
	rm -rf .bundle
	"$RUBY_BIN" -S gem install bundler --version "$bundler_version" --install-dir .bundle --no-document
	mkdir -p .bundle/bin
	# Invoke the packaged Bundler with the selected Ruby, never a build-cache shebang.
	cat >.bundle/bin/bundle <<EOF
\$LOAD_PATH.unshift File.expand_path("../gems/bundler-$bundler_version/lib", __dir__)
load File.expand_path("../gems/bundler-$bundler_version/exe/bundle", __dir__)
EOF
	export BUNDLE_DEPLOYMENT="true"
	export BUNDLE_PATH="vendor/bundle"
	export BUNDLE_WITHOUT="development:test"
	log "Installing bundle dependencies..."
	"$RUBY_BIN" .bundle/bin/bundle install
}

precompile_assets() {
	log "Precompiling Rails assets..."
	SECRET_KEY_BASE_DUMMY=1 RAILS_ENV=production "$RUBY_BIN" .bundle/bin/bundle exec rails assets:precompile
}

main() {
	skip_unless_rails_project
	ruby_enable_toolchain
	"$RUBY_BIN" -rrbconfig -e 'puts [RUBY_VERSION, RUBY_PATCHLEVEL, RUBY_PLATFORM, RbConfig::CONFIG["ruby_version"]].join(" ")' >.bonesdeploy-ruby-runtime
	install_application_packages
	install_bundle_dependencies
	precompile_assets
	rm -rf node_modules tmp/cache deployment/build

	trap - ERR

	log "Rails build complete."
}

main "$@"

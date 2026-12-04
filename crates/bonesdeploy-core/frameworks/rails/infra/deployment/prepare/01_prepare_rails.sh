#!/usr/bin/env bash

set -Eeuo pipefail
validate_runtime() {
	local site_root expected actual
	site_root="$(cd ../.. && pwd -P)"
	SITE_RUBY="$site_root/runtimes/ruby/bin/ruby"
	[ -x "$SITE_RUBY" ] || die "Provisioned site Ruby not found: $SITE_RUBY"
	[ -f .bonesdeploy-ruby-runtime ] || die "Ruby runtime identity missing; rebuild the Rails artifact"
	expected="$(<.bonesdeploy-ruby-runtime)"
	actual="$("$SITE_RUBY" -rrbconfig -e 'puts [RUBY_VERSION, RUBY_PATCHLEVEL, RUBY_PLATFORM, RbConfig::CONFIG["ruby_version"]].join(" ")')"
	[ "$actual" = "$expected" ] || die "Artifact Ruby runtime $expected does not match provisioned runtime $actual"
	[ -f .bundle/bin/bundle ] || die "Packaged Bundler missing; rebuild the Rails artifact"
}

main() {
	if [ ! -f Gemfile ]; then
		log "Gemfile not found; skipping Rails prepare."
		exit 0
	fi

	validate_runtime
	export BUNDLE_DEPLOYMENT="true"
	export BUNDLE_DISABLE_VERSION_CHECK="true"
	export BUNDLE_PATH="vendor/bundle"
	export BUNDLE_WITHOUT="development:test"

	[ -d vendor/bundle ] || die "vendor/bundle not found; build the Rails artifact first"
	log "Checking packaged production bundle..."
	"$SITE_RUBY" .bundle/bin/bundle check

	if [ "${BONES_RAILS_SKIP_MIGRATIONS:-0}" = "1" ]; then
		log "Skipping migrations because BONES_RAILS_SKIP_MIGRATIONS=1."
		exit 0
	fi

	log "Running Rails migrations..."
	RAILS_ENV=production "$SITE_RUBY" .bundle/bin/bundle exec rails db:migrate

	trap - ERR

	log "Rails prepare complete."
}

main "$@"

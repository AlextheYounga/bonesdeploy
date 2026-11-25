#!/usr/bin/env bash
set -euo pipefail

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
source_dir="$script_dir/../docs/architecture"
output="$source_dir/../architecture.html"

if ! command -v d2 >/dev/null 2>&1; then
	echo 'D2 is required. Install it from https://d2lang.com/tour/install/' >&2
	exit 1
fi

# Publish only a complete page; a failed render leaves the previous page intact.
temporary=$(mktemp "$output.XXXXXX")
trap 'rm -f -- "$temporary"' EXIT

while IFS= read -r line || [[ -n "$line" ]]; do
	case "$line" in
	@@[a-z]*@@)
		diagram=${line#"@@"}
		diagram=${diagram%"@@"}
		d2 --layout=dagre --theme=0 --pad=24 --bundle=true \
			--no-xml-tag --omit-version --salt="$diagram" \
			"$source_dir/$diagram.d2" -
		printf '\n'
		;;
	*) printf '%s\n' "$line" ;;
	esac
done <"$source_dir/page.html" >"$temporary"

chmod 644 "$temporary"
mv -- "$temporary" "$output"
printf 'Generated %s\n' "$output"

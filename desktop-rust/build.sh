#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "${BASH_SOURCE[0]}")"

case "${1:-build}" in
    build|run) action="${1:-build}" ;;
    *)
        printf 'Usage: %s [build|run [app arguments...]]\n' "$0" >&2
        exit 2
        ;;
esac
if (( $# > 0 )); then shift; fi
if [[ "$action" == build && $# -gt 0 ]]; then
    printf 'The build command takes no additional arguments.\n' >&2
    exit 2
fi

cargo clean --release --locked --package metrolist-desktop
if [[ "$action" == run ]]; then
    exec cargo run --release --locked -- "$@"
fi
exec cargo build --release --locked

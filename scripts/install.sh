#!/usr/bin/env sh
set -eu

prefix=/usr/local

if [ "${1:-}" = "--user" ]; then
  prefix="${HOME}/.local"
elif [ "${1:-}" = "--prefix" ] && [ -n "${2:-}" ]; then
  prefix="$2"
fi

root="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"
cd "$root"
make PREFIX="$prefix" install
printf 'installed pacmangr and pacmangr-gui under %s\n' "$prefix"

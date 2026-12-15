#!/usr/bin/env bash
set -euo pipefail

project_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
cd "$project_root"

# Resolve every target and feature without compiling anything. Keep this ahead
# of infrastructure entrypoints, which may build their own manager first.
cargo metadata --locked --format-version 1 --all-features >/dev/null

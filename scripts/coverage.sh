#!/usr/bin/env bash
set -euo pipefail

project_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
"$project_root/scripts/check-locked-dependencies.sh"
exec "$project_root/.infra/bin/coverage.sh" "$@"

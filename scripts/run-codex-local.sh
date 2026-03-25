#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/.." && pwd)"

export CODEX_HOME="${repo_root}/.codex-home"

cd "${repo_root}/codex-rs"
exec cargo run -p codex-cli -- "$@"

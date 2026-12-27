#!/usr/bin/env bash
# A test that lacks what it needs must not count as passed (issue #727): mark it
# `#[ignore = "needs X"]` and let it fail when it is run without X. This finds tests that say
# they skip.
set -euo pipefail
cd "$(dirname "$0")/.."
if grep -rnEi 'eprintln!\(.*(skipp|not set)' crates/*/tests crates/*/src --include='*.rs'; then
  echo 'These pass without checking anything. Use #[ignore = "needs ..."] and expect().'
  exit 1
fi

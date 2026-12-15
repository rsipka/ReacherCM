#!/usr/bin/env bash
set -euo pipefail
npm install --no-save playwright@1.64.1
node_modules/.bin/playwright install --with-deps chromium --only-shell
failed=0
for suite in workspaces tab-colors search-suggest; do
  echo "::group::$suite"
  log="$RUNNER_TEMP/$suite.log"
  if ! timeout 150s node "scripts/$suite-live-test.mjs" 2>&1 | tee "$log" ||
     ! grep -Eq '^ +PASS ' "$log"; then
    echo "::error::$suite did not run successfully"
    failed=1
  fi
  echo "::endgroup::"
done
exit "$failed"

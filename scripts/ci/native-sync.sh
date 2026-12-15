#!/usr/bin/env bash
# Run on a hosted Linux runner after cargo test --lib. Use Cargo's artifact
# metadata so stale binaries in target/ cannot accidentally be selected.
set -euo pipefail

REACHER_NATIVE_SYNC_TEST_BIN=$(
  cd src-tauri
  cargo test --locked --lib --no-run --message-format=json |
    jq -ers '[.[] | select(.reason == "compiler-artifact" and .profile.test and
      .target.name == "reacher_cm_lib" and .executable != null) | .executable] |
      if length == 1 then .[0] else error("expected one desktop test executable") end'
)
export REACHER_NATIVE_SYNC_TEST_BIN
test -x "$REACHER_NATIVE_SYNC_TEST_BIN"

# Only loopback, a random host port and a fresh disposable database.
password=$(openssl rand -hex 24)
db=$(docker run -d --rm -p 127.0.0.1::5432 -e POSTGRES_PASSWORD="$password" postgres:18-trixie)
trap 'docker rm -f "$db" >/dev/null' EXIT
port=$(docker port "$db" 5432/tcp)
export REACHERSYNC_TEST_DATABASE_URL="postgres://postgres:$password@$port/postgres?sslmode=disable"
for _ in {1..60}; do
  if docker exec "$db" pg_isready -h 127.0.0.1 -U postgres >/dev/null; then break; fi
  sleep 1
done
docker exec "$db" pg_isready -h 127.0.0.1 -U postgres

cd .ci-sync
log="$RUNNER_TEMP/native-sync.log"
go test -count=1 -timeout 8m -v ./internal/portal \
  -run '^(TestThreeNativeClients|TestPersonalVaultHistoryAndRestore)$' | tee "$log"
# Go returns success for skipped tests and for a pattern matching no tests.
grep -Fq -- '--- PASS: TestThreeNativeClients (' "$log"
grep -Fq -- '--- PASS: TestPersonalVaultHistoryAndRestore/NativeClients (' "$log"

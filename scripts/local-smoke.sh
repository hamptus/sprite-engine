#!/usr/bin/env bash
# Local-mode smoke test: starts the Worker with `wrangler dev --local` in a clean environment (only PATH, HOME, and WRANGLER_SEND_METRICS=false, so no Cloudflare credentials), waits for /api/health, runs the scripted walk-cycle MCP session against it, and stops the server it started.
#
#   npm run smoke:local                    (builds the WASM first; uses port 8799, or the next free port above it)
#   SMOKE_PORT=8798 npm run smoke:local    (exactly this port; fails if it is taken)
#
# It reads its secrets from .dev.vars.example (passed with --env-file) and keeps its Durable Object and R2 state in a temporary directory, so it never reads or changes your .dev.vars or .wrangler/state. It stops only the process it started, by the PID and process group it recorded at launch.

set -euo pipefail

TOKEN="sk_dev_local_only_not_a_secret"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

cd "$ROOT"

if [ ! -f src/worker/pkg/sprite_engine_bg.wasm ]; then
  echo "local-smoke: the WASM build is missing. Run 'npm run build:wasm' (or use 'npm run smoke:local')." >&2
  exit 1
fi

port_in_use() {
  if command -v lsof >/dev/null 2>&1; then
    lsof -nP -iTCP:"$1" -sTCP:LISTEN >/dev/null 2>&1
  else
    (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null
  fi
}

if [ -n "${SMOKE_PORT:-}" ]; then
  PORT="$SMOKE_PORT"
  if port_in_use "$PORT"; then
    echo "local-smoke: port ${PORT} (from SMOKE_PORT) is already in use. Pick another port, or unset SMOKE_PORT to use the first free port from 8799 up." >&2
    if command -v lsof >/dev/null 2>&1; then lsof -nP -iTCP:"$PORT" -sTCP:LISTEN >&2 || true; fi
    exit 1
  fi
else
  PORT=""
  for candidate in $(seq 8799 8899); do
    if ! port_in_use "$candidate"; then
      PORT="$candidate"
      break
    fi
  done
  if [ -z "$PORT" ]; then
    echo "local-smoke: no free port between 8799 and 8899. Set SMOKE_PORT=<port>." >&2
    exit 1
  fi
fi
BASE="http://127.0.0.1:${PORT}"
echo "local-smoke: using port ${PORT}"

SERVER_PID=""
SERVER_PGID=""
OWN_PGID=""
WORK="$(mktemp -d "${TMPDIR:-/tmp}/sprite-smoke.XXXXXX")"
LOG="$WORK/wrangler.log"

# Called with the exit status for INT and TERM, and with none on EXIT (then the script's own status).
stop_server() {
  local status="${1:-$?}"
  trap - EXIT INT TERM
  if [ -n "$SERVER_PID" ]; then
    # Signal the group only when it is the one created for the server (its id is the server's PID and differs from this shell's group); otherwise signal just the recorded PID.
    local target="$SERVER_PID"
    if [ -z "$SERVER_PGID" ]; then SERVER_PGID="$(ps -o pgid= -p "$SERVER_PID" 2>/dev/null | tr -d ' ' || true)"; fi
    if [ -z "$OWN_PGID" ]; then OWN_PGID="$(ps -o pgid= -p $$ 2>/dev/null | tr -d ' ' || true)"; fi
    if [ -n "$SERVER_PGID" ] && [ "$SERVER_PGID" = "$SERVER_PID" ] && [ -n "$OWN_PGID" ] && [ "$SERVER_PGID" != "$OWN_PGID" ]; then
      target="-$SERVER_PGID"
    fi
    if kill -0 -- "$target" 2>/dev/null; then
      kill -TERM -- "$target" 2>/dev/null || true
      for _ in $(seq 1 50); do
        kill -0 -- "$target" 2>/dev/null || break
        sleep 0.2
      done
      kill -KILL -- "$target" 2>/dev/null || true
    fi
    wait "$SERVER_PID" 2>/dev/null || true
  fi
  if [ "$status" -ne 0 ] && [ -f "$LOG" ]; then
    echo "local-smoke: failed. Server log:" >&2
    cat "$LOG" >&2 || true
  fi
  rm -rf "$WORK"
  exit "$status"
}
trap stop_server EXIT
trap 'stop_server 130' INT
trap 'stop_server 143' TERM

cp .dev.vars.example "$WORK/dev.vars"

# Job control puts the background job in its own process group whose id is the job's PID, so the whole server tree (npx, wrangler, workerd) can be stopped together without touching this shell's group.
set -m
env -i PATH="$PATH" HOME="$HOME" WRANGLER_SEND_METRICS=false \
  npx wrangler dev --local --ip 127.0.0.1 --port "$PORT" \
  --env-file "$WORK/dev.vars" --persist-to "$WORK/state" \
  --show-interactive-dev-session=false </dev/null >"$LOG" 2>&1 &
SERVER_PID=$!
set +m
SERVER_PGID="$(ps -o pgid= -p "$SERVER_PID" | tr -d ' ')"
OWN_PGID="$(ps -o pgid= -p $$ | tr -d ' ')"

echo "local-smoke: started wrangler dev (PID ${SERVER_PID}, process group ${SERVER_PGID}) on ${BASE}"

ready=0
for _ in $(seq 1 120); do
  if ! kill -0 "$SERVER_PID" 2>/dev/null; then
    echo "local-smoke: wrangler dev exited before it was ready." >&2
    exit 1
  fi
  if curl -fsS -m 2 "${BASE}/api/health" >/dev/null 2>&1; then
    ready=1
    break
  fi
  sleep 0.5
done
if [ "$ready" -ne 1 ]; then
  echo "local-smoke: ${BASE}/api/health did not answer within 60 seconds." >&2
  exit 1
fi
echo "local-smoke: health check passed"

node scripts/walk-cycle.ts "$BASE" "$TOKEN"

echo "local-smoke: passed"

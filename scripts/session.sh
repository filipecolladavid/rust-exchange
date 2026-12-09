#!/usr/bin/env bash
# Runs a short trading session, "restarts" the exchange and runs a second one on the same logs.
#
# Usage: scripts/session.sh [log_dir]     (default: a fresh temporary directory)
set -euo pipefail

cd "$(dirname "$0")/.."
LOG_DIR="${1:-$(mktemp -d)/exchange}"

cargo build -q
BIN=target/debug/rust-exchange

echo "log dir: $LOG_DIR"
echo
echo "=== session 1: fresh start ==="
"$BIN" "$LOG_DIR" AAPL GOOG <<'EOF'
AAPL buy 1500 10 alice
AAPL buy 1495 5 bob
GOOG sell 2800 4 carol
AAPL sell 1500 4 dave
AAPL cancel 2 bob
AAPL cancel 99 bob
AAPL buy 1500 0 alice
UNKN buy 100 1 eve
this is not a command
EOF

echo
echo "=== session 2: after the restart, state comes back from the logs ==="
"$BIN" "$LOG_DIR" AAPL GOOG <<'EOF'
AAPL sell 1500 6 frank
GOOG buy 2800 4 grace
EOF

echo
echo "=== logs ==="
for log in "$LOG_DIR"/*.log; do
    echo "--- $(basename "$log")"
    cat "$log"
done

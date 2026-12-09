#!/usr/bin/env bash
# Sends random orders to the exchange forever and shows the public trades live.
# Stop it with Ctrl-C. Run it again with the same log dir and the exchange recovers where it stopped.
#
# Usage: scripts/random_trades.sh [log_dir]
#   RATE=0.05    seconds between two orders
#   COUNT=0      stop after this many orders (0 = forever)
set -euo pipefail

cd "$(dirname "$0")/.."
LOG_DIR="${1:-data}"
RATE="${RATE:-0.05}"
COUNT="${COUNT:-0}"
SYMBOLS=(AAPL GOOG MSFT)

cargo build -q

# Orders around a mid price per symbol, so that buys and sells cross often
random_orders() {
    local sent=0 symbol mid side price qty user
    while [ "$COUNT" -eq 0 ] || [ "$sent" -lt "$COUNT" ]; do
        symbol=${SYMBOLS[RANDOM % ${#SYMBOLS[@]}]}
        case $symbol in
            AAPL) mid=1500 ;;
            GOOG) mid=2800 ;;
            *) mid=4200 ;;
        esac
        if (( RANDOM % 2 )); then side=buy; else side=sell; fi
        price=$(( mid + RANDOM % 21 - 10 ))
        qty=$(( 1 + RANDOM % 20 ))
        user="user$(( RANDOM % 8 ))"

        echo "$symbol $side $price $qty $user"
        sent=$(( sent + 1 ))
        sleep "$RATE"
    done
}

echo "log dir: $LOG_DIR  (Ctrl-C to stop)" >&2
random_orders | target/debug/rust-exchange "$LOG_DIR" --live "${SYMBOLS[@]}"

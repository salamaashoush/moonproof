#!/bin/sh
# JSON-line witness backend for bboard.
# Same constant 32-byte secret key as scripts/e2e.js.
#
# Protocol (moonproof-witness-adapters v1):
#   handshake (one line on spawn, optional but recommended):
#     {"protocol":1,"witnesses":["<name>", ...]}
#   request: {"witness":"<name>","args":<json>,"private_state":<json>}
#   reply:   {"observed":<json>,"next_private_state":<json>}
#   error:   {"error":"<message>"}

SECRET_KEY='"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"'

# Handshake — declare which witnesses this script implements so
# moonproof can reject unknown ones before submitting a tx.
printf '{"protocol":1,"witnesses":["localSecretKey"]}\n'

while IFS= read -r line; do
  case "$line" in
    *'"witness":"localSecretKey"'*)
      printf '{"observed":%s,"next_private_state":{"secretKey":%s}}\n' \
        "$SECRET_KEY" "$SECRET_KEY"
      ;;
    *)
      printf '{"error":"unknown witness in request: %s"}\n' "$line"
      ;;
  esac
done

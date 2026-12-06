#!/usr/bin/env bash
# Signs in to Edge over IMAP with Himalaya, lists the INBOX and reads the
# first message, checking it against the expected subject and body.
#
# Usage: scripts/himalaya-read-inbox.sh <imap-host:port> <address> <subject> <body>
# The password is read from HAKU_SEED_MAIL_PASSWORD.
set -euo pipefail

server=$1 address=$2 subject=$3 body=$4
config=$(mktemp)
trap 'rm -f "$config"' EXIT
cat >"$config" <<TOML
[accounts.haku]
default = true
imap.server = "imaps://$server"
imap.sasl.plain.username = "$address"
imap.sasl.plain.password.command = ["printenv", "HAKU_SEED_MAIL_PASSWORD"]
TOML

listing=$(himalaya --config "$config" --json envelope list)
echo "$listing"
id=$(python3 -c '
import json, sys
listing = json.loads(sys.argv[1])
envelopes = listing["envelopes"] if isinstance(listing, dict) else listing
[envelope] = [e for e in envelopes if e["subject"] == sys.argv[2]]
print(envelope["id"])
' "$listing" "$subject")

message=$(himalaya --config "$config" message read "$id")
echo "$message"
grep -qF "$body" <<<"$message"

#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
set -eu
case "$1" in
exec)
    printf '{"method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"session_info_update","_meta":{"ai.cornball/ready":true}}}}\n' "$SESSION"
    exit 0 ;;
connect)
    test "$#" -eq 1
    printf '%s\n' "$HC_SESSION" >> "$HOME/connections" ;;
*) exit 2 ;;
esac
state=idle
pid=2
case "$MODE" in
    wrong-thread) SESSION=changed ;;
    wrong-pid) pid=3 ;;
    working|lost-stop) state=working ;;
esac
while IFS= read -r request; do
    printf '%s\n' "$request" >> "$HOME/requests"
    case "$request" in
        *'"method":"terminal.read"'*)
            if [ "$MODE" = early-eof ]; then exit 0; fi
            printf '{"jsonrpc":"2.0","id":1,"result":{"text":"%s · fixture"}}\n' "$SESSION" ;;
        *'"method":"terminal.get"'*)
            printf '{"jsonrpc":"2.0","id":2,"result":{"address":"worker/t2","state":"live","created_ms":42,"pid":%s,"foreground":{"pid":5,"name":"codex"},"status":{"app":"codex","state":"%s"}}}\n' "$pid" "$state" ;;
        *'"method":"terminal.interrupt"'*)
            if [ "$MODE" = lost-stop ]; then exit 0; fi
            printf '{"jsonrpc":"2.0","id":3,"result":{"outcome":"still_working"}}\n' ;;
        *'"method":"terminal.send"'*)
            case "$MODE" in
                eof) exit 0 ;;
                oversized) printf '{"jsonrpc":"2.0","id":3,"result":{"turn":1,"pad":"%2000000s"}}\n' ' ' ;;
                stale-id) printf '{"jsonrpc":"2.0","id":2,"result":{"turn":1}}\n' ;;
                truncated) printf '{"jsonrpc":"2.0","id":3,"result":{"turn":1}}'; exit 0 ;;
                blocked|mismatch)
                    kind=blocked
                    if [ "$MODE" = mismatch ]; then kind=status_mismatch; fi
                    printf '{"jsonrpc":"2.0","id":3,"error":{"data":{"kind":"%s"}}}\n' "$kind" ;;
                *) printf '{"jsonrpc":"2.0","id":3,"result":{"turn":1}}\n' ;;
            esac ;;
        *) exit 2 ;;
    esac
done

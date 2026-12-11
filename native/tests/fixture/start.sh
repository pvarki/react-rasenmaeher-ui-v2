#!/bin/sh
set -eu

cd "$(dirname "$0")/../.."
umask 077
out="$PWD/.cache/fixture"
mkdir -p "$out"
printf '{"auths":{}}\n' > "$out/auth.json"

tar -C tests/fixture -cf - Containerfile server.py entrypoint.sh |
    podman build --authfile "$out/auth.json" -t localhost/opendefence-enrollment-fixture -
podman run --rm -d --pull=never --authfile "$out/auth.json" \
    --name opendefence-enrollment-fixture --publish 127.0.0.1:18443:8443 \
    localhost/opendefence-enrollment-fixture
for attempt in 1 2 3 4 5; do
    if podman cp opendefence-enrollment-fixture:/tmp/opendefence-fixture/root.pem "$out/root.pem" 2>/dev/null \
        && curl -fsS --noproxy "*" --max-time 3 --cacert "$out/root.pem" https://join.127.0.0.1.sslip.io:18443/ca/public/root_ca.pem -o /dev/null; then
        printf '\n%s\n%s\n' 'TLS fixture: https://join.127.0.0.1.sslip.io:18443' "Simulator CA: $out/root.pem"
        exit 0
    fi
    sleep "$attempt"
done
printf '%s\n' 'The local TLS fixture did not start.' >&2
exit 1

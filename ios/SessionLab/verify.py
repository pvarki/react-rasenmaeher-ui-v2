"""Check the last two-app run. Use the extension clock for all overlap checks."""
import sys
from pathlib import Path


def check(ok, message):
    if not ok:
        raise SystemExit(message)


def events(suffix, marker):
    text = Path(sys.argv[1] + suffix).read_text()
    check(marker in text, "Missing " + marker)
    return text.rsplit(marker, 1)[1]


host = events("", " launch\n")
peer = events(".peer", " launch\n")
driver = events(".LabToken", " fixture attached\n")
for expected in ("private group status -34018", "control verified true",
                 "Peer: 0 accepted out of 80"):
    check(expected in peer, "Missing " + expected)
check(host.count("owner verified true") == 3, "Direct signature failed")
for expected in ("replay verified false", "expired verified false",
                 "verified mTLS request", "Page loaded"):
    check(expected in host, "Missing " + expected)

owner = outsider = start = None
denials = overlap = 0
direct, tls = [], []
for line in driver.splitlines():
    if line.endswith(" session"):
        continue
    timestamp, session, event = line.split(maxsplit=2)
    now = float(timestamp)
    if event == "control":
        outsider = session
    elif event == "denied peer":
        check(session == outsider, line)
        denials += 1
        if start is not None and 0 < now - start < 3:
            overlap += 1
    else:
        owner = owner or session
        check(owner == session and owner != outsider, line)
        if event == "bound":
            check(start is None, line)
            start, overlap = now, 0
        elif event == "denied owner":
            check(start is None or now - start >= 3, line)
            start = None
        else:
            check(event in ("consumed owner", "consumed other"), line)
            check(start is not None and 0 < now - start < 3 and overlap, line)
            (direct if event == "consumed owner" else tls).append(overlap)
            start = None
check(denials == 80 and len(direct) == 3 and len(tls) == host.count("TLS bound")
      and tls and start is None, "Incomplete race")
print(f"{denials} denied. Denials during direct grants {direct}, TLS grants {tls}")

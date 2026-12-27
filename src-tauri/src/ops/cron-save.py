"""Run on the SSH host. Only the current user's crontab is read or installed."""
import fcntl
import hashlib
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile


def read_table() -> bytes:
    result = subprocess.run(["crontab", "-l"], capture_output=True, check=False)
    if result.returncode == 1 and result.stderr.startswith(b"no crontab for "):
        return b""
    if result.returncode or result.stderr:
        sys.exit(3)
    return result.stdout


def main() -> None:
    os.environ["LC_ALL"] = "C"
    request = json.load(sys.stdin)
    root = Path.home() / ".opshub-cron"
    root.mkdir(mode=0o700, exist_ok=True)
    info = root.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
        sys.exit(3)
    descriptor = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    fcntl.flock(descriptor, fcntl.LOCK_EX)
    old = read_table()
    if hashlib.sha256(old).hexdigest() != request["revision"]:
        sys.exit(4)
    rows = old.split(b"\n")
    number = request["number"]
    line = request["line"].encode("utf-8")
    if number:
        if request["remove"]:
            del rows[number - 1]
        else:
            rows[number - 1] = line
        updated = b"\n".join(rows)
    else:
        updated = old + (b"\n" if old and not old.endswith(b"\n") else b"") + line + b"\n"
    if len(updated) > 65536 or updated == old:
        sys.exit(5)
    with tempfile.NamedTemporaryFile(dir=root, prefix="backup-", delete=False) as file:
        file.write(old)
        file.flush()
        os.fsync(file.fileno())
        backup = Path(file.name)
    if backup.read_bytes() != old or read_table() != old:
        sys.exit(4)
    result = subprocess.run(["crontab", "-"], input=updated, capture_output=True, check=False)
    if result.returncode or read_table() != updated:
        sys.exit(6)
    print(backup.name)


if __name__ == "__main__":
    main()

"""Isolate crontab input and backup tests from the OS scheduler."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def main() -> None:
    script = Path(__file__).resolve().parents[1] / "src-tauri/src/ops/cron-save.py"
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        program = root / "crontab"
        program.write_text(
            "#!/bin/sh\n"
            'case "$1" in\n'
            '  -l) /bin/cat "$HOME/table";;\n'
            '  -) /bin/cat > "$HOME/table";;\n'
            '  *) exit 1;;\n'
            "esac\n",
            encoding="utf-8",
        )
        program.chmod(0o700)
        env = dict(os.environ, HOME=tmp, PATH=tmp)
        table = root / "table"
        initial = b"# preserve\nMAILTO=fixture\n@daily echo old\n"
        table.write_bytes(initial)

        def update(number: int, line: str, original: bytes, code: int = 0) -> None:
            data = dict(
                number=number,
                line=line,
                remove=not line,
                revision=hashlib.sha256(original).hexdigest(),
            )
            result = subprocess.run(
                [sys.executable, "-I", str(script)],
                input=json.dumps(data).encode(),
                capture_output=True,
                env=env,
                check=False,
            )
            assert result.returncode == code, result.stderr
            if not code:
                name = result.stdout.decode().strip()
                backup = root / ".opshub-cron" / name
                assert backup.read_bytes() == original
                assert backup.stat().st_mode & 0o777 == 0o600

        update(3, "@daily echo new", initial)
        changed = initial.replace(b"old", b"new")
        assert table.read_bytes() == changed
        update(3, "", initial, 4)
        assert table.read_bytes() == changed
        update(0, "@hourly echo added", changed)
        assert table.read_bytes() == changed + b"@hourly echo added\n"
        update(4, "", table.read_bytes())
        assert table.read_bytes() == changed
        print("crontab fixture passed")


if __name__ == "__main__":
    main()

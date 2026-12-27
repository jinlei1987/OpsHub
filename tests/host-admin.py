"""只对临时目录测试权限，拒绝跳转和未知操作。"""

import hashlib
import base64
import io
import runpy
from types import SimpleNamespace
from unittest.mock import patch
import json
import stat
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any


def invoke(options: dict[str, Any]) -> subprocess.CompletedProcess[str]:
    script = Path(__file__).resolve().parents[1] / "src-tauri/src/ops/linux-admin.py"
    return subprocess.run(
        [sys.executable, "-I", str(script)],
        input=json.dumps(options),
        capture_output=True,
        timeout=5,
        text=True,
        check=False,
    )


with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    source = root / "fixture"
    source.write_text("example")
    (root / "alias").symlink_to(source)
    args = dict(op="chmod", path=str(root), names=["fixture", "alias"], value="600")
    result = invoke(args)
    assert result.returncode == 0
    assert json.loads(result.stdout) == ["fixture · 已完成", "alias · 失败"]
    assert stat.S_IMODE(source.stat().st_mode) == 0o600
    assert invoke(dict(args, names=["../fixture"])).returncode != 0
    assert invoke(dict(args, op="unrecognized")).returncode != 0
    assert invoke(dict(args, op="newGroup", value="-invalid")).returncode != 0
    assert invoke(dict(args, op="newUser", value="root")).returncode != 0

    hashes = json.loads(invoke(dict(args, op="hashFiles")).stdout)
    assert hashes == [
        "fixture · " + hashlib.sha256(b"example").hexdigest(),
        "alias · 失败",
    ]
    changes = dict(args, op="renameBatch", names=["fixture"], targets=["alias"])
    assert invoke(changes).returncode != 0
    assert source.is_file()
    if sys.platform.startswith("linux"):
        assert "DNS" in json.loads(invoke({"op": "systemInfo"}).stdout)
        out = invoke(dict(changes, targets=["updated"]))
        assert json.loads(out.stdout) == ["fixture · 已完成"]
        assert not source.exists() and (root / "updated").read_text() == "example"

    # 将账号目录强制指向临时目录，不读取或改动开发机的授权文件。
    functions = runpy.run_path(
        str(Path(__file__).resolve().parents[1] / "src-tauri/src/ops/linux-admin.py")
    )
    kind = b"ssh-ed25519"
    entry = (
        "ssh-ed25519 "
        + base64.b64encode(
            len(kind).to_bytes(4, "big")
            + kind
            + (32).to_bytes(4, "big")
            + bytes(range(32))
        ).decode()
    )
    with patch("pwd.getpwuid", return_value=SimpleNamespace(pw_dir=str(root))):
        keys = functions["keys"]
        keys("keyAdd", entry)
        [digest] = keys("keys", "")
        keys("keyRemove", digest)
        assert keys("keys", "") == []
        [backup] = (root / ".ssh").glob("authorized_keys.bak-*")
        assert backup.read_text().strip() == entry
    for op, tool in (
        ("newUser", "useradd"),
        ("newGroup", "groupadd"),
        ("join", "gpasswd"),
        ("leave", "gpasswd"),
    ):
        request = json.dumps(dict(op=op, value="fixture", group="sample"))
        with (
            patch("sys.stdin", io.StringIO(request)),
            patch("subprocess.check_output", return_value="") as call,
        ):
            functions["manage"]()
            assert call.call_args.args[0][0] == tool

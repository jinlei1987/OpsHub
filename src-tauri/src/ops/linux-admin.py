"""只接收标准输入中的结构化选项，不执行用户拼接的 shell。"""

import base64
import grp
import hashlib
import json
import os
import pwd
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import List


def run(*args: str) -> str:
    return subprocess.check_output(
        args, stderr=subprocess.DEVNULL, timeout=6, text=True
    )


def account(name: str) -> str:
    if not re.fullmatch(r"[a-z_][a-z0-9_-]{0,30}", name) or name == "root":
        raise ValueError()
    return name


def sample(label: str, *args: str, limit: int = 100) -> List[str]:
    try:
        return [label, *run(*args).splitlines()[:limit]]
    except (OSError, subprocess.SubprocessError):
        return [label + "不可用，请检查工具和权限"]


def report() -> List[str]:
    def cpu() -> List[int]:
        return list(
            map(int, Path("/proc/stat").read_text().splitlines()[0].split()[1:9])
        )

    before = cpu()
    time.sleep(0.6)
    delta = [a - b for a, b in zip(cpu(), before)]
    mem = {
        line.split(":")[0]: int(line.split()[1])
        for line in Path("/proc/meminfo").read_text().splitlines()
    }
    disk = shutil.disk_usage("/")
    values = {
        "CPU": 1 - sum(delta[3:5]) / max(1, sum(delta)),
        "内存": 1 - mem["MemAvailable"] / mem["MemTotal"],
        "根分区": disk.used / disk.total,
    }
    rows = [
        f"{name} {v:.1%} " + ("⚠ 超过 85%" if v > 0.85 else "")
        for name, v in values.items()
    ]
    # BusyBox 的 ps 不支持 procps 的排序参数，保留可用的列并明确标注。
    try:
        processes = run("ps", "-eo", "pid=,pcpu=,pmem=,comm=", "--sort=-pcpu")
        rows += ["PID   CPU%   MEM%   进程", *processes.splitlines()[:12]]
    except (OSError, subprocess.SubprocessError):
        rows += sample("进程", "ps", "-o", "pid,vsz,comm", limit=13)
    if shutil.which("ss"):
        rows += sample("监听端口", "ss", "-lntu")
    else:
        rows += sample("监听端口", "netstat", "-lntu")
    return rows


def keys(op: str, value: str) -> List[str]:
    folder = Path(pwd.getpwuid(os.getuid()).pw_dir) / ".ssh"
    path = folder / "authorized_keys"
    if (
        folder.is_symlink()
        or path.is_symlink()
        or (path.exists() and (not path.is_file() or path.stat().st_size > 1024 * 1024))
    ):
        raise ValueError()
    old = path.read_text() if path.exists() else ""
    lines = old.splitlines(keepends=True)

    def fingerprint(line: str) -> str:
        return hashlib.sha256(line.strip().encode()).hexdigest()

    if op == "keys":
        return [
            fingerprint(line)
            for line in lines
            if line.strip() and not line.startswith("#")
        ][:500]
    if op == "keyAdd":
        if not re.fullmatch(r"ssh-(ed25519|rsa) [A-Za-z0-9+/=]{32,4096}", value):
            raise ValueError()
        decoded = base64.b64decode(value.split()[1], validate=True)
        kind = value.split()[0].encode()
        if len(decoded) < 36 or not decoded.startswith(
            len(kind).to_bytes(4, "big") + kind
        ):
            raise ValueError()
        if value.split()[1] in old:
            raise ValueError()
        new = old + ("\n" if old and not old.endswith("\n") else "") + value + "\n"
    else:
        kept = [
            line
            for line in lines
            if not line.strip() or line.startswith("#") or fingerprint(line) != value
        ]
        if len(kept) != len(lines) - 1:
            raise ValueError()
        new = "".join(kept)
    folder.mkdir(mode=0o700, exist_ok=True)
    if folder.stat().st_uid != os.getuid() or folder.stat().st_mode & 0o022:
        raise ValueError()
    with tempfile.NamedTemporaryFile(dir=folder, mode="w", delete=False) as out:
        out.write(new)
    try:
        if (path.read_text() if path.exists() else "") != old:
            raise ValueError()
        if old:
            with tempfile.NamedTemporaryFile(
                dir=folder, mode="w", prefix="authorized_keys.bak-", delete=False
            ) as backup:
                backup.write(old)
        os.replace(out.name, path)
    finally:
        if os.path.exists(out.name):
            os.unlink(out.name)
    return ["已更新当前账号的公钥列表"]


def system_info() -> List[str]:
    uname = os.uname()
    release = Path("/etc/os-release")
    distro = (
        next(
            (
                line
                for line in release.read_text().splitlines()
                if line.startswith("PRETTY_NAME=")
            ),
            "",
        )
        if release.is_file()
        else ""
    )
    cpu = next(
        (
            line
            for line in Path("/proc/cpuinfo").read_text().splitlines()
            if line.startswith(("model name", "Hardware", "Processor"))
        ),
        uname.machine,
    )
    uptime = int(float(Path("/proc/uptime").read_text().split()[0]))
    rows = [
        distro,
        f"{uname.sysname} {uname.release} · {uname.machine}",
        cpu,
        f"{os.cpu_count()} 个逻辑核 · 已运行 {uptime // 86400} 天 {uptime % 86400 // 3600} 小时 {uptime % 3600 // 60} 分钟",
    ]
    rows += sample("网卡与地址", "ip", "-o", "addr", "show")
    rows += sample("路由", "ip", "route", "show")
    rows += ["DNS"]
    if Path("/etc/resolv.conf").is_file():
        rows += [
            line.split("#")[0]
            for line in Path("/etc/resolv.conf").read_text().splitlines()
            if line.startswith("nameserver ")
        ]
    return rows


def batch_files(o: dict) -> List[str]:
    import ctypes

    root = Path(o["path"])
    names = o["names"]
    if (
        not root.is_absolute()
        or root.resolve() != root
        or not 0 < len(names) <= 100
        or len(set(names)) != len(names)
    ):
        raise ValueError()
    rename = o["op"] == "renameBatch"
    targets = o.get("targets", []) if rename else []
    if rename and (len(targets) != len(names) or len(set(targets)) != len(names)):
        raise ValueError()
    for name in names + targets:
        if (
            not name
            or name in (".", "..")
            or "/" in name
            or len(name.encode()) > 255
            or not name.isprintable()
        ):
            raise ValueError()
    fd = os.open(root, os.O_DIRECTORY | os.O_NOFOLLOW | os.O_RDONLY)
    try:
        if rename:
            move = ctypes.CDLL(None, use_errno=True).renameat2
            for dest in targets:
                try:
                    os.stat(dest, dir_fd=fd, follow_symlinks=False)
                except FileNotFoundError:
                    continue
                raise ValueError()
        results = []
        for i, name in enumerate(names):
            try:
                src = os.stat(name, dir_fd=fd, follow_symlinks=False)
                if not stat.S_ISREG(src.st_mode):
                    raise ValueError()
                if rename:
                    # RENAME_NOREPLACE 防止预览后出现同名目标。
                    if move(fd, name.encode(), fd, targets[i].encode(), 1) != 0:
                        raise ValueError()
                    result = "已完成"
                else:
                    digest = hashlib.sha256()
                    with os.fdopen(
                        os.open(
                            name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=fd
                        ),
                        "rb",
                    ) as stream:
                        if not os.path.samestat(src, os.fstat(stream.fileno())):
                            raise ValueError()
                        for chunk in iter(lambda: stream.read(262144), b""):
                            digest.update(chunk)
                        end = os.fstat(stream.fileno())
                        if (
                            src.st_mtime_ns != end.st_mtime_ns
                            or src.st_size != end.st_size
                        ):
                            raise ValueError()
                    result = digest.hexdigest()
                results.append(name + " · " + result)
            except (OSError, ValueError):
                results.append(name + " · 失败")
        return results
    finally:
        os.close(fd)


def manage() -> List[str]:
    o = json.load(sys.stdin)
    op, value = o["op"], o.get("value", "")
    if op == "systemInfo":
        return system_info()
    if op in ("renameBatch", "hashFiles"):
        return batch_files(o)
    if op == "report":
        return report()
    if op == "accounts":
        return (
            [f"{u.pw_uid}  {u.pw_name}  GID {u.pw_gid}" for u in pwd.getpwall()[:300]]
            + ["用户组"]
            + [
                f"{g.gr_gid}  {g.gr_name}  {','.join(g.gr_mem)}"
                for g in grp.getgrall()[:300]
            ]
        )
    if op == "last":
        try:
            return run("last", "-n", "50").splitlines() or ["暂无登录记录"]
        except (OSError, subprocess.SubprocessError):
            return ["登录记录不可用，请检查 last 工具及 wtmp 权限"]
    if op in ("keys", "keyAdd", "keyRemove"):
        return keys(op, value)
    if op in ("chmod", "chown", "chgrp"):
        root = Path(o["path"])
        if (
            not root.is_absolute()
            or root.resolve() != root
            or not 0 < len(o["names"]) <= 100
        ):
            raise ValueError()
        results = []
        for name in o["names"]:
            if name in ("", ".", "..") or "/" in name:
                raise ValueError()
            try:
                fd = os.open(root / name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
                try:
                    mode = os.fstat(fd).st_mode
                    if not (stat.S_ISREG(mode) or stat.S_ISDIR(mode)):
                        raise ValueError()
                    if op == "chmod" and re.fullmatch("[0-7]{3}", value):
                        os.fchmod(fd, int(value, 8))
                    elif op == "chown":
                        os.fchown(fd, pwd.getpwnam(value).pw_uid, -1)
                    elif op == "chgrp":
                        os.fchown(fd, -1, grp.getgrnam(value).gr_gid)
                    else:
                        raise ValueError()
                finally:
                    os.close(fd)
                results.append(name + " · 已完成")
            except (ValueError, OSError, KeyError):
                results.append(name + " · 失败")
        return results
    if op == "newUser":
        run("useradd", "-m", "--", account(value))
    elif op == "newGroup":
        run("groupadd", "--", account(value))
    elif op in ("join", "leave"):
        run(
            "gpasswd",
            "-a" if op == "join" else "-d",
            account(value),
            account(o["group"]),
        )
    else:
        raise ValueError()
    return ["已完成，请刷新账号列表"]


if __name__ == "__main__":
    print(json.dumps(manage(), ensure_ascii=False))

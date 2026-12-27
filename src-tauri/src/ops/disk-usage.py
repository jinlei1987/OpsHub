"""通过受管 SSH 会话按需统计 Linux 目录，只读文件元数据。"""

import heapq
import json
import os
import re
import stat
import sys
import time
from typing import Any, Dict, List, Tuple

MAX_ENTRIES = 100000
MAX_DEPTH = 64
SECONDS = 12
TOP = 30
FLAGS = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC
Rank = List[Tuple[int, str, int]]


def mount_points() -> set:
    """同一设备的 bind mount 不能只按 st_dev 排除。"""
    with open("/proc/self/mountinfo", "rb") as source:
        return {
            os.fsdecode(re.sub(rb"\\([0-7]{3})", lambda m: bytes([int(m[1], 8)]),
                               line.split(b" ")[4]))
            for line in source
        }


def open_root(path: str) -> int:
    if not path.startswith("/") or ".." in path.split("/"):
        raise ValueError("root")
    fd = os.open("/", FLAGS)
    try:
        for part in path.split("/"):
            if part and part != ".":
                child = os.open(part, FLAGS, dir_fd=fd)
                os.close(fd)
                fd = child
        return fd
    except BaseException:
        os.close(fd)
        raise


def rank(rows: Rank, used: int, path: str, size: int) -> None:
    heapq.heappush(rows, (used, path, size))
    if len(rows) > TOP:
        heapq.heappop(rows)


class Scan:
    def __init__(self, device: int) -> None:
        self.device = device
        self.mounts = mount_points()
        self.deadline = time.monotonic() + SECONDS
        self.visited = self.errors = self.excluded = 0
        self.limited = False
        self.links = set()
        self.directories: Rank = []
        self.files: Rank = []

    def walk(self, fd: int, path: str, depth: int) -> int:
        total = os.fstat(fd).st_blocks * 512
        with os.scandir(fd) as entries:
            for entry in entries:
                if self.visited >= MAX_ENTRIES or time.monotonic() >= self.deadline:
                    self.limited = True
                    break
                self.visited += 1
                name = os.path.join(path, entry.name)
                try:
                    info = entry.stat(follow_symlinks=False)
                    if info.st_dev != self.device or name in self.mounts:
                        self.excluded += 1
                        continue
                    if not name.isprintable():
                        self.errors += 1
                        continue
                    if stat.S_ISDIR(info.st_mode):
                        if depth >= MAX_DEPTH:
                            self.errors += 1
                            continue
                        child = os.open(entry.name, FLAGS, dir_fd=fd)
                        try:
                            if not os.path.samestat(info, os.fstat(child)):
                                self.errors += 1
                                continue
                            used = self.walk(child, name, depth + 1)
                        finally:
                            os.close(child)
                        if depth == 0:
                            rank(self.directories, used, name, 0)
                    elif stat.S_ISREG(info.st_mode):
                        if info.st_nlink > 1:
                            if info.st_ino in self.links:
                                self.excluded += 1
                                continue
                            self.links.add(info.st_ino)
                        used = info.st_blocks * 512
                        rank(self.files, used, name, info.st_size)
                    else:
                        self.excluded += 1
                        continue
                    total += used
                except OSError:
                    self.errors += 1
        return total

    def report(self, used: int, fs: os.statvfs_result) -> Dict[str, Any]:
        result = dict(used=used, capacity=fs.f_blocks * fs.f_frsize,
                      available=fs.f_bavail * fs.f_frsize, visited=self.visited,
                      errors=self.errors, excluded=self.excluded, limited=self.limited,
                      omitted=0, directories=[], files=[])
        # SSH 采集通道最多接收 64 KiB，长路径按完整条目截断，避免误用残缺路径。
        budget = 60000
        for kind in ("directories", "files"):
            for count, path, size in sorted(getattr(self, kind), reverse=True):
                row = dict(path=path, used=count, size=size)
                cost = len(json.dumps(row)) + 2
                if cost > budget:
                    result["omitted"] += 1
                    continue
                budget -= cost
                result[kind].append(row)
        return result


def analyze(path: str) -> Dict[str, Any]:
    fd = open_root(path)
    try:
        scan = Scan(os.fstat(fd).st_dev)
        return scan.report(scan.walk(fd, os.path.normpath("/" + path.lstrip("/")), 0), os.fstatvfs(fd))
    finally:
        os.close(fd)


if __name__ == "__main__":
    try:
        print(json.dumps(analyze(sys.argv[1])))
    except (OSError, ValueError):
        sys.exit(2)

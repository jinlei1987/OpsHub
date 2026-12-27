"""在隔离的 Linux 容器中运行，仅读写临时测试目录。"""
import json
import os
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase, main
from importlib.util import module_from_spec, spec_from_file_location
from unittest.mock import patch

spec = spec_from_file_location("disk", sys.argv.pop(1))
disk = module_from_spec(spec)
spec.loader.exec_module(disk)


class DiskTests(TestCase):
    def test_usage(self) -> None:
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            child = root / "子目录 '示例'"
            child.mkdir()
            big = child / "large"
            big.write_bytes(b"x" * 32768)
            os.link(big, child / "copy")
            (root / "loop").symlink_to(root)
            with (root / "sparse").open("wb") as output:
                output.truncate(1 << 26)
            info = disk.analyze(tmp)
            self.assertEqual(info["excluded"], 2)
            self.assertEqual(info["errors"], 0)
            self.assertEqual(len(info["files"]), 2)
            self.assertEqual(info["files"][0]["used"], big.stat().st_blocks * 512)
            self.assertEqual(info["files"][1]["size"], 1 << 26)
            self.assertEqual(info["directories"][0]["path"], str(child))
            self.assertEqual(info["used"], sum(
                item.stat().st_blocks * 512 for item in (root, child, big, root / "sparse")
            ))
            with self.assertRaises(OSError):
                disk.analyze(str(root / "loop" / child.name))
            with patch.object(disk, "mount_points", return_value={str(child)}):
                self.assertEqual(disk.analyze(tmp)["directories"], [])

    def test_permission_depth_and_deadline(self) -> None:
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            blocked = root / "no access"
            blocked.mkdir()
            (blocked / "hidden").touch()
            (root / "ok").touch()
            blocked.chmod(0)
            try:
                report = disk.analyze(tmp)
                self.assertEqual(report["errors"], 1)
                self.assertEqual(len(report["files"]), 1)
            finally:
                blocked.chmod(0o700)
            with patch.object(disk, "MAX_DEPTH", 0):
                report = disk.analyze(tmp)
                self.assertEqual(report["errors"], 1)
                self.assertEqual(report["directories"], [])
            with patch.object(disk, "SECONDS", 0):
                self.assertTrue(disk.analyze(tmp)["limited"])
            with patch.object(disk, "mount_points", return_value={str(blocked)}):
                report = disk.analyze("/" + tmp)
                self.assertEqual(report["excluded"], 1)
            for invalid in ["relative", tmp + "/../", ""]:
                with self.assertRaises(ValueError):
                    disk.analyze(invalid)

    def test_limits(self) -> None:
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            for i in range(42):
                (root / str(i)).touch()
            self.assertEqual(len(disk.analyze(tmp)["files"]), 30)
            with patch.object(disk, "MAX_ENTRIES", 5):
                info = disk.analyze(tmp)
                self.assertEqual(info["visited"], 5)
                self.assertTrue(info["limited"])
            scan = disk.Scan(root.stat().st_dev)
            scan.files = [(1, "测" * 900 + str(i), 1) for i in range(30)]
            info = scan.report(0, os.statvfs(tmp))
            self.assertGreater(info["omitted"], 0)
            self.assertLess(len(json.dumps(info)), 65536)


if __name__ == "__main__":
    main()

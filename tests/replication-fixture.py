"""只在独立的临时 Compose 网络验证复制状态。复用本地镜像，数据目录均为 tmpfs。"""

import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import time
from typing import Any

# 两个临时实例并存时压低内存占用。SHOW REPLICA STATUS 不依赖 performance_schema。
MYSQL_OPTIONS = (
    "--innodb-buffer-pool-size=16M, --innodb-redo-log-capacity=8M, "
    "--max-connections=16, --table-open-cache=128, --performance-schema=OFF"
)
MYSQL = """
  dev-source: &server
    image: mysql:8.0
    environment:
      MYSQL_ROOT_PASSWORD: ${OPS_KEY}
    tmpfs: [/var/lib/mysql]
    ports: ["127.0.0.1::3306"]
    command: [--server-id=1, @OPTIONS@]
  dev-replica:
    <<: *server
    command: [--server-id=2, @OPTIONS@]
""".replace("@OPTIONS@", MYSQL_OPTIONS)
POSTGRES = """
  dev-source: &server
    image: postgres:16-alpine
    command: [postgres, -c, shared_buffers=16MB, -c, max_connections=20]
    tmpfs: [/var/lib/postgresql/data]
    environment:
      POSTGRES_PASSWORD: ${OPS_KEY}
      PGPASSWORD: ${OPS_KEY}
    ports: ["127.0.0.1::5432"]
  dev-replica:
    <<: *server
    entrypoint: [sh, -ec]
    command:
      - |
        chown postgres:postgres "$$PGDATA"
        chmod 700 "$$PGDATA"
        run_as=$$(command -v su-exec || command -v gosu)
        "$$run_as" postgres pg_basebackup -h dev-source -U postgres -D "$$PGDATA" -R -X stream
        exec "$$run_as" postgres postgres -D "$$PGDATA" -c shared_buffers=16MB -c max_connections=20
"""


def verify(kind: str) -> None:
    mysql = kind == "mysql"
    # MySQL 8 的复制用户口令上限为 32 个字符。
    password = secrets.token_hex(16)
    project = "dev-replication-" + secrets.token_hex(6)
    port = "3306" if mysql else "5432"
    Path("docker").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir="docker") as tmp:
        path = Path(tmp) / "compose.yaml"
        path.write_text("services:" + (MYSQL if mysql else POSTGRES))

        def compose(*args: str, data: str = "") -> str:
            return subprocess.run(
                ["docker", "compose", "-p", project, "-f", str(path), *args],
                input=data, env={**os.environ, "OPS_KEY": password},
                check=True, text=True, stdout=subprocess.PIPE, timeout=150,
            ).stdout.strip()

        def status(service: str) -> list[list[str]]:
            address = compose("port", service, port)
            assert address.startswith("127.0.0.1:")
            profile = dict(kind=kind, host="127.0.0.1", port=int(address.split(":")[-1]),
                           username="root" if mysql else "postgres",
                           database="mysql" if mysql else "postgres")
            for _ in range(60):
                request = dict(profile=profile, action="diagnostic", text="replication",
                               password=password)
                raw = subprocess.check_output(
                    ["runtime/bin/java", "-cp", f"lib/*:drivers/{kind}/*", "dev.datahub.jdbc.Bridge"],
                    cwd="src-tauri/resources", text=True, input=json.dumps(request), timeout=25,
                )
                assert password not in raw and "dev-source" not in raw
                result: dict[str, Any] = json.loads(raw)
                if result.get("rows"):
                    return result["rows"]
                time.sleep(1)
            raise RuntimeError(kind + " 复制读取超时")

        def sql(service: str, statement: str) -> str:
            return compose("exec", "-T", service, "sh", "-ec",
                           'MYSQL_PWD="$MYSQL_ROOT_PASSWORD" mysql -N -uroot', data=statement)

        try:
            compose("up", "-d", "--pull", "never", "dev-source")
            status("dev-source")
            if not mysql:
                compose("exec", "-T", "dev-source", "sh", "-ec",
                        """echo 'host replication postgres samenet scram-sha-256' >> "$PGDATA/pg_hba.conf"
                           psql -U postgres -c 'SELECT pg_reload_conf()'""")
            compose("up", "-d", "--pull", "never", "dev-replica")
            if mysql:
                status("dev-replica")
                sql("dev-source", f"CREATE USER 'fixture'@'%' IDENTIFIED BY '{password}';"
                    "GRANT REPLICATION SLAVE ON *.* TO 'fixture'@'%';")
                file, offset, *_ = sql("dev-source", "SHOW MASTER STATUS;").split()
                sql("dev-replica", "CHANGE REPLICATION SOURCE TO SOURCE_HOST='dev-source',"
                    f"SOURCE_USER='fixture',SOURCE_PASSWORD='{password}',GET_SOURCE_PUBLIC_KEY=1,"
                    f"SOURCE_LOG_FILE='{file}',SOURCE_LOG_POS={int(offset)}; START REPLICA;")
            for _ in range(10):
                row = status("dev-replica")[0]
                if (row[1:3] == ["Yes", "Yes"] if mysql else row[1] == "streaming"):
                    break
                time.sleep(1)
            else:
                raise RuntimeError(kind + " 未开始复制")
            if mysql:
                sql("dev-replica", "STOP REPLICA SQL_THREAD;")
                assert status("dev-replica")[0][2] == "No"
            else:
                assert status("dev-source")[0][1] == "streaming"
                compose("exec", "-T", "dev-replica", "psql", "-U", "postgres",
                        "-c", "SELECT pg_wal_replay_pause()")
                assert status("dev-replica")[0][2] == "暂停回放"
            print(kind, "replication and pause OK", flush=True)
        finally:
            compose("down", "--volumes")


if __name__ == "__main__":
    for engine in ("mysql", "postgres"):
        verify(engine)

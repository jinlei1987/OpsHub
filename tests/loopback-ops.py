# /// script
# requires-python = ">=3.12"
# dependencies = ["asyncssh==2.25.0", "bcrypt==5.1.0"]
# ///
"""两个回环 SSH 端点仅接受固定测试动作，共用一个本机引擎，独立临时卷。"""

import asyncio
import secrets
import subprocess
import tempfile
from contextlib import AsyncExitStack
from pathlib import Path
import asyncssh


async def main() -> None:
    tag = "dev-opshub-" + secrets.token_hex(10)
    image = "python:3.12-alpine"
    cli = ["docker", "--host=unix:///var/run/docker.sock"]
    run = ["run", "--rm", "--pull=never", "--network=none", "-i"]
    password = secrets.token_hex(24)

    class Fixture(asyncssh.SSHServer):
        def password_auth_supported(self) -> bool:
            return True

        def validate_password(self, user: str, submitted: str) -> bool:
            return user == "fixture" and secrets.compare_digest(submitted, password)

    with tempfile.TemporaryDirectory(dir="docker") as folder:
        path = Path(folder).resolve()
        (path / "Dockerfile").write_text(
            "FROM scratch\nARG MODE\nLABEL fixture=$MODE\n"
        )
        async with AsyncExitStack() as stack:

            async def connect(
                commands: dict[str, list[str]],
            ) -> asyncssh.SSHClientConnection:
                async def handle(p: asyncssh.SSHServerProcess) -> None:
                    if p.command not in commands:
                        p.exit(2)
                        return
                    proc = await asyncio.create_subprocess_exec(
                        *cli, *commands[p.command], stdin=-1, stdout=-1, stderr=-1
                    )
                    data, err = await proc.communicate(
                        await p.stdin.read() if p.command == "import" else b""
                    )
                    p.stdout.write(data)
                    p.stderr.write(err)
                    p.exit(proc.returncode)

                key = asyncssh.generate_private_key("ssh-ed25519")
                server = await stack.enter_async_context(
                    asyncssh.listen(
                        "127.0.0.1",
                        0,
                        server_factory=Fixture,
                        server_host_keys=[key],
                        process_factory=handle,
                        encoding=None,
                    )
                )
                return await stack.enter_async_context(
                    asyncssh.connect(
                        "127.0.0.1",
                        server.get_port(),
                        username="fixture",
                        password=password,
                        agent_path=None,
                        client_keys=[],
                        known_hosts=([key.convert_to_public()], [], []),
                        encoding=None,
                    )
                )

            try:
                for suffix in ["-a", "-b"]:
                    subprocess.run(
                        [*cli, "volume", "create", tag + suffix], check=True, stdout=-1
                    )
                a = await connect(
                    {
                        "build": [
                            "build",
                            "--progress=plain",
                            "--tag",
                            tag,
                            "--build-arg",
                            "MODE=isolated",
                            str(path),
                        ],
                        "export": [
                            *run,
                            "-v",
                            tag + "-a:/src",
                            image,
                            "sh",
                            "-ec",
                            "echo sample >/src/file; tar cf - -C /src .",
                        ],
                        "resume": [
                            "exec",
                            tag,
                            "python3",
                            "-c",
                            """import os,pty,time
os.environ["TERM"]="xterm"
pid,fd=pty.fork()
if not pid: os.execvp("tmux",["tmux","new-session","-A","-s","opshub_fixture"])
time.sleep(0.6)
os.write(fd,b"\\x02d")
assert os.waitpid(pid,0)[1]==0
os.execlp("tmux","tmux","display-message","-p","-t","opshub_fixture","#{pane_pid}")""",
                        ],
                    }
                )
                b = await connect(
                    {
                        "import": [
                            *run,
                            "-v",
                            tag + "-b:/dst",
                            image,
                            "sh",
                            "-ec",
                            "tar xf - -C /dst; cat /dst/file",
                        ]
                    }
                )
                await a.run("build", check=True, input=b"", timeout=45)
                assert (
                    subprocess.check_output(
                        [
                            *cli,
                            "image",
                            "inspect",
                            "--format",
                            '{{index .Config.Labels "fixture"}}',
                            tag,
                        ]
                    ).strip()
                    == b"isolated"
                )
                tar = (await a.run("export", check=True, input=b"", timeout=20)).stdout
                assert (
                    await b.run("import", input=tar, check=True, timeout=20)
                ).stdout == b"sample\n"
                print("SSH build and volume transfer passed", flush=True)
                subprocess.run(
                    [
                        *cli,
                        "run",
                        "-d",
                        "--rm",
                        "--pull=never",
                        "--name",
                        tag,
                        image,
                        "sleep",
                        "120",
                    ],
                    check=True,
                    stdout=-1,
                )
                subprocess.run(
                    [*cli, "exec", tag, "apk", "add", "--no-cache", "tmux"],
                    check=True,
                    timeout=40,
                    stdout=-1,
                )
                first = (
                    await a.run("resume", check=True, input=b"", timeout=8)
                ).stdout.strip()
                second = (
                    await a.run("resume", check=True, input=b"", timeout=8)
                ).stdout.strip()
                assert first.isdigit() and first == second
                print("SSH tmux resume passed")
            finally:
                for args in [
                    ["rm", "-f", tag],
                    ["image", "rm", tag],
                    ["volume", "rm", tag + "-a", tag + "-b"],
                ]:
                    subprocess.run([*cli, *args], stdout=-1, stderr=-1)


if __name__ == "__main__":
    asyncio.run(main())

#!/usr/bin/env python3
"""Private Docker CLI adapter for the disposable fixtures in test-all.sh only."""
import os
import re
import socket
import subprocess
import sys
from pathlib import Path

docker = os.environ["RH_DOCKER"]
work = Path(os.environ["RH_SCRATCH"])
args = sys.argv[1:]


def run_fixture():
    # Map the older fixtures' short image names to the same locks used by Compose.
    # A clean CI runner can pull by digest without creating/replacing a local tag.
    root = Path(__file__).resolve().parents[1]
    config = (root / "compose.yaml").read_text() + (root / "deploy/demo.yaml").read_text()
    for tag, digest in re.findall(r"image: ([^\s@]+)@(sha256:[0-9a-f]{64})", config):
        if tag in args:
            args[args.index(tag)] = f"{tag}@{digest}"
            if "--pull=never" in args:
                args.remove("--pull=never")
    # Keep each run's anonymous PostgreSQL, Redis and other dependencies off docker0.
    flags = ["--label", "reviewhub.test=" + os.environ["RH_NETWORK"]]
    if sys.platform == "linux" and any(arg.startswith("gitea/gitea:") for arg in args):
        # Native Linux host-gateway cannot reach loopback. Only rootless Gitea uses
        # the runner's network. No global DNS edit, SSH, public bind or fixed port.
        pos = args.index("-p")
        if args[pos + 1] != "127.0.0.1::3000":
            raise SystemExit("Unexpected Gitea port mapping")
        del args[pos:pos+2]
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            port = str(listener.getsockname()[1])
        address = f"http://127.0.0.1:{port}/"
        flags.extend(["--network=host", "--add-host=host.docker.internal:127.0.0.1",
                      "-e", "GITEA__server__HTTP_ADDR=127.0.0.1",
                      "-e", "GITEA__server__HTTP_PORT=" + port,
                      "-e", "GITEA__server__ROOT_URL=" + address,
                      "-e", "GITEA__server__LOCAL_ROOT_URL=" + address,
                      "-e", "GITEA__server__DISABLE_SSH=true",
                      "-e", "GITEA__server__OFFLINE_MODE=true",
                      "-e", "GITEA__actions__ENABLED=false"])
        cid = subprocess.check_output([docker, "run", *flags, *args[1:]], text=True).strip()
        (work / cid).write_text(port)
        print(cid)
        sys.exit(0)
    args[1:1] = [*flags, "--network", os.environ["RH_NETWORK"]]


if args[:1] == ["run"]:
    run_fixture()
elif args[:1] == ["port"] and args[2:] == ["3000"] and (work / args[1]).is_file():
    # The fixture asks for the host endpoint after starting a detached container.
    print("127.0.0.1:" + (work / args[1]).read_text())
    sys.exit(0)
elif args[:2] == ["exec", "-i"] and args[3:] == ["sh", "-eu"] and (work / args[2]).is_file():
    # live.rs clones from localhost:3000 inside Gitea. Scope this URL mapping
    # to its one git subprocess tree. Never change host or container gitconfig.
    port = (work / args[2]).read_text()
    args[1:1] = ["-e", "GIT_CONFIG_COUNT=1",
                 "-e", f"GIT_CONFIG_KEY_0=url.http://127.0.0.1:{port}/.insteadOf",
                 "-e", "GIT_CONFIG_VALUE_0=http://127.0.0.1:3000/"]
os.execv(docker, [docker, *args])

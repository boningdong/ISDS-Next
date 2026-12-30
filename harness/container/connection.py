"""Host owner of one disposable container. Use immutable IDs, never name-based cleanup."""

import json
import os
import re
import select
import subprocess
import time
from ..controller import Rejected
from .build import OWNER_KEY, owner as configured_owner, owner_label, run, verified
from .preflight import ready, require


def inspect_policy(info, image, owner):
    config, host = info["Config"], info["HostConfig"]
    require(
        info["Image"] == image
        and config["Labels"]["isds.run"] == owner
        and config["Labels"].get(OWNER_KEY) == configured_owner()
        and config["User"] == "10001:10001"
        and not info["Mounts"]
        and host["NetworkMode"] == "none"
        and not host["Privileged"]
        and not any(
            host.get(k)
            for k in (
                "PortBindings",
                "Devices",
                "DeviceRequests",
                "DeviceCgroupRules",
                "CapAdd",
                "Binds",
                "PidMode",
            )
        )
        and host["IpcMode"] == "private"
        and host["CapDrop"] == ["ALL"]
        and host["SecurityOpt"] in (["no-new-privileges"], ["no-new-privileges=true"]),
        "Unsafe Docker configuration",
    )


class Connection:
    def __init__(self, evidence, recovery):
        self.evidence = evidence
        self.recovery = recovery
        self.cid = self.pipe = None
        self.buffer = bytearray()

    def read(self, seconds):
        end = time.monotonic() + seconds
        while b"\n" not in self.buffer:
            if not select.select(
                [self.pipe.stdout], [], [], max(0, end - time.monotonic())
            )[0]:
                raise TimeoutError("Controller timed out")
            data = os.read(self.pipe.stdout.fileno(), 65536)
            require(
                data and len(self.buffer) + len(data) <= 16 << 20,
                "Lost or oversized response",
            )
            self.buffer.extend(data)
        line, _, self.buffer = self.buffer.partition(b"\n")
        return json.loads(line)

    def open(self, probe_only=False):
        build = verified()
        self.evidence.report("build", build)
        image, owner = build["image"], self.evidence.run
        cid = (
            run(
                "docker",
                "create",
                "--pull=never",
                "-i",
                "--init",
                "--network=none",
                "--ipc=private",
                "--shm-size=512m",
                "--cap-drop=ALL",
                "--security-opt=no-new-privileges",
                "--label",
                "isds.run=" + owner,
                *owner_label(),
                "--name",
                "isds-test-" + owner,
                image,
            )
            .decode()
            .strip()
        )
        require(re.fullmatch("[a-f0-9]{64}", cid), "Invalid container ID")
        self.cid = cid
        info = self.inspect()
        inspect_policy(info, image, owner)
        self.evidence.report(
            "container",
            {
                "id": cid,
                "image": image,
                "owner": owner,
                "security": info["HostConfig"]["SecurityOpt"],
            },
        )
        self.pipe = subprocess.Popen(
            ["docker", "start", "-ai", cid],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            bufsize=0,
        )
        report = self.read(45)
        self.evidence.report("preflight", report)
        if not ready(report["checks"]):
            raise RuntimeError("Prerequisites failed: " + str(report["checks"]))
        if not probe_only:
            self.pipe.stdin.write(b"recovery\n" if self.recovery else b"normal\n")

    def inspect(self):
        info = json.loads(
            run("docker", "inspect", "--type", "container", self.cid, timeout=4)
        )[0]
        require(
            info["Id"] == self.cid
            and info["Config"]["Labels"].get("isds.run") == self.evidence.run,
            "Lost Docker ownership",
        )
        return info

    def call(self, name, args):
        self.pipe.stdin.write(json.dumps([name, args]).encode() + b"\n")
        result = self.read({"start": 15, "stop": 15}.get(name, 10))
        if "rejected" in result:
            raise Rejected(result["rejected"])
        if "failure" in result:
            raise RuntimeError(result["failure"])
        return result

    def close(self):
        if self.cid is None:
            return
        try:
            if self.pipe:
                self.pipe.stdin.close()
                require(self.pipe.wait(timeout=15) == 0, "Unclean controller exit")
        finally:
            info = self.inspect()
            forced = info["State"]["Running"]
            run("docker", "rm", *(["-f"] if forced else []), self.cid, timeout=6)
            self.evidence.report(
                "cleanup",
                dict(container=self.cid, forced=forced, exit=info["State"]["ExitCode"]),
            )
            self.cid = None
            require(not forced, "Forced disposable container cleanup")

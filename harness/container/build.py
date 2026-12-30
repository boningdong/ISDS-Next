"""Only reviewed Git blobs enter the build context, never working directory files."""

import io
import json
import os
import re
import subprocess
import tarfile
from ..evidence import ROOT, Evidence, digest, output
from .preflight import defaults

SOURCE = re.compile(
    r"Cargo\.(toml|lock)|"
    r"(acquisition|analysis|cli|device|instrument|recording|session|gui/src-tauri)/(Cargo\.toml|[\w/-]+\.rs)|"
    r"gui/(src/[\w./-]+\.(tsx?|css)|src-tauri/(icons/((32x32|128x128(@2x)?)\.png|icon\.(png|ico|icns))|tauri\.conf\.json|tests/window\.js|src/observe\.js)|"
    r"package(-lock)?\.json|tsconfig\.json|index\.html|vite\.config\.ts|public/((Figtree|IBMPlexMono-Medium)\.ttf|(IBMPlexMono-)?OFL\.txt))|"
    r"harness/([\w/-]+\.(py|sh|mjs)|container/Dockerfile)"
)


def allowed(name, mode):
    return (
        mode in ("100644", "100755")
        and SOURCE.fullmatch(name) is not None
        and not any(
            p.startswith(".") or p in ("target", "node_modules", "dist")
            for p in name.split("/")
        )
    )


def run(*args, data=None, timeout=60):
    result = subprocess.run(
        args, input=data, capture_output=True, cwd=ROOT, timeout=timeout
    )
    if result.returncode:
        raise RuntimeError(
            f"{args[0]} {args[1]} failed: "
            + result.stderr.decode(errors="replace")[-1500:]
        )
    return result.stdout


def snapshot():
    if run("git", "status", "--porcelain"):
        raise RuntimeError("Commit the checkout before building or running")
    head = run("git", "rev-parse", "HEAD").decode().strip()
    tree = run("git", "rev-parse", head + "^{tree}").decode().strip()
    files = {}
    for line in run("git", "ls-tree", "-rz", head).split(b"\0")[:-1]:
        meta, name = line.decode().split("\t", 1)
        mode, kind, oid = meta.split()
        if kind != "blob" or mode not in ("100644", "100755"):
            raise ValueError("Unsupported Git entry")
        if allowed(name, mode):
            files[name] = oid
    blobs = io.BytesIO(
        run(
            "git",
            "cat-file",
            "--batch",
            data="".join(oid + "\n" for oid in files.values()).encode(),
        )
    )
    buf = io.BytesIO()
    hashes = {}
    with tarfile.open(fileobj=buf, mode="w") as archive:
        for name, oid in files.items():
            actual, kind, size = blobs.readline().decode().split()
            if (actual, kind) != (oid, "blob"):
                raise ValueError("Unexpected blob")
            content = blobs.read(int(size))
            if blobs.read(1) != b"\n":
                raise ValueError("Truncated blob")
            hashes[name] = digest(content)
            item = tarfile.TarInfo(name)
            item.size = len(content)
            archive.addfile(item, io.BytesIO(content))
    context = buf.getvalue()
    return context, dict(head=head, tree=tree, archive=digest(context), files=hashes)


OWNER_KEY = "agent-workflow.owner"


def owner():
    value = os.getenv("ISDS_HARNESS_OWNER")
    if value is not None and not re.fullmatch(r"[a-z][a-z0-9-]{0,62}", value):
        raise ValueError("Invalid ISDS_HARNESS_OWNER")
    return value


def owner_label():
    value = owner()
    return ["--label", f"{OWNER_KEY}={value}"] if value else []


def trusted_config(config):
    return (
        config.get("User") == "10001:10001"
        and config.get("Entrypoint") == ["sh", "harness/container/session.sh"]
        and config.get("WorkingDir") == "/opt"
        and not config.get("Cmd")
        and not config.get("Volumes")
        and not config.get("ExposedPorts")
        and defaults(item.split("=", 1)[0] for item in config["Env"])
    )


def image_record(image, source):
    if not re.fullmatch(r"sha256:[0-9a-f]{64}", image):
        raise ValueError("Invalid image ID")
    info = json.loads(run("docker", "image", "inspect", image))[0]
    config = info["Config"]
    if (
        info["Id"] != image
        or info["Os"] != "linux"
        or info["Architecture"] not in ("arm64", "amd64")
        or not trusted_config(config)
        or config["Labels"].get(OWNER_KEY) != owner()
        or config["Labels"].get("isds.snapshot") != source["archive"]
        or config["Labels"].get("isds.commit") != source["head"]
    ):
        raise RuntimeError("Incompatible image or source")
    return dict(
        source=source,
        image=image,
        architecture=info["Architecture"],
        created=info["Created"],
        owner=owner(),
        build=config["Labels"]["isds.build"],
    )


def read_record(record):
    if not record.is_file() or record.is_symlink() or record.stat().st_nlink != 1:
        raise RuntimeError("Missing trusted build record; check for a shared image")
    return json.loads(record.read_bytes())


def verified():
    saved = read_record(output() / "current.json")
    _, source = snapshot()
    if saved.get("source") != source or image_record(saved["image"], source) != saved:
        raise RuntimeError("Stale build; check for a matching image before rebuilding")
    return saved


def build():
    current = output() / "current.json"
    if current.is_symlink() or (current.exists() and current.stat().st_nlink != 1):
        raise ValueError("Unsafe build pointer")
    context, source = snapshot()
    if current.exists() and read_record(current).get("source") == source:
        print("Reusing", verified()["image"])
        return
    evidence = Evidence("build")
    iid = evidence.path / "image"
    print("Building", evidence.run, source["archive"], flush=True)
    subprocess.run(
        [
            "docker",
            "build",
            "--iidfile",
            str(iid),
            "--label",
            "isds.snapshot=" + source["archive"],
            "--label",
            "isds.commit=" + source["head"],
            "--label",
            "isds.build=" + evidence.run,
            *owner_label(),
            "-f",
            "harness/container/Dockerfile",
            "-",
        ],
        input=context,
        check=True,
    )
    record = image_record(iid.read_text().strip(), source)
    evidence.report("build", record)
    evidence.finish("built")
    # Publish a separate inode; retained evidence remains immutable.
    staging = evidence.path / "current"
    staging.write_bytes((evidence.path / "build.json").read_bytes())
    os.replace(staging, current)
    print(record["image"])

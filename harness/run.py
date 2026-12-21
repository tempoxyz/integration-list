"""Run one lane on a fresh GitHub-hosted runner."""

import os
import subprocess
import sys
import tempfile
from pathlib import Path

from manifest import parse, require, string


def run(manifest, check, bundle, checkout=""):
    entry = parse(manifest.read_bytes(), manifest.parent.name)
    require(check in ("forge", "script"), "invalid lane")
    spec = entry[check]
    string(bundle, r"ghcr\.io/tempoxyz/tempo-integration@sha256:[0-9a-f]{64}", "bundle")
    subprocess.run([
        "cosign", "verify", "--certificate-identity",
        "https://github.com/tempoxyz/tempo/.github/workflows/integration-bundle.yml@refs/heads/main",
        "--certificate-oidc-issuer", "https://token.actions.githubusercontent.com", bundle,
    ], check=True, timeout=120)
    subprocess.run(["docker", "pull", bundle], check=True, timeout=300)
    fork = subprocess.check_output([
        "docker", "inspect", "-f", '{{index .Config.Labels "xyz.tempo.hardfork"}}', bundle
    ], text=True).strip()
    string(fork, r"T[0-9]+", "hardfork")
    print(f"{entry['name']} {check} {fork} {bundle}", flush=True)

    # No host checkout, Docker socket, Actions environment or token enters the container.
    with tempfile.TemporaryDirectory() as output:
        os.chmod(output, 0o777)
        if checkout:
            head = subprocess.check_output(["git", "-C", checkout, "rev-parse", "HEAD"], text=True)
            require(head.strip() == spec["rev"], "private checkout does not match pin")
            subprocess.run(["git", "-C", checkout, "archive", "--format=tar",
                            "-o", f"{output}/source.tar", spec["rev"]], check=True, timeout=120)
        args = [
            "docker", "run", "--rm", "--cap-drop=ALL", "--security-opt=no-new-privileges",
            "--pids-limit=1024", "--memory=10g", "-v", f"{output}:/results",
            "-v", f"{Path(__file__).with_name('lane.sh').resolve()}:/lane.sh:ro",
            bundle, "bash", "/lane.sh", check, fork, spec["repo"], spec["rev"],
            spec.get("profile", "default"), str(spec.get("gas", False)), spec.get("command", ""),
        ]
        # Prevent workflow commands in test logs from reaching the Actions runner.
        with subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as proc:
            for line in proc.stdout:
                print("| " + line.decode(errors="replace").replace("\r", ""), end="", flush=True)
            require(proc.wait() == 0, "protocol lane failed")
        if spec.get("gas"):
            snapshot = Path(output, "snapshot")
            require(not snapshot.is_symlink() and snapshot.is_file()
                    and 0 < snapshot.stat().st_size <= 8_000_000, "invalid gas snapshot")
            Path("gas.txt").write_bytes(snapshot.read_bytes())


if __name__ == "__main__":
    run(Path(sys.argv[1]), sys.argv[2], sys.argv[3], os.getenv("SOURCE_CHECKOUT"))

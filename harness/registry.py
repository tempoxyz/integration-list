"""Generate the matrix locally. Validate fork PRs using the base revision's code."""

import json
import os
import subprocess
from pathlib import Path

from manifest import LIMIT, parse, require


def registry(root):
    require(not (root / "protocols").is_symlink(), "symlink in registry")
    entries = {}
    for folder in sorted((root / "protocols").iterdir()):
        path = folder / "manifest.toml"
        require(not folder.is_symlink() and not path.is_symlink(), "symlink in registry")
        require(path.is_file() and path.stat().st_size <= 16384, "invalid manifest file")
        entries[folder.name] = parse(path.read_bytes(), folder.name)
    require(0 < len(entries) <= LIMIT, "invalid registry size")
    return entries


def check_pr(entries, old, paths, author):
    # The base CODEOWNERS file lists individual contributors allowed to update each entry.
    lines = Path("CODEOWNERS").read_text().splitlines()
    maintainers = next(line.split()[1:] for line in lines if line.startswith("* "))
    if author in maintainers:
        return
    require(len(paths) > 0, "empty PR")
    name = paths[0].split("/")[1] if paths[0].startswith("protocols/") else ""
    require(name in entries and set(paths) <= {
        f"protocols/{name}/manifest.toml", f"protocols/{name}/README.md"
    }, "outside PRs may update only one protocol")
    require(entries[name]["tier"] == old.get(name, {}).get("tier", "advisory"), "Tempo owns tier")
    if name in old:
        allowed = [line.split()[1:] for line in lines if line.startswith(f"/protocols/{name}/ ")]
        require(allowed and author in allowed[-1], "author does not own this entry")


if __name__ == "__main__":
    entries = registry(Path("."))
    if os.getenv("PR_AUTHOR"):
        changed = subprocess.check_output(["git", "diff", "--no-renames", "--name-only",
                                           "-z", "HEAD", "FETCH_HEAD"]).decode().split("\0")[:-1]
        check_pr(registry(Path("proposed")), entries, changed, "@" + os.environ["PR_AUTHOR"])
    else:
        lanes = [{"protocol": name, "check": check, "lane": lane}
                 for name, entry in entries.items() for check in ("forge", "script")
                 if check in entry for lane in ("baseline", "candidate")]
        gas = [name for name, entry in entries.items() if entry.get("forge", {}).get("gas")]
        print("lanes=" + json.dumps(lanes))
        print("gas=" + json.dumps(gas))

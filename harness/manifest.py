"""Protocol registry format. Keep the trusted copy in workflows in sync."""

import re
import tomllib

NAME = r"[a-z][a-z0-9-]{0,38}"
SHA = r"[0-9a-f]{40}"
REPO = r"https://github\.com/[a-zA-Z0-9][a-zA-Z0-9-]{0,38}/[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,99}"
CHECKS = {"shadow", "forge", "script"}
LIMIT = 48


def require(condition, message):
    if not condition:
        raise ValueError(message)


def string(value, pattern, field):
    require(isinstance(value, str) and re.fullmatch(pattern, value), f"invalid {field}")


def parse(data, name):
    require(len(data) <= 16384, "manifest exceeds 16 KiB")
    entry = tomllib.loads(data.decode("utf-8"))
    string(name, NAME, "protocol directory")
    require(entry.get("name") == name, "name must match directory")
    require(entry.get("tier") in ("advisory", "blocking"), "invalid tier")
    require(entry.keys() <= CHECKS | {"name", "tier", "owners", "contact"}, "unknown key")
    require(entry.keys() & CHECKS, "no checks")
    owners = entry.get("owners")
    require(isinstance(owners, list) and 1 <= len(owners) <= 8, "invalid owners")
    for owner in owners:
        string(owner, r"@[a-zA-Z0-9-]{1,39}(/[a-zA-Z0-9_-]{1,64})?", "owner")
    if "contact" in entry:
        string(entry["contact"], r"slack:#[a-z0-9_-]{1,80}", "contact")
    for check in entry.keys() & CHECKS:
        spec = entry[check]
        require(isinstance(spec, dict), f"invalid {check}")
        if check == "shadow":
            require(spec.keys() == {"chain", "contracts"}, "invalid shadow fields")
            require(spec["chain"] in ("mainnet", "moderato"), "invalid chain")
            addresses = spec["contracts"]
            require(isinstance(addresses, list) and 1 <= len(addresses) <= 64, "invalid contracts")
            for address in addresses:
                string(address, r"0x[0-9a-fA-F]{40}", "address")
            spec["contracts"] = [a.lower() for a in addresses]
            require(len(set(spec["contracts"])) == len(addresses), "duplicate contract")
            continue
        string(spec.get("repo"), REPO, "repo")
        string(spec.get("rev"), SHA, "rev")
        if check == "forge":
            require(spec.keys() <= {"repo", "rev", "profile", "gas"}, "unknown forge key")
            string(spec.setdefault("profile", "default"), r"[A-Za-z0-9_-]{1,64}", "profile")
            require(type(spec.setdefault("gas", False)) is bool, "invalid gas flag")
        else:
            require(spec.keys() == {"repo", "rev", "command"}, "invalid script fields")
            string(spec["command"], r"[ -~]{1,1024}", "command")
            require(spec["command"].strip(), "empty command")
    return entry

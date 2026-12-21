"""Protocol registry format. Keep the trusted copy in workflows in sync."""

import re
import tomllib

NAME = r"[a-z][a-z0-9-]{0,38}"
SHA = r"[0-9a-f]{40}"
REPO = r"https://github\.com/[a-zA-Z0-9][a-zA-Z0-9-]{0,38}/[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,99}"
CHECKS = {"shadow", "forge", "script"}
CHAINS = ("mainnet", "moderato")
LIMIT = 256
ADDRESS = r"0x[0-9a-fA-F]{40}"
LABEL = r"[A-Za-z0-9][A-Za-z0-9 ._()&/+'-]{0,63}"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def string(value, pattern, field):
    require(isinstance(value, str) and re.fullmatch(pattern, value), f"invalid {field}")


def validate_registry(entries):
    require(0 < len(entries) <= LIMIT, "invalid registry size")
    claims = set()
    for entry in entries.values():
        for chain, labels in entry.get("addresses", {}).items():
            for address in labels:
                require((chain, address) not in claims, f"duplicate address on {chain}: {address}")
                claims.add((chain, address))
    # Label-only protocols do not use the test matrix budget.
    require(sum(bool(CHECKS & e.keys()) for e in entries.values()) <= 48, "too many test entries")


def parse(data, name):
    require(len(data) <= 16384, "manifest exceeds 16 KiB")
    entry = tomllib.loads(data.decode("utf-8"))
    string(name, NAME, "protocol directory")
    require(entry.get("name") == name, "name must match directory")
    require(entry.setdefault("tier", "advisory") in ("advisory", "blocking"), "invalid tier")
    require(entry.keys() <= CHECKS | {"name", "tier", "owners", "contact", "addresses"}, "unknown key")
    if "addresses" in entry:
        networks = entry["addresses"]
        require(isinstance(networks, dict) and networks and networks.keys() <= set(CHAINS), "invalid networks")
        for chain, labels in networks.items():
            require(isinstance(labels, dict) and labels, "empty address list")
            for address, label in labels.items():
                string(address, ADDRESS, "address")
                string(label, LABEL, "label")
                require(label == label.strip(), "invalid label")
            networks[chain] = {address.lower(): label for address, label in labels.items()}
            require(len(networks[chain]) == len(labels), "duplicate address")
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
            if "enabled" in spec:
                require(type(spec["enabled"]) is bool, "invalid shadow flag")
                if not spec["enabled"]:
                    require(spec.keys() == {"enabled"}, "disabled shadow has extra fields")
                    del entry["shadow"]
                    continue
                require(spec.keys() <= {"enabled", "chain"}, "invalid shadow fields")
                networks = entry.get("addresses", {})
                chain = spec.get("chain")
                if chain is None and len(networks) == 1:
                    (chain,) = networks
                require(isinstance(chain, str) and chain in networks, "select a registered shadow chain")
                entry["shadow"] = {"chain": chain, "contracts": list(networks[chain])}
            else:
                require(spec.keys() == {"chain", "contracts"}, "invalid shadow fields")
                require(spec["chain"] in CHAINS, "invalid chain")
                addresses = spec["contracts"]
                require(isinstance(addresses, list), "invalid contracts")
                for address in addresses:
                    string(address, ADDRESS, "address")
                spec["contracts"] = [a.lower() for a in addresses]
                require(len(set(spec["contracts"])) == len(addresses), "duplicate contract")
            require(1 <= len(entry["shadow"]["contracts"]) <= 64, "invalid contracts")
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
    if not entry.keys() & CHECKS:
        require("addresses" in entry, "no addresses or checks")
        require(entry["tier"] == "advisory", "blocking requires checks")
    return entry

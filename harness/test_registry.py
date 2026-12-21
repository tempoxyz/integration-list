import unittest
from pathlib import Path
from unittest.mock import patch

from manifest import parse, validate_registry
from registry import check_pr, registry
from run import run

PILOT = Path("protocols/aave/manifest.toml")
MANIFEST = PILOT.read_text()
IMAGE = "ghcr.io/tempoxyz/tempo-integration"
BUNDLE = IMAGE + "@sha256:" + "0" * 64
ADDRESS = "0x" + "AB" * 20
LABELS = f'name="example"\nowners=["@example"]\n[addresses.mainnet]\n"{ADDRESS}"="Example Pool"\n'


class RegistryTest(unittest.TestCase):
    def test_address_registration_does_not_opt_in(self):
        for suffix in ("", "[shadow]\nenabled=false"):
            entry = parse((LABELS + suffix).encode(), "example")
            self.assertEqual(entry["addresses"], {"mainnet": {ADDRESS.lower(): "Example Pool"}})
            self.assertEqual(entry["tier"], "advisory")
            self.assertNotIn("shadow", entry)
            check_pr({"example": entry}, {}, ["protocols/example/manifest.toml"], "@example")

    def test_shadow_reuses_labels_by_network(self):
        watched = LABELS + '[shadow]\nenabled=true\n'
        spec = parse(watched.encode(), "example")["shadow"]
        self.assertEqual(spec, {"chain": "mainnet", "contracts": [ADDRESS.lower()]})
        both = LABELS + f'[addresses.moderato]\n"{ADDRESS}"="Test Pool"\n'
        with self.assertRaisesRegex(ValueError, "select a registered"):
            parse((both + "[shadow]\nenabled=true").encode(), "example")
        testnet = both + '[shadow]\nenabled=true\nchain="moderato"'
        self.assertEqual(parse(testnet.encode(), "example")["shadow"]["chain"], "moderato")

    def test_label_validation_and_conflicts(self):
        for bad in [
            LABELS.replace("mainnet", "devnet"), LABELS.replace(ADDRESS, "0x1234"),
            LABELS.replace("Example Pool", ""), LABELS.replace("Example Pool", "A" * 65),
            LABELS.replace("Example Pool", "Pool\u202e"), LABELS + f'"{ADDRESS.lower()}"="Duplicate"',
            'tier="blocking"\n' + LABELS, LABELS + '[shadow]\nenabled="true"',
            LABELS + '[shadow]\nenabled=true\nchain="moderato"',
            LABELS + '[shadow]\nenabled=true\ncontracts=[]',
        ]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                parse(bad.encode(), "example")
        entry = parse(LABELS.encode(), "example")
        with self.assertRaisesRegex(ValueError, "duplicate address on mainnet"):
            validate_registry({"one": entry, "two": entry})
        validate_registry({"one": entry, "two": parse(LABELS.replace("mainnet", "moderato").encode(), "example")})

    def test_labels_do_not_consume_replay_or_job_capacity(self):
        data = LABELS + ''.join(f'"0x{i:040x}"="Pool {i}"\n' for i in range(64))
        entry = parse(data.encode(), "example")
        self.assertEqual(len(entry["addresses"]["mainnet"]), 65)
        with self.assertRaisesRegex(ValueError, "invalid contracts"):
            parse((data + "[shadow]\nenabled=true").encode(), "example")
        checks = {f"p{i}": {"forge": {}} for i in range(48)}
        validate_registry(dict(checks, example=entry))
        with self.assertRaisesRegex(ValueError, "too many test entries"):
            validate_registry(dict(checks, extra={"forge": {}}))

    def test_pilot(self):
        spec = registry(Path("."))["aave"]["forge"]
        self.assertTrue(spec["gas"])
        self.assertEqual(len(spec["rev"]), 40)

    def test_strict_manifest(self):
        for bad in [
            MANIFEST + "\nextra = true",
            MANIFEST.replace("advisory", "required"),
            MANIFEST.replace("github.com", "github.com.evil"),
            MANIFEST.replace("github.com", "github.com@evil.com"),
            MANIFEST.replace("https:", "ssh:"),
            MANIFEST.replace('rev = "', 'rev = "0'),
            MANIFEST.replace('rev = "8', 'rev = "'),
            MANIFEST.replace("gas = true", 'gas = "yes"'),
            MANIFEST.replace("default", "x;echo"),
            MANIFEST.split("[forge]")[0],
            MANIFEST + '\n[shadow]\nchain="mainnet"\ncontracts=["0x1"]',
            MANIFEST + '\n[script]\ncommand="true"',
            MANIFEST.replace("@0xrusowsky", "@bad user"),
            MANIFEST.replace('name = "aave"', 'name = "other"'),
            'contact="https://example.com"\n' + MANIFEST,
        ]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                parse(bad.encode(), "aave")

    def test_script_and_shadow(self):
        data = MANIFEST.replace("[forge]", "[script]").split("profile =")[0]
        address = "0x" + "AB" * 20
        data += f'command = "forge script Deploy"\n[shadow]\nchain = "moderato"\ncontracts = ["{address}"]'
        entry = parse(data.encode(), "aave")
        self.assertEqual(entry["shadow"]["contracts"], [address.lower()])
        self.assertEqual(entry["script"]["command"], "forge script Deploy")

    def test_pr_scope_and_tier(self):
        entries = registry(Path("."))
        paths = [str(PILOT)]
        with patch.object(Path, "read_text", return_value="* @tempo\n/protocols/aave/ @alice"):
            check_pr(entries, entries, paths, "@alice")
            check_pr(entries, {}, paths, "@new")
            with self.assertRaisesRegex(ValueError, "does not own"):
                check_pr(entries, entries, paths, "@mallory")
            for path in ["harness/run.py", ".github/workflows/validate.yml", "protocols/b/README.md"]:
                with self.assertRaisesRegex(ValueError, "only one protocol"):
                    check_pr(entries, entries, paths + [path], "@alice")
            promoted = {"aave": dict(entries["aave"], tier="blocking")}
            for old in [entries, {}]:
                with self.assertRaisesRegex(ValueError, "owns tier"):
                    check_pr(promoted, old, paths, "@alice")
            check_pr(promoted, entries, paths, "@tempo")

    @patch("run.subprocess.run")
    def test_reject_mutable_bundle_before_any_execution(self, proc):
        with self.assertRaisesRegex(ValueError, "invalid bundle"):
            run(PILOT, "forge", IMAGE + ":latest")
        proc.assert_not_called()

    @patch("run.subprocess.run", side_effect=RuntimeError("signature rejected"))
    def test_signature_required_before_pull(self, proc):
        with self.assertRaisesRegex(RuntimeError, "signature rejected"):
            run(PILOT, "forge", BUNDLE)
        self.assertEqual(proc.call_count, 1)
        command = proc.call_args.args[0]
        self.assertEqual(command[:2], ["cosign", "verify"])
        self.assertEqual(command[command.index("--certificate-identity") + 1],
                         "https://github.com/tempoxyz/tempo/.github/workflows/integration-bundle.yml@refs/heads/main")

    @patch("run.subprocess.check_output", side_effect=["T15", "a" * 40])
    @patch("run.subprocess.run")
    def test_private_checkout_requires_pinned_head(self, proc, output):
        with self.assertRaisesRegex(ValueError, "private checkout does not match pin"):
            run(PILOT, "forge", BUNDLE, ".")
        self.assertEqual(proc.call_count, 2)
        self.assertEqual(output.call_args.args[0][-2:], ["rev-parse", "HEAD"])

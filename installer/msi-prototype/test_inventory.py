"""Pure tests for source-only authoring inventory. No real payload bytes."""
import hashlib
import unittest

from inventory import (
    COMPONENT_KEYS,
    MAX_FILE_BYTES,
    PAYLOAD_PATHS,
    PayloadMetadata,
    encode_inventory,
    make_design_inventory,
    validate_product_version,
)


def fixture():
    # Deliberately inert byte strings, never EXE or installer content.
    return [
        PayloadMetadata(path, len(path.encode("ascii")), hashlib.sha256(path.encode("ascii")).hexdigest())
        for path in PAYLOAD_PATHS
    ]


class InventoryTests(unittest.TestCase):
    def test_exact_inventory_deterministic_order_and_keys(self):
        forward = make_design_inventory("0.3.0", fixture())
        backwards = make_design_inventory("0.3.0", reversed(fixture()))
        self.assertEqual(encode_inventory(forward), encode_inventory(backwards))
        self.assertEqual([x["path"] for x in forward["payload"]], sorted(PAYLOAD_PATHS))
        self.assertEqual(len(set(COMPONENT_KEYS.values())), len(PAYLOAD_PATHS))
        later = make_design_inventory("0.3.1", fixture())
        self.assertEqual(forward["payload"], later["payload"])

    def test_ordinary_one_hub_shortcut_no_startup_or_activation(self):
        design = make_design_inventory("0.3.0", fixture())
        self.assertEqual(design["scope"], "perUser")
        self.assertEqual(design["planned_install_root"], "LocalAppDataFolder/Programs/Hoek")
        self.assertFalse(design["custom_install_path_supported"])
        self.assertFalse(design["startup_default"])
        self.assertFalse(design["startup_requested"])
        self.assertFalse(design["auto_activate"])
        self.assertEqual(design["shortcuts"], [{
            "component_key": "HubShortcut",
            "location": "ProgramMenuFolder/Hoek/Hoek.lnk",
            "target_relative": "hoek-launcher.exe",
            "arguments": ["--hub"],
            "key_path_scope": "HKCU",
        }])

    def test_explicit_startup_is_only_extra_shortcut(self):
        design = make_design_inventory("0.3.0", fixture(), startup_requested=True)
        self.assertEqual(len(design["shortcuts"]), 2)
        self.assertEqual(design["shortcuts"][1]["location"], "StartupFolder/Hoek.lnk")
        self.assertEqual(design["shortcuts"][1]["target_relative"], "hoek-session.exe")
        self.assertFalse(design["startup_default"])
        self.assertEqual(design["startup_state_upgrade_policy"], "preserve-verified-prior-choice")
        for value in (1, "true", None):
            with self.subTest(value=value), self.assertRaises(ValueError):
                make_design_inventory("0.3.0", fixture(), startup_requested=value)

    def test_profile_not_owned_and_no_secrets(self):
        design = make_design_inventory("0.3.0", fixture())
        self.assertEqual(design["profile_owned_by_user"], "LocalAppDataFolder/Hoek")
        self.assertTrue(design["preserve_all_profile_data"])
        self.assertIn("hoek.example.toml", PAYLOAD_PATHS)
        for forbidden in ("config.toml", "update.conf", "update.example.conf", "recovery.json", "secret.key"):
            with self.subTest(path=forbidden), self.assertRaises(ValueError):
                make_design_inventory("0.3.0", fixture() + [PayloadMetadata(forbidden, 1, "0" * 64)])

    def test_all_servicing_paths_disabled(self):
        design = make_design_inventory("0.3.0", fixture(), startup_requested=True)
        self.assertTrue(design["prototype_only"])
        for flag in (
            "release_eligible", "payload_metadata_verified", "allow_install", "allow_upgrade",
            "allow_repair", "allow_uninstall", "allow_nsis_migration",
        ):
            self.assertIs(design[flag], False)
        self.assertEqual(design["maintenance_interlock"], "not-implemented")
        self.assertEqual(design["package_identifiers"], "not-allocated")
        self.assertEqual(design["wix_toolchain"], "not-selected")

    def test_reject_unsafe_ambiguous_paths_and_unexpected_files(self):
        for bad in (
            "../hoek-wm.exe", "/hoek-wm.exe", "C:/hoek-wm.exe",
            "wallpapers\\amber.jpg", "hoek-wm.exe:Zone.Identifier",
            "HOEK-WM.EXE", "hoek-wm.exe.", "hoek-wm.exe ",
            "docs//RELEASES.md", "docs/../README.md", "Hoek.lnk",
            "anything.dll", "install.ps1",
        ):
            with self.subTest(path=bad), self.assertRaises(ValueError):
                make_design_inventory("0.3.0", fixture() + [PayloadMetadata(bad, 1, "0" * 64)])
        with self.assertRaises(ValueError):
            make_design_inventory("0.3.0", fixture() + [fixture()[0]])
        with self.assertRaises(ValueError):
            make_design_inventory("0.3.0", fixture()[:-1])

    def test_invalid_metadata_types_sizes_hashes_and_total(self):
        for size in (0, -1, True, 1.5, MAX_FILE_BYTES + 1):
            with self.subTest(size=size), self.assertRaises(ValueError):
                make_design_inventory("0.3.0", [PayloadMetadata(PAYLOAD_PATHS[0], size, "0" * 64)] + fixture()[1:])
        for hash_text in ("", "A" * 64, "g" * 64, "0" * 63, "0" * 65, None):
            with self.subTest(hash=hash_text), self.assertRaises(ValueError):
                make_design_inventory("0.3.0", [PayloadMetadata(PAYLOAD_PATHS[0], 1, hash_text)] + fixture()[1:])
        with self.assertRaises(ValueError):
            make_design_inventory("0.3.0", [PayloadMetadata(p, MAX_FILE_BYTES, "0" * 64) for p in PAYLOAD_PATHS])
        with self.assertRaises(ValueError):
            make_design_inventory("0.3.0", [("README.md", 1, "0" * 64)])

    def test_version_canonical_msi_ranges(self):
        for good in ("0.3.0", "255.255.65535", "1.0.0"):
            self.assertEqual(validate_product_version(good), good)
        for bad in (
            "", "0.3", "0.3.0.1", "0.3.0-rc.1", "0.03.0", "01.3.0",
            "256.0.0", "1.256.0", "1.1.65536", "1.1.-1", "v1.0.0",
            "1.0.0\n", "1.0.0 ", "１.0.0", None,
        ):
            with self.subTest(version=bad), self.assertRaises(ValueError):
                validate_product_version(bad)


if __name__ == "__main__":
    unittest.main()

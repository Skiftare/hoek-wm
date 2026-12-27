"""Hoek 0.3.x MSI authoring inventory prototype -- NOT an installer.

Pure deterministic model. No filesystem reads/writes, subprocess, WiX, network,
registration, custom actions, activation, real payloads or maintenance bypass.
The caller supplies inert payload metadata; this never certifies payload bytes.
"""
from dataclasses import dataclass
import json
import re
from typing import Iterable

# Exact reviewed *names* from the 0.1.6 packaging allowlist. Do not glob.
# update.example.conf is deliberately deferred until the v2 trust design exists.
PAYLOAD_PATHS = (
    "ARCHITECTURE.md",
    "README.md",
    "docs/COMPATIBILITY.md",
    "docs/DEPENDENCIES.md",
    "docs/NATIVE_DESKTOPS.md",
    "docs/RELEASES.md",
    "docs/VALIDATION.md",
    "hoek-launcher.exe",
    "hoek-panel.exe",
    "hoek-session.exe",
    "hoek-update.exe",
    "hoek-wm.exe",
    "hoek.example.toml",
    "wallpapers/amber.jpg",
    "wallpapers/graphite.jpg",
    "wallpapers/monolith.jpg",
)
# Stable symbolic component keys, not ProductCode, PackageCode or GUIDs.
COMPONENT_KEYS = {
    "ARCHITECTURE.md": "Architecture",
    "README.md": "Readme",
    "docs/COMPATIBILITY.md": "Compatibility",
    "docs/DEPENDENCIES.md": "Dependencies",
    "docs/NATIVE_DESKTOPS.md": "NativeDesktops",
    "docs/RELEASES.md": "Releases",
    "docs/VALIDATION.md": "Validation",
    "hoek-launcher.exe": "Launcher",
    "hoek-panel.exe": "Panel",
    "hoek-session.exe": "Session",
    "hoek-update.exe": "Updater",
    "hoek-wm.exe": "Controller",
    "hoek.example.toml": "ExampleConfig",
    "wallpapers/amber.jpg": "WallpaperAmber",
    "wallpapers/graphite.jpg": "WallpaperGraphite",
    "wallpapers/monolith.jpg": "WallpaperMonolith",
}
MAX_FILE_BYTES = 128 * 1024 * 1024
MAX_TOTAL_BYTES = 512 * 1024 * 1024
_VERSION = re.compile(r"(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,4})", re.ASCII)
_SHA256 = re.compile(r"[0-9a-f]{64}", re.ASCII)


@dataclass(frozen=True)
class PayloadMetadata:
    path: str
    size: int
    sha256: str


def validate_product_version(version: str) -> str:
    """Canonical MSI three-part numeric version; no invisible suffix/field."""
    if not isinstance(version, str):
        raise ValueError("version must be canonical text")
    match = _VERSION.fullmatch(version)
    if not match or any(int(part) > limit for part, limit in zip(match.groups(), (255, 255, 65535))):
        raise ValueError("version must be major.minor.build within MSI numeric limits")
    return version


def make_design_inventory(
    version: str, payload: Iterable[PayloadMetadata], *, startup_requested: bool = False
) -> dict:
    """Generate a non-installable, nonrelease JSON design inventory."""
    validate_product_version(version)
    if type(startup_requested) is not bool:
        raise ValueError("startup_requested must be an explicit boolean")
    records = {}
    total = 0
    for item in payload:
        if not isinstance(item, PayloadMetadata):
            raise ValueError("invalid payload metadata record")
        if not isinstance(item.path, str) or item.path not in COMPONENT_KEYS:
            raise ValueError("unexpected payload path")
        if item.path in records:
            raise ValueError("duplicate payload path")
        if type(item.size) is not int or not 1 <= item.size <= MAX_FILE_BYTES:
            raise ValueError("invalid payload size")
        if not isinstance(item.sha256, str) or not _SHA256.fullmatch(item.sha256):
            raise ValueError("invalid SHA-256 metadata")
        total += item.size
        if total > MAX_TOTAL_BYTES:
            raise ValueError("payload too large")
        records[item.path] = {
            "component_key": COMPONENT_KEYS[item.path],
            "path": item.path,
            "size": item.size,
            "sha256": item.sha256,
        }
    if set(records) != set(PAYLOAD_PATHS):
        raise ValueError("missing required payload paths")
    assert len(set(COMPONENT_KEYS.values())) == len(PAYLOAD_PATHS)

    shortcuts = [{
        "component_key": "HubShortcut",
        "location": "ProgramMenuFolder/Hoek/Hoek.lnk",
        "target_relative": "hoek-launcher.exe",
        "arguments": ["--hub"],
        "key_path_scope": "HKCU",
    }]
    if startup_requested:
        shortcuts.append({
            "component_key": "OptInStartupShortcut",
            "location": "StartupFolder/Hoek.lnk",
            "target_relative": "hoek-session.exe",
            "arguments": [],
            "key_path_scope": "HKCU",
        })
    return {
        "schema": "hoek-msi-design-inventory/v1",
        "prototype_only": True,
        "release_eligible": False,
        "package_format": "design-metadata-not-msi",
        "product_version": version,
        "architecture": "x64",
        "scope": "perUser",
        "planned_install_root": "LocalAppDataFolder/Programs/Hoek",
        "custom_install_path_supported": False,
        "profile_owned_by_user": "LocalAppDataFolder/Hoek",
        "preserve_all_profile_data": True,
        "example_config_is_program_asset": "hoek.example.toml",
        "startup_default": False,
        "startup_requested": startup_requested,
        "startup_state_upgrade_policy": "preserve-verified-prior-choice",
        "auto_activate": False,
        "allow_install": False,
        "allow_upgrade": False,
        "allow_repair": False,
        "allow_uninstall": False,
        "allow_nsis_migration": False,
        "maintenance_interlock": "not-implemented",
        "package_identifiers": "not-allocated",
        "wix_toolchain": "not-selected",
        "payload_metadata_verified": False,
        "payload": [records[path] for path in sorted(records)],
        "shortcuts": shortcuts,
    }


def encode_inventory(inventory: dict) -> bytes:
    """Canonical presentation of our *design* metadata, not a signed manifest."""
    return (json.dumps(inventory, ensure_ascii=True, sort_keys=True, indent=2) + "\n").encode("ascii")

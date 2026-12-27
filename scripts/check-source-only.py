"""Test the source-only 0.3.0 packaging refusal without running an installer."""
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
REASON = "Hoek 0.3.0 source-only: setup, portable packaging and servicing are blocked until the maintenance coordinator and rollback are validated."


def check() -> None:
    package = (ROOT / "scripts/package.py").read_text(encoding="utf-8")
    main_line = package.index("def main():\n")
    expected = '    raise SystemExit("' + REASON + '")'
    first = next(line for line in package[main_line:].splitlines()[1:] if line.strip() and not line.lstrip().startswith("#"))
    assert first == expected, "package.py must refuse before reading assets or writing dist"

    for filename in ("package-windows.ps1", "smoke-installer.ps1"):
        source = (ROOT / "scripts" / filename).read_text(encoding="utf-8")
        first = next(line for line in source.splitlines() if line.strip() and not line.lstrip().startswith("#"))
        assert first == "throw '" + REASON + "'", f"{filename} must refuse before execution"

    nsi = (ROOT / "installer/hoek.nsi").read_text(encoding="utf-8")
    first = next(line for line in nsi.splitlines() if line.strip() and not line.lstrip().startswith(";"))
    assert first == '!error "' + REASON + '"', "direct makensis must fail before setup generation"

    release = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
    guard = '      - name: Refuse distribution while maintenance integration is incomplete'
    assert release.index(guard) < release.index("      - id: version") < release.index("  build:")
    assert '          echo "' + REASON + '"\n          exit 1' in release
    assert "    needs: verify\n" in release and "    needs: [verify, build]\n" in release
    assert "HOEK_REVIEWED_SHA256" in release and "HOEK_UPDATE_SIGNING_KEY_B64" in release
    ci = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
    assert "cargo test --workspace --locked" in ci and "cargo check --workspace --all-targets" in ci
    assert "run: ./scripts/package-windows.ps1" not in ci and "run: ./scripts/smoke-installer.ps1" not in ci
    assert "upload-artifact" not in ci

    # Execute only the Python refusal, using never-existing fake input and
    # a fresh test-owned temp directory. No real payload or installer.
    with tempfile.TemporaryDirectory(prefix="hoek-source-only-test-") as tmp:
        base = Path(tmp)
        for args in ([], ["--zip-only"]):
            dist = base / "should-not-exist"
            result = subprocess.run(
                [sys.executable, "-B", str(ROOT / "scripts/package.py"), "--bin-dir",
                 str(base / "no-payload"), "--dist", str(dist), *args],
                capture_output=True, text=True, timeout=10,
            )
            assert result.returncode != 0 and REASON in result.stderr, result
            assert not dist.exists(), "packaging refusal created an output directory"
    print("0.3.0 source-only packaging blockers verified. No installer was built or executed.")


if __name__ == "__main__":
    check()

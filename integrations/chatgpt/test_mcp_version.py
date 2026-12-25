"""Standard-library tests for mcp_compat: the supported mcp version range and its message.

No MCP SDK and no server are needed: run with any Python 3.9+.
"""
from pathlib import Path
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import mcp_compat  # noqa: E402


def fake_mcp(directory, version):
    """A dist-info directory that makes importlib.metadata report mcp==version."""
    info = directory / f"mcp-{version}.dist-info"
    info.mkdir(parents=True)
    (info / "METADATA").write_text(
        f"Metadata-Version: 2.1\nName: mcp\nVersion: {version}\n", encoding="utf-8"
    )
    return directory


def child_env(pythonpath=None):
    env = {"PATH": "/usr/bin:/bin"}
    if pythonpath is not None:
        env["PYTHONPATH"] = str(pythonpath)
    return env


def test_supported_range():
    for version in [
        "1.21.1", "1.21.2", "1.22.0", "1.23.3", "1.24.0", "1.25.0", "1.26.0",
        "1.27.2", "1.28.1", "1.29.0", "1.29.1", "1.30.0", "1.99.99",
    ]:
        assert mcp_compat.supported(version), version
        assert mcp_compat.problem(version) is None, version
    for version in ["1.0.0", "1.20.0", "1.21.0", "2.0.0", "2.0.0a1", "2.4.1", "0.9.0", "", "mcp-1"]:
        assert not mcp_compat.supported(version), version
        message = mcp_compat.problem(version)
        assert message is not None, version
        assert mcp_compat.SUPPORTED in message, message
        assert mcp_compat.PINNED in message, message
        assert "requirements-test.txt" in message, message
    missing = mcp_compat.problem(None)
    assert "not installed" in missing and mcp_compat.SUPPORTED in missing, missing


def test_message_names_the_installed_version():
    message = mcp_compat.problem("2.4.1")
    assert "mcp 2.4.1 is outside the supported range >=1.21.1,<2" in message, message


def test_pinned_requirement_matches_the_code():
    lines = [
        line.strip()
        for line in (HERE / "requirements-test.txt").read_text(encoding="utf-8").splitlines()
        if line.strip() and not line.strip().startswith("#")
    ]
    assert lines == [f"mcp=={mcp_compat.PINNED}"], lines


def test_require_accepts_a_supported_version():
    with tempfile.TemporaryDirectory() as tmp:
        fake = fake_mcp(Path(tmp), "1.30.0")
        code = f"import sys; sys.path.insert(0, {str(HERE)!r}); import mcp_compat; print(mcp_compat.require())"
        result = subprocess.run(
            [sys.executable, "-c", code], env=child_env(fake), capture_output=True, text=True
        )
        assert result.returncode == 0, result.stderr
        assert result.stdout.strip() == "1.30.0", result.stdout


def test_require_refuses_an_unsupported_or_missing_version():
    with tempfile.TemporaryDirectory() as tmp:
        fake = fake_mcp(Path(tmp), "2.4.1")
        code = f"import sys; sys.path.insert(0, {str(HERE)!r}); import mcp_compat; mcp_compat.require()"
        result = subprocess.run(
            [sys.executable, "-c", code], env=child_env(fake), capture_output=True, text=True
        )
        assert result.returncode == 2, result.stderr
        assert "mcp 2.4.1 is outside the supported range >=1.21.1,<2" in result.stderr, result.stderr
        assert result.stdout == "", result.stdout
    code = f"import sys; sys.path.insert(0, {str(HERE)!r}); import mcp_compat; mcp_compat.require()"
    result = subprocess.run(
        [sys.executable, "-I", "-S", "-c", code], capture_output=True, text=True
    )
    assert result.returncode == 2, result.stderr
    assert "mcp is not installed" in result.stderr, result.stderr


def test_test_mcp_refuses_an_unsupported_version_before_importing():
    with tempfile.TemporaryDirectory() as tmp:
        fake = fake_mcp(Path(tmp), "2.4.1")
        env = child_env(fake)
        env["HARNESS_TEST_BINARY"] = "/nonexistent/harness"
        result = subprocess.run(
            [sys.executable, str(HERE / "test_mcp.py")],
            env=env, capture_output=True, text=True, cwd=str(HERE),
        )
        assert result.returncode == 2, (result.returncode, result.stdout, result.stderr)
        assert "mcp 2.4.1 is outside the supported range >=1.21.1,<2" in result.stderr, result.stderr
        assert "PASS" not in result.stdout, result.stdout


if __name__ == "__main__":
    for name, test in sorted(globals().items()):
        if name.startswith("test_") and callable(test):
            test()
            print("ok", name)
    print("test_mcp_version.py: all checks passed")

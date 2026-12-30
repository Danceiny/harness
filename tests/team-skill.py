"""No real CLI, network, settings, credentials or user files."""
import importlib.util
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch
import subprocess

spec = importlib.util.spec_from_file_location("team", "skills/harness-team/scripts/team.py")
team = importlib.util.module_from_spec(spec)
spec.loader.exec_module(team)
hub = "0123456789abcdef"
config = dict(org="example", owner="Ada", host="dev", endpoint="dev.example.org:11010",
              root=".example", binary=".local/bin/harness", members=["Bob", "Jo-2"])
team.validate(config)
for bad in (dict(host="-o"), dict(root="../x"), dict(members=["ADA"]), dict(endpoint="a;id")):
    try:
        team.validate(dict(config, **bad))
    except SystemExit:
        continue
    raise AssertionError(bad)

with TemporaryDirectory() as d, patch.object(team, "remote", return_value=hub), \
        patch.object(team.sp, "run") as run, patch.object(team.sp, "check_output") as output, \
        patch("sys.stdin.isatty", return_value=True), patch("sys.stdout.isatty", return_value=True), \
        patch("builtins.input", return_value=""):
    plan = Path(d) / "setup.json"
    state = f"@ada in team {hub}\n  server: reached\n"
    run.return_value = subprocess.CompletedProcess([], 0, state, "")
    output.side_effect = [state.splitlines()[0], "harness-team:fake1", "harness-team:fake2", state]
    team.owner(config, plan)
    team.owner(config, plan)
    assert output.call_count == 4
    assert len(list((Path(d) / hub).glob("*.txt"))) == 2
    for login, token in zip(config["members"], ["fake1", "fake2"]):
        file = Path(d) / hub / (login + ".txt")
        assert token in file.read_text() and file.stat().st_mode & 0o777 == 0o600
    run.return_value.stdout = state.replace(hub, "f"*16)
    try:
        team.inspect(config)
    except SystemExit:
        pass
    else:
        raise AssertionError("team mismatch accepted")

with patch("builtins.input", side_effect=["?", "Y", "n"]):
    team.confirm("test")
    try:
        team.confirm("test")
    except SystemExit:
        pass
    else:
        raise AssertionError("cancel ignored")

from io import StringIO
with patch("sys.stdout", new_callable=StringIO) as output:
    claim = team.receive_claim(["Go on? [y/N]\r\n", "    harness team join harness-team:fake_1\r\n"])
    assert claim == "harness-team:fake_1"
    assert "[y/N]" in output.getvalue() and "fake_1" not in output.getvalue()
    assert team.receive_claim(["no claim"]) is None

with patch.object(team.socket, "create_connection", side_effect=TimeoutError()), \
        patch("builtins.input", return_value="q"), patch.object(team.sp, "run") as execute:
    try:
        team.network(config)
    except SystemExit:
        pass
    else:
        raise AssertionError("inaccessible hub accepted")
    execute.assert_not_called()
with patch.object(team, "probe", side_effect=[False, True]), \
        patch("builtins.input", return_value=""), patch.object(team.sp, "run") as execute:
    team.network(config)
    execute.assert_not_called()

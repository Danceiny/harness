"""Exercise the private terminal helper with a fake CLI and isolated home."""
import os
import pathlib
import pty
import tempfile

with tempfile.TemporaryDirectory() as home:
    cli = pathlib.Path(home, "harness")
    cli.write_text("""#!/bin/sh
case "$2" in
status)
    if test -f "$HOME/member"; then echo enrolled; exit 0; fi
    echo "this engineer is in no team:" >&2; exit 1 ;;
join)
    test "$3" = harness-team:fake_1 || exit 2
    echo joined >> "$HOME/member" ;;
*) exit 3 ;;
esac
""")
    cli.chmod(0o700)
    for token in ("bad", "  harness team join harness-team:fake_1", None):
        pid, fd = pty.fork()
        if not pid:
            os.environ.update(HOME=home, HARNESS_HOME=home, PATH=home + ":/bin:/usr/bin")
            os.execl("/bin/bash", "bash", "scripts/team-join.sh")
        output = b""
        sent = False
        while True:
            try:
                data = os.read(fd, 4096)
            except OSError:
                break
            if not data:
                break
            output += data
            if not sent and b"(hidden)" in output:
                assert token
                os.write(fd, (token + "\n").encode())
                sent = True
        os.close(fd)
        assert (os.waitpid(pid, 0)[1] == 0) == (token != "bad"), output
        assert (b"enrolled" in output) == (token != "bad"), output
    assert pathlib.Path(home, "member").read_text() == "joined\n"

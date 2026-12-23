#!/usr/bin/env python3
"""Exit 0 when 127.0.0.1:<port> can be bound (nothing is listening), 1 when it is in use.

Used as the recorded cleanup command of a port lease: a port lease cannot be released
while a listener still holds the port. Standard library only.
"""

import socket
import sys


def main():
    if len(sys.argv) != 2:
        sys.stderr.write("usage: port_free.py <port>\n")
        return 2
    port = int(sys.argv[1])
    probe = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    try:
        probe.bind(("127.0.0.1", port))
    except OSError:
        return 1
    finally:
        probe.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())

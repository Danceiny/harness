#!/usr/bin/env python3
"""A minimal local HTTP listener stand-in for the dev server and the unleased squatter.

Binds 127.0.0.1:<port> with a bare socket and answers each request with a small 200
response. It deliberately does not use the standard library `http.server`, whose
`HTTPServer.server_bind` calls `socket.getfqdn(host)`: on some hosts (GitHub's macOS
runners) that reverse lookup blocks for longer than the wait timeout before the socket
ever listens. Standard library only; no network beyond 127.0.0.1.
"""

import argparse
import socket
import sys

RESPONSE = (
    b"HTTP/1.0 200 OK\r\n"
    b"Content-Type: text/plain\r\n"
    b"Content-Length: 2\r\n"
    b"Connection: close\r\n"
    b"\r\n"
    b"ok"
)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, required=True)
    parser.add_argument("--host", default="127.0.0.1")
    args = parser.parse_args()

    server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    server.bind((args.host, args.port))
    server.listen(16)
    while True:
        try:
            conn, _ = server.accept()
        except InterruptedError:
            continue
        try:
            conn.settimeout(0.5)
            try:
                conn.recv(1024)
            except OSError:
                pass
            conn.sendall(RESPONSE)
        except OSError:
            pass
        finally:
            conn.close()


if __name__ == "__main__":
    sys.exit(main())

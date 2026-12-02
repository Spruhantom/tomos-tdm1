#!/usr/bin/env python3
"""A stand-in for greetd's socket, for the greeter UI tests in CI.

The greeter speaks greetd's protocol: a native-endian u32 length, then JSON.
Mode `hang` accepts the sign-in and then never answers `start_session`, which
is what a desktop that hangs instead of exiting looks like from the greeter's
side. Mode `start` answers it, so the greeter exits as it would on a real login.
"""
import json
import os
import socket
import struct
import sys
import time


def read_request(conn):
    header = b""
    while len(header) < 4:
        chunk = conn.recv(4 - len(header))
        if not chunk:
            return None
        header += chunk
    (length,) = struct.unpack("=I", header)
    payload = b""
    while len(payload) < length:
        chunk = conn.recv(length - len(payload))
        if not chunk:
            return None
        payload += chunk
    return json.loads(payload)


def send(conn, response):
    payload = json.dumps(response).encode()
    conn.sendall(struct.pack("=I", len(payload)) + payload)


def main():
    if len(sys.argv) < 2:
        sys.exit("usage: fake-greetd.py SOCKET [hang|start]")
    path = sys.argv[1]
    mode = sys.argv[2] if len(sys.argv) > 2 else "hang"
    if os.path.exists(path):
        os.unlink(path)
    server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    server.bind(path)
    server.listen(1)
    while True:
        conn, _ = server.accept()
        while True:
            request = read_request(conn)
            if request is None:
                break
            kind = request.get("type")
            if kind == "create_session":
                # No auth messages, so the greeter goes straight to "Starting".
                send(conn, {"type": "success"})
            elif kind == "start_session":
                if mode != "start":
                    # Never answer: the desktop never starts.
                    time.sleep(3600)
                send(conn, {"type": "success"})
            elif kind == "cancel_session":
                send(conn, {"type": "success"})
                break
        conn.close()


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""A stand-in for greetd's socket, for the greeter UI tests in CI.

The greeter speaks greetd's protocol: a native-endian u32 length, then JSON.
Mode `hang` accepts the sign-in and then never answers `start_session`, which
is what a desktop that hangs instead of exiting looks like from the greeter's
side. Mode `start` answers it, so the greeter exits as it would on a real login.
Mode `reject` waits a few seconds and then refuses the password, so the greeter
spends a moment with a sign-in in flight before it comes back with the error.

Mode `otp` is what pam_google_authenticator looks like from the greeter's side:
a password prompt, then a `Verification code:` prompt that has to be answered
from the screen's extra field. It expects `FAKE_GREETD_PASSWORD` (default
`secret`) at the password prompt and `FAKE_GREETD_CODE` (default `123456`) at
the code prompt, so a greeter that answered the wrong prompt with the typed
password fails the test instead of passing by luck.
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


def prompt(conn, text):
    """Ask a secret question and return the answer, or None if the socket died."""
    send(conn, {
        "type": "auth_message",
        "auth_message_type": "secret",
        "auth_message": text,
    })
    request = read_request(conn)
    if request is None:
        return None
    return request.get("response") or ""


def refuse(conn, description):
    send(conn, {
        "type": "error",
        "error_type": "auth_error",
        "description": description,
    })


def ask_otp(conn):
    """The password, then a code. False means an error was already sent."""
    password = prompt(conn, "Password:")
    if password is None:
        return False
    if password != os.environ.get("FAKE_GREETD_PASSWORD", "secret"):
        # The greeter answered the password prompt with something else: the
        # code prompt swallowed the password, or the other way round.
        refuse(conn, "Password did not reach the password prompt")
        return False
    code = prompt(conn, "Verification code:")
    if code is None:
        return False
    # The UI test reads this log when a sign-in fails: an empty answer here
    # means the greeter never gave its code field the keyboard.
    print(f"fake-greetd: code answer {code!r}", file=sys.stderr, flush=True)
    if code.strip() != os.environ.get("FAKE_GREETD_CODE", "123456"):
        refuse(conn, "Invalid verification code")
        return False
    return True


def main():
    if len(sys.argv) < 2:
        sys.exit("usage: fake-greetd.py SOCKET [hang|start|reject|otp]")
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
                if mode == "reject":
                    # Long enough for the UI test to see the screen while the
                    # sign-in is still in flight.
                    time.sleep(5)
                    refuse(conn, "pam_authenticate: Authentication failure")
                elif mode == "otp":
                    # A failed code already sent its error; the greeter cancels
                    # next, so keep reading until it does.
                    if ask_otp(conn):
                        send(conn, {"type": "success"})
                else:
                    # No auth messages, so the greeter goes straight to "Starting".
                    send(conn, {"type": "success"})
            elif kind == "start_session":
                if mode not in ("start", "otp"):
                    # Never answer: the desktop never starts.
                    time.sleep(3600)
                send(conn, {"type": "success"})
            elif kind == "cancel_session":
                send(conn, {"type": "success"})
                break
        conn.close()


if __name__ == "__main__":
    main()

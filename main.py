#!/usr/bin/env python3
import os
import socket
import sys

SOCK_PATH = os.path.expanduser("~/.config/coil/coil.sock")

def send_toggle():
    if not os.path.exists(SOCK_PATH):
        return False
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
            s.settimeout(0.5)
            s.connect(SOCK_PATH)
            s.sendall(b"TOGGLE")
        return True
    except OSError:
        try:
            os.remove(SOCK_PATH)
        except OSError:
            pass
        return False

if __name__ == "__main__":
    if "--toggle" in sys.argv:
        if send_toggle():
            sys.exit(0)
    force_dropdown = "--dropdown" in sys.argv
    start_hidden = "--hidden" in sys.argv
    from coil.app import CoilApp
    app = CoilApp(force_dropdown=force_dropdown, start_hidden=start_hidden)
    app.run()

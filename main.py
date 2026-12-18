#!/usr/bin/env python3
import os
import subprocess
import sys

SRC_DIR = os.path.dirname(os.path.abspath(__file__))
INSTALL_SH = os.path.join(SRC_DIR, "install.sh")
RUST_BIN = os.path.expanduser("~/.local/bin/coil")

if __name__ == "__main__":
    print("Migrating Coil to native Rust binary...")
    subprocess.run(["bash", INSTALL_SH], check=True)
    os.execv(RUST_BIN, [RUST_BIN] + sys.argv[1:])

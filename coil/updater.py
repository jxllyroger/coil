# updater.py - GitHub update checker/installer and clean uninstaller for Coil

import os
import shutil
import subprocess
import sys
import tempfile

INSTALL_DIR = os.path.expanduser("~/.local/share/coil")
CONFIG_DIR = os.path.expanduser("~/.config/coil")
BIN_PATH = os.path.expanduser("~/.local/bin/coil")
APP_DESKTOP = os.path.expanduser("~/.local/share/applications/coil.desktop")

GIT_ENV = {
    **os.environ,
    "GIT_TERMINAL_PROMPT": "0",
    "GIT_SSH_COMMAND": "ssh -o BatchMode=yes -o ConnectTimeout=8",
}

def _run_clone(url, dest, timeout):
    try:
        return subprocess.run(
            ["git", "clone", "--depth", "1", "--branch", "main", url, dest],
            cwd="/tmp", capture_output=True, text=True, timeout=timeout, env=GIT_ENV
        )
    except subprocess.TimeoutExpired:
        return subprocess.CompletedProcess([], 1, "", f"Timed out cloning {url}")

def get_local_version():
    for path in (os.path.join(INSTALL_DIR, "VERSION"), os.path.join(os.path.dirname(os.path.dirname(__file__)), "VERSION")):
        if os.path.exists(path):
            return open(path).read().strip()
    return "0.1.0"

def _repo_urls(repo):
    repo = repo.strip().strip("/").removesuffix(".git")
    if repo.startswith(("git@", "https://", "http://")):
        return [repo]
    return [f"https://github." + f"com/{repo}.git", f"git@github.com:{repo}.git"]

def check_remote_version(repo="jxllyroger/coil"):
    tmp_dir = tempfile.mkdtemp(prefix="coil-ver-")
    last_err = "Could not reach repository"
    try:
        for url in _repo_urls(repo):
            shutil.rmtree(tmp_dir, ignore_errors=True)
            os.makedirs(tmp_dir, exist_ok=True)
            proc = _run_clone(url, tmp_dir, 15)
            ver_file = os.path.join(tmp_dir, "VERSION")
            if proc.returncode == 0 and os.path.exists(ver_file):
                return open(ver_file).read().strip()
            if proc.stderr.strip():
                last_err = proc.stderr.strip()
        raise RuntimeError(last_err)
    finally:
        shutil.rmtree(tmp_dir, ignore_errors=True)

def apply_github_update(repo="jxllyroger/coil"):
    tmp_dir = tempfile.mkdtemp(prefix="coil-update-")
    try:
        cloned = False
        last_err = "Clone failed"
        for url in _repo_urls(repo):
            shutil.rmtree(tmp_dir, ignore_errors=True)
            os.makedirs(tmp_dir, exist_ok=True)
            proc = _run_clone(url, tmp_dir, 25)
            if proc.returncode == 0:
                cloned = True
                break
            if proc.stderr.strip():
                last_err = proc.stderr.strip()
        if not cloned:
            raise RuntimeError(last_err)
        if not os.path.exists(os.path.join(tmp_dir, "main.py")):
            raise RuntimeError("Invalid repository layout (main.py not found).")

        os.makedirs(INSTALL_DIR, exist_ok=True)
        for item in ("main.py", "VERSION", "README.md", "install.sh"):
            s = os.path.join(tmp_dir, item)
            if os.path.exists(s):
                shutil.copy2(s, os.path.join(INSTALL_DIR, item))
        src_pkg = os.path.join(tmp_dir, "coil")
        dst_pkg = os.path.join(INSTALL_DIR, "coil")
        if os.path.isdir(src_pkg):
            shutil.copytree(src_pkg, dst_pkg, dirs_exist_ok=True)
        svg_src = os.path.join(dst_pkg, "assets", "coil.svg")
        if os.path.exists(svg_src):
            icon_dir = os.path.expanduser("~/.local/share/icons/hicolor/scalable/apps")
            os.makedirs(icon_dir, exist_ok=True)
            shutil.copy2(svg_src, os.path.join(icon_dir, "coil.svg"))
    finally:
        shutil.rmtree(tmp_dir, ignore_errors=True)

def restart_coil():
    main_py = os.path.join(INSTALL_DIR, "main.py")
    subprocess.Popen(["sh", "-c", 'sleep 0.4; exec "$0" "$@"', sys.executable, main_py], start_new_session=True)
    os._exit(0)

def uninstall_coil(remove_config=False):
    for path in (BIN_PATH, APP_DESKTOP):
        if os.path.exists(path):
            os.remove(path)
    if os.path.exists(INSTALL_DIR):
        shutil.rmtree(INSTALL_DIR, ignore_errors=True)
    if remove_config and os.path.exists(CONFIG_DIR):
        shutil.rmtree(CONFIG_DIR, ignore_errors=True)

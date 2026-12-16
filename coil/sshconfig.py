# sshconfig.py - Non-destructive ~/.ssh/config editing for Decky.
# Only the Host block being edited is touched. Everything else (comments,
# blank lines, Include, Match blocks, duplicate keys, key=value syntax) is
# preserved exactly as it was.

import os
import re
import shutil
import subprocess
import tempfile

SSH_CONFIG = os.path.expanduser("~/.ssh/config")

_HOST_RE = re.compile(r"^(\s*)(Host)(\s*=\s*|\s+)(.*?)\s*$", re.IGNORECASE)
_MATCH_RE = re.compile(r"^\s*Match(\s|=)", re.IGNORECASE)
_OPT_RE = re.compile(r"^(\s*)([^\s=#]+)(\s*=\s*|\s+)(.*?)\s*$")


class OptionMap(dict):
    """Case-insensitive lookup; holds the FIRST value of each key."""
    def get(self, key, default=None):
        return dict.get(self, key.lower(), default)


def option_map(options):
    m = OptionMap()
    for k, v in options:
        m.setdefault(k.lower(), v)
    return m


def _read_lines():
    if not os.path.exists(SSH_CONFIG):
        return []
    with open(SSH_CONFIG, encoding="utf-8", errors="surrogateescape", newline="") as f:
        return f.readlines()


def _scan(lines):
    """Find Host blocks. A block runs from its Host line to its last option
    line; trailing comments/blank lines belong to nobody and are never touched."""
    blocks, cur = [], None
    for i, raw in enumerate(lines):
        s = raw.strip()
        if not s or s.startswith("#"):
            continue
        m = _HOST_RE.match(raw.rstrip("\r\n"))
        if m or _MATCH_RE.match(raw):
            if cur:
                cur["end"] = i
                blocks.append(cur)
            cur = {"start": i, "end": len(lines), "patterns": m.group(4)} if m else None
    if cur:
        blocks.append(cur)
    for b in blocks:
        last = b["start"]
        for i in range(b["start"] + 1, b["end"]):
            s = lines[i].strip()
            if s and not s.startswith("#"):
                last = i
        b["end"] = last + 1
    return blocks


def _options(lines, b):
    out = []
    for i in range(b["start"] + 1, b["end"]):
        line = lines[i].rstrip("\r\n")
        s = line.strip()
        if not s or s.startswith("#"):
            continue
        m = _OPT_RE.match(line)
        if m:
            out.append((i, m.group(1), m.group(2), m.group(3), m.group(4)))
    return out


def _find(lines, name):
    for b in _scan(lines):
        if b["patterns"] == name:
            return b
    return None


def parse_ssh_config():
    lines = _read_lines()
    return [
        {"Host": b["patterns"], "_options": [(k, v) for _, _, k, _, v in _options(lines, b)]}
        for b in _scan(lines)
    ]


def _write(lines):
    target = os.path.realpath(SSH_CONFIG)  # follow dotfile-manager symlinks
    d = os.path.dirname(target)
    os.makedirs(d, mode=0o700, exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=d, prefix=".config.decky-")
    try:
        with os.fdopen(fd, "w", encoding="utf-8", errors="surrogateescape", newline="") as f:
            f.write("".join(lines))
        os.chmod(tmp, (os.stat(target).st_mode & 0o777) if os.path.exists(target) else 0o600)

        try:
            r = subprocess.run(["ssh", "-F", tmp, "-G", "localhost"],
                               capture_output=True, text=True, timeout=10)
            if r.returncode != 0:
                raise ValueError(f"SSH config validation failed:\n{r.stderr.strip()}")
        except (FileNotFoundError, subprocess.TimeoutExpired):
            pass  # no ssh binary / slow Match exec: skip validation

        if os.path.exists(target):
            orig = target + ".decky.orig"
            if not os.path.exists(orig):  # pristine copy, written once, never overwritten
                shutil.copy2(target, orig)
            shutil.copy2(target, target + ".decky.bak")
        os.replace(tmp, target)
    except BaseException:
        if os.path.exists(tmp):
            os.unlink(tmp)
        raise


def add_host(name, options):
    lines = _read_lines()
    if _find(lines, name):
        raise ValueError(f"A Host named '{name}' already exists. Edit it instead.")
    if lines and not lines[-1].endswith("\n"):
        lines[-1] += "\n"
    if lines and lines[-1].strip():
        lines.append("\n")
    lines.append(f"Host {name}\n")
    for k, v in options:
        lines.append(f"    {k} {v}\n")
    _write(lines)


def update_host(original_name, new_name, changes):
    """changes: {key: (old_value, new_value)} for fields the user actually changed."""
    if not changes and new_name == original_name:
        return
    lines = _read_lines()
    b = _find(lines, original_name)
    if b is None:
        raise ValueError(f"Host '{original_name}' no longer exists in {SSH_CONFIG}")
    if new_name != original_name and _find(lines, new_name):
        raise ValueError(f"A Host named '{new_name}' already exists.")

    start = b["start"]
    opts = _options(lines, b)
    eol = "\r\n" if lines[start].endswith("\r\n") else "\n"
    indent = opts[0][1] if opts else "    "
    last = opts[-1][0] if opts else start

    deletions, additions = [], []
    for key, (_old, new) in changes.items():
        hit = next((o for o in opts if o[2].lower() == key.lower()), None)
        if hit:
            i, ind, k, sep, _val = hit
            if new == "":
                deletions.append(i)
            else:
                lines[i] = f"{ind}{k}{sep}{new}{eol}"
        elif new:
            additions.append(f"{indent}{key} {new}{eol}")

    if new_name != original_name:
        m = _HOST_RE.match(lines[start].rstrip("\r\n"))
        lines[start] = f"{m.group(1)}{m.group(2)}{m.group(3)}{new_name}{eol}"

    if additions:
        if not lines[last].endswith("\n"):
            lines[last] += eol
        lines[last + 1:last + 1] = additions
    for i in sorted(deletions, reverse=True):
        del lines[i]
    _write(lines)


def delete_host(name):
    lines = _read_lines()
    b = _find(lines, name)
    if b is None:
        raise ValueError(f"Host '{name}' no longer exists in {SSH_CONFIG}")
    start, end = b["start"], b["end"]
    if end < len(lines) and not lines[end].strip():
        end += 1  # swallow one following blank line
    elif end >= len(lines) and start > 0 and not lines[start - 1].strip():
        start -= 1  # block was last in file: drop the blank line before it
    del lines[start:end]
    _write(lines)

#!/usr/bin/env python3
"""Studio's guest image import helper (vm-sessions kit, image_import_volume.rs).

Booted once on a short-lived server from a public cloud image, from the
config drive only, where the cloud's Glance refuses image uploads. It

1. pulls the guest containerDisk's layer from the registry by digest
   (the anonymous token flow, or a short-lived pull token the backend
   minted), checking the layer's SHA-256 and the disk's SHA-512 against the
   build's before a byte reaches the volume;
2. writes the disk, converted to raw, onto the volume attached as its second
   disk (its own qcow2 reader; qemu-img only for a feature it lacks),
   zero-fills the rest, and hashes the whole volume as Cinder will read it;
3. answers the backend's poll on the session port with its phase, progress
   and result, as the network probe does.

It holds no secret beyond the poll token (and a pull token the registry
expires), and Studio deletes the server when the import ends.
"""
import hashlib
import hmac
import json
import os
import re
import shutil
import struct
import subprocess
import tarfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

with open("/run/studio-import/config.json", encoding="utf-8") as f:
    CONFIG = json.load(f)
TOKEN = CONFIG["token"]
WORK = "/var/lib/studio-import"
CHUNK = 1 << 20
STATE = {"phase": "starting", "done": 0, "total": 0, "finished": False, "ok": False}
LOCK = threading.Lock()


class Failure(Exception):
    """A failure a retry does not mend."""


class Unsupported(Exception):
    """A qcow2 feature the built-in reader does not handle."""


def report(**fields):
    with LOCK:
        STATE.update(fields)


def advance(n):
    with LOCK:
        STATE["done"] += n


# ------------------------------------------------------------------ registry


def anonymous_token(header):
    scheme, _, rest = header.partition(" ")
    params = dict(re.findall(r'(\w+)="([^"]*)"', rest))
    if scheme.lower() != "bearer" or "realm" not in params:
        raise Failure("the registry refuses anonymous pulls (it asks for %s)" % (scheme or "nothing"))
    query = {"scope": params.get("scope") or "repository:%s:pull" % CONFIG["registry"]["repository"]}
    if "service" in params:
        query["service"] = params["service"]
    realm = params["realm"]
    url = realm + ("&" if "?" in realm else "?") + urllib.parse.urlencode(query)
    with urllib.request.urlopen(url, timeout=60) as r:
        body = json.load(r)
    token = body.get("token") or body.get("access_token")
    if not token:
        raise Failure("the registry's token service gave no token")
    return token


def open_layer():
    reg = CONFIG["registry"]
    url = "%s/v2/%s/blobs/%s" % (reg["base"], reg["repository"], reg["digest"])
    token = reg.get("token")
    for attempt in range(2):
        request = urllib.request.Request(url)
        if token:
            # Unredirected: a blob may redirect to a CDN, which must not get it.
            request.add_unredirected_header("Authorization", "Bearer " + token)
        try:
            return urllib.request.urlopen(request, timeout=120)
        except urllib.error.HTTPError as e:
            if e.code == 401 and attempt == 0 and not reg.get("token"):
                token = anonymous_token(e.headers.get("WWW-Authenticate", ""))
                continue
            if e.code in (401, 403, 404):
                raise Failure("the registry answered HTTP %d for the disk layer" % e.code)
            raise RuntimeError("the registry answered HTTP %d for the disk layer" % e.code)
    raise Failure("the registry refused the pull")


class Hashing:
    """The layer as it arrives, hashed and counted."""

    def __init__(self, raw):
        self.raw = raw
        self.sha256 = hashlib.sha256()

    def read(self, n=-1):
        data = self.raw.read(n if n and n > 0 else CHUNK)
        self.sha256.update(data)
        advance(len(data))
        return data


def pull(path):
    reg = CONFIG["registry"]
    report(phase="pulling the containerDisk", done=0, total=reg["size"])
    source = Hashing(open_layer())
    sha512 = hashlib.sha512()
    found = False
    with tarfile.open(fileobj=source, mode="r|*") as tar:
        for member in tar:
            name = member.name
            while name.startswith("./"):
                name = name[2:]
            if name.lstrip("/") != CONFIG["disk"] or not member.isfile():
                continue
            if found:
                raise Failure("the disk is in the layer twice")
            found = True
            src = tar.extractfile(member)
            with open(path, "wb") as out:
                while True:
                    data = src.read(CHUNK)
                    if not data:
                        break
                    sha512.update(data)
                    out.write(data)
    while source.read(CHUNK):
        pass
    if "sha256:" + source.sha256.hexdigest() != reg["digest"]:
        raise RuntimeError("the layer does not match its digest")
    if not found:
        raise Failure("the containerDisk holds no %s" % CONFIG["disk"])
    if sha512.hexdigest() != CONFIG["disk_sha512"]:
        raise Failure("the disk in the containerDisk does not match its recorded SHA-512")


# ------------------------------------------------------------------ qcow2


def qcow2_header(path):
    with open(path, "rb") as f:
        head = f.read(112)
    if len(head) < 72 or head[:4] != b"QFI\xfb":
        raise Failure("the disk is not a qcow2 image")
    (_, version, backing, _, cluster_bits, size, crypt, l1_size, l1_offset) = struct.unpack(
        ">IIQIIQIIQ", head[:48])
    if backing:
        raise Failure("the disk has a backing file")
    info = {"size": size, "cluster_bits": cluster_bits, "l1_size": l1_size,
            "l1_offset": l1_offset, "unsupported": None}
    if crypt:
        info["unsupported"] = "an encrypted disk"
    elif version not in (2, 3):
        info["unsupported"] = "qcow2 version %d" % version
    elif not 9 <= cluster_bits <= 21:
        info["unsupported"] = "a cluster size of 2^%d" % cluster_bits
    elif version == 3 and len(head) >= 104:
        incompatible = struct.unpack(">Q", head[72:80])[0]
        header_length = struct.unpack(">I", head[100:104])[0]
        # Bit 0 (dirty) leaves the data readable; bit 3 names the compression.
        if incompatible & ~0x9:
            info["unsupported"] = "qcow2 incompatible features %#x" % incompatible
        elif incompatible & 0x8 and header_length > 104 and head[104] != 0:
            info["unsupported"] = "compression other than zlib"
    return info


def qcow2_to_raw(path, info, dev):
    """Write the disk's guest view onto `dev`, every byte, zeros included."""
    size = info["size"]
    cluster_bits = info["cluster_bits"]
    cluster = 1 << cluster_bits
    per_l2 = cluster // 8
    offset_mask = 0x00FFFFFFFFFFFE00
    shift = 62 - (cluster_bits - 8)
    sectors_mask = (1 << (cluster_bits - 8)) - 1
    host_mask = (1 << shift) - 1
    zero = bytes(cluster)
    written = 0
    report(phase="writing the disk onto the volume", done=0, total=size)
    with open(path, "rb") as f:
        f.seek(info["l1_offset"])
        l1 = struct.unpack(">%dQ" % info["l1_size"], f.read(8 * info["l1_size"]))
        for l1_entry in l1:
            if written >= size:
                break
            l2_offset = l1_entry & offset_mask
            l2 = None
            if l2_offset:
                f.seek(l2_offset)
                l2 = struct.unpack(">%dQ" % per_l2, f.read(cluster))
            for i in range(per_l2):
                if written >= size:
                    break
                n = min(cluster, size - written)
                entry = l2[i] if l2 else 0
                if entry & (1 << 62):
                    host = entry & host_mask
                    length = (((entry >> shift) & sectors_mask) + 1) * 512 - (host & 511)
                    f.seek(host)
                    data = zlib.decompressobj(-12).decompress(f.read(length), cluster)
                    if len(data) < n:
                        raise Failure("a compressed cluster of the disk is damaged")
                elif entry & 1 or not entry & offset_mask:
                    data = zero
                else:
                    f.seek(entry & offset_mask)
                    data = f.read(cluster)
                    if len(data) < n:
                        raise Failure("a cluster of the disk lies past its end")
                dev.write(data[:n])
                written += n
                advance(n)
    while written < size:
        n = min(cluster, size - written)
        dev.write(zero[:n])
        written += n
        advance(n)


def qemu_img():
    tool = shutil.which("qemu-img")
    if tool:
        return tool
    report(phase="installing qemu-img", done=0, total=0)
    env = dict(os.environ, DEBIAN_FRONTEND="noninteractive")
    for commands in ([["apt-get", "-qq", "update"], ["apt-get", "-qq", "-y", "install", "qemu-utils"]],
                     [["dnf", "-q", "-y", "install", "qemu-img"]]):
        if not shutil.which(commands[0][0]):
            continue
        try:
            for command in commands:
                subprocess.run(command, check=True, env=env, timeout=600,
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        except (subprocess.SubprocessError, OSError):
            continue
        tool = shutil.which("qemu-img")
        if tool:
            return tool
    return None


# ------------------------------------------------------------------ volume


def disk_bytes(name):
    with open("/sys/block/%s/size" % name) as f:
        return int(f.read()) * 512


def partitioned(name):
    base = "/sys/block/" + name
    return any(os.path.exists(os.path.join(base, c, "partition")) for c in os.listdir(base))


def target_device():
    """The attached volume: by its serial (the volume id's first 20
    characters), else the one unpartitioned disk of its size."""
    wanted = "/dev/disk/by-id/virtio-" + CONFIG["volume_id"][:20]
    deadline = time.time() + 300
    while time.time() < deadline:
        if os.path.exists(wanted):
            return os.path.realpath(wanted)
        sized = [n for n in os.listdir("/sys/block")
                 if n.startswith(("vd", "sd", "xvd", "nvme"))
                 and disk_bytes(n) == CONFIG["volume_bytes"] and not partitioned(n)]
        if len(sized) == 1:
            return "/dev/" + sized[0]
        time.sleep(3)
    raise Failure("the volume to write is not attached to the helper VM")


def zero_fill(device, start, end):
    zero = bytes(4 * CHUNK)
    with open(device, "r+b", buffering=0) as dev:
        dev.seek(start)
        left = end - start
        while left:
            n = min(len(zero), left)
            dev.write(zero[:n])
            left -= n
        os.fsync(dev.fileno())


def hash_device(device, size):
    """The volume's SHA-512, read back past the page cache."""
    subprocess.run(["blockdev", "--flushbufs", device], check=False,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    report(phase="hashing the volume", done=0, total=size)
    fd = os.open(device, os.O_RDONLY)
    try:
        os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
        digest = hashlib.sha512()
        left = size
        while left:
            data = os.read(fd, min(4 * CHUNK, left))
            if not data:
                raise RuntimeError("the volume ended early")
            digest.update(data)
            left -= len(data)
            advance(len(data))
    finally:
        os.close(fd)
    return digest.hexdigest()


def work():
    os.makedirs(WORK, exist_ok=True)
    path = os.path.join(WORK, "session.qcow2")
    for attempt in range(3):
        try:
            pull(path)
            break
        except Failure:
            raise
        except Exception as e:  # noqa: BLE001 - the network may come up late
            if attempt == 2:
                raise
            report(phase="pulling again after %s: %s" % (type(e).__name__, e))
            time.sleep(15)
    info = qcow2_header(path)
    device = target_device()
    with open(device, "rb") as d:
        size = d.seek(0, os.SEEK_END)
    if size < info["size"]:
        raise Failure("the volume is smaller than the disk")
    if info["unsupported"] is None:
        converter = "built-in"
        with open(device, "r+b", buffering=4 * CHUNK) as dev:
            qcow2_to_raw(path, info, dev)
            dev.flush()
            os.fsync(dev.fileno())
    else:
        tool = qemu_img()
        if not tool:
            raise Failure("the disk uses %s, which needs qemu-img, and the helper VM could "
                          "not install it" % info["unsupported"])
        converter = "qemu-img"
        report(phase="writing the disk onto the volume with qemu-img", done=0, total=0)
        subprocess.run([tool, "convert", "-n", "-f", "qcow2", "-O", "raw", path, device],
                       check=True, timeout=4 * 3600)
    zero_fill(device, info["size"], size)
    os.remove(path)
    digest = hash_device(device, size)
    report(phase="done", finished=True, ok=True, raw_sha512=digest, raw_bytes=size,
           converter=converter)


def main():
    try:
        work()
    except Failure as e:
        report(phase="failed", finished=True, ok=False, permanent=True, error=str(e))
    except Exception as e:  # noqa: BLE001 - every failure is a result
        report(phase="failed", finished=True, ok=False, permanent=False,
               error="%s: %s" % (type(e).__name__, e))


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if not hmac.compare_digest(self.headers.get("X-Studio-Probe", ""), TOKEN):
            self.send_response(403)
            self.end_headers()
            return
        with LOCK:
            body = json.dumps(STATE).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


def power_off():
    subprocess.run(["systemctl", "poweroff"], check=False)
    os._exit(0)


threading.Thread(target=main, daemon=True).start()
# Studio deletes the server; should it not, the helper stops on its own.
threading.Timer(6 * 3600, power_off).start()
ThreadingHTTPServer(("0.0.0.0", CONFIG["port"]), Handler).serve_forever()

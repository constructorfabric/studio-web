#!/usr/bin/env python3
"""Studio's VM network readiness probe (vm-sessions kit, #1341).

Booted once on a short-lived server, from the config drive only. It listens
on the session port and answers the backend's poll with the source address
the backend's connection arrives from (the backend address the session
security group must admit) and the result of each outbound check: Studio's
gateway URL and each egress allow-list entry. It holds no secret beyond the
poll token, and Studio deletes the server when the check ends.
"""
import hmac
import json
import os
import socket
import struct
import threading
import time
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

with open("/run/studio-probe/config.json", encoding="utf-8") as f:
    CONFIG = json.load(f)
TOKEN = CONFIG["token"]
RESULTS = {}
LOCK = threading.Lock()
PENDING = [len(CONFIG["checks"])]


def tcp(host, port):
    with socket.create_connection((host, port), timeout=5):
        return "connected to %s:%d" % (host, port)


def dns(host, port):
    # A query for the root's NS records; any answer with our id is a reply.
    query = struct.pack(">HHHHHH", 0x5354, 0x0100, 1, 0, 0, 0) + b"\x00\x00\x02\x00\x01"
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        s.settimeout(5)
        s.sendto(query, (host, port))
        data, _ = s.recvfrom(4096)
        if data[:2] != query[:2]:
            raise OSError("unexpected answer")
        return "a DNS answer from %s:%d" % (host, port)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def http(url):
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect)
    try:
        with opener.open(url.rstrip("/") + "/", timeout=10) as r:
            return "HTTP %d from %s" % (r.status, url)
    except urllib.error.HTTPError as e:
        # Any HTTP answer means the path to Studio is open.
        return "HTTP %d from %s" % (e.code, url)


def attempt(check):
    kind = check["kind"]
    if kind == "http":
        return http(check["url"])
    if kind == "tcp":
        return tcp(check["host"], check["port"])
    if kind == "dns":
        return dns(check["host"], check["port"])
    raise ValueError("unknown check %s" % kind)


def run(check):
    result = {"ok": False, "detail": "not tried"}
    # The network may come up a little after the guest: try for about a minute.
    for _ in range(6):
        try:
            result = {"ok": True, "detail": attempt(check)}
            break
        except Exception as e:  # noqa: BLE001 - every failure is a result
            result = {"ok": False, "detail": "%s: %s" % (type(e).__name__, e)}
            time.sleep(5)
    with LOCK:
        RESULTS[check["id"]] = result
        PENDING[0] -= 1


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if not hmac.compare_digest(self.headers.get("X-Studio-Probe", ""), TOKEN):
            self.send_response(403)
            self.end_headers()
            return
        with LOCK:
            answer = {"source": self.client_address[0], "done": PENDING[0] == 0,
                      "results": dict(RESULTS)}
        body = json.dumps(answer).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


for item in CONFIG["checks"]:
    threading.Thread(target=run, args=(item,), daemon=True).start()
# Studio deletes the server; should it not, the probe stops on its own.
threading.Timer(1800, os._exit, args=(0,)).start()
ThreadingHTTPServer(("0.0.0.0", CONFIG["port"]), Handler).serve_forever()

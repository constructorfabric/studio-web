"""Receive one authenticated workspace assignment before the IDE owns this port."""
import base64
import json
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

from cryptography.exceptions import InvalidTag
from cryptography.hazmat.primitives.ciphers.aead import AESGCM


class Enrollment(BaseHTTPRequestHandler):
    def setup(self):
        super().setup()
        self.connection.settimeout(3)

    def log_message(self, *args):
        pass

    def do_GET(self):
        self.send_response_only(204 if self.path == "/standby" else 503)
        self.end_headers()

    def do_POST(self):
        if self.path != "/enroll":
            return self.send_error(404)
        try:
            length = int(self.headers.get("Content-Length", "0"))
            if not 28 < length <= 1024 * 1024:
                return self.send_error(413)
            data = self.rfile.read(length)
            plain = self.server.cipher.decrypt(data[-12:], data[:-12], None)
            config = json.loads(plain.decode().removeprefix("#cloud-config\n"))
            fields = {
                item["path"]: base64.b64decode(item["content"], validate=True)
                for item in config["write_files"]
            }
            for name in ("workspace-serial", "session.env"):
                Path(name).write_bytes(fields["/run/studio/" + name])
            if "/run/studio/new-volume" in fields:
                Path("new-volume").touch(mode=0o600)
        except (ValueError, KeyError, InvalidTag):
            return self.send_error(400)
        Path("enroll").unlink()
        self.server.assigned = True
        self.send_response_only(204)
        self.end_headers()


if __name__ == "__main__":
    with HTTPServer(("", int(Path("port").read_text())), Enrollment) as server:
        server.cipher = AESGCM(base64.b64decode(Path("enroll").read_bytes()))
        server.assigned = False
        while not server.assigned:
            server.handle_request()

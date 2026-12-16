"""One disposable private CA, one HTTPS reader and one mutual TLS reader."""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import ssl
import subprocess
import sys
import threading


def openssl(*args):
    subprocess.run(
        ["openssl", *args],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        check=True,
        timeout=15,
    )


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.headers.get("Authorization") != "Bearer inert-test":
            self.send_error(403)
            return
        if self.path == "/redirect":
            self.send_response(302)
            self.send_header("Content-Length", "0")
            self.send_header("Location", "/rest/api/2/myself")
            self.end_headers()
            return
        body = {"name": "test-user", "client": bool(self.connection.getpeercert())}
        if self.path == "/echo":
            body["echo"] = self.headers["Authorization"]
        self.send_response(200)
        self.send_header("Content-Length", str(len(json.dumps(body).encode())))
        self.end_headers()
        self.wfile.write(json.dumps(body).encode())

    def log_message(self, *args):
        pass


def serve(mutual):
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain("server.crt", "server.key")
    if mutual:
        context.load_verify_locations("ca.crt")
        context.verify_mode = ssl.CERT_REQUIRED
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.socket = context.wrap_socket(server.socket, server_side=True)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server.server_port


openssl(
    "req",
    "-new",
    "-x509",
    "-nodes",
    "-newkey",
    "rsa:2048",
    "-days",
    "1",
    "-subj",
    "/CN=Disposable",
    "-out",
    "ca.crt",
    "-keyout",
    "ca.key",
)
Path("ca.crt").chmod(0o600)
for key in ["server", "client"]:
    openssl(
        "req",
        "-new",
        "-nodes",
        "-newkey",
        "rsa:2048",
        "-subj",
        f"/CN={key}",
        "-out",
        key + ".csr",
        "-keyout",
        key + ".key",
    )
    Path("ext").write_text("subjectAltName=IP:127.0.0.1\nextendedKeyUsage=" + key + "Auth\n")
    openssl(
        "x509",
        "-req",
        "-days",
        "1",
        "-in",
        key + ".csr",
        "-CA",
        "ca.crt",
        "-CAkey",
        "ca.key",
        "-CAcreateserial",
        "-out",
        key + ".crt",
        "-extfile",
        "ext",
    )
options = ["-legacy"] if sys.platform == "linux" else []
openssl(
    "pkcs12",
    "-export",
    *options,
    "-inkey",
    "client.key",
    "-in",
    "client.crt",
    "-out",
    "client.p12",
    "-passout",
    "pass:test-only",
)
print(serve(False), serve(True), flush=True)
sys.stdin.readline()

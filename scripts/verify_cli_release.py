"""Measure a packaged CLI and exercise its actual TLS transport without internet access."""

import argparse
import json
import os
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import shutil
import ssl
import subprocess
import tempfile
import threading
import time


MANIFEST = {"format": 3, "entries": ["top.sp"], "files": {"top.sp": {}}}
NETLIST = b"* test circuit\nR1 a 0 1k\n.end\n"


def certificates(directory):
    openssl = shutil.which("openssl")
    if not openssl and os.name == "nt":
        openssl = Path(os.environ["ProgramFiles"]) / "Git/usr/bin/openssl.exe"
    if not openssl:
        raise RuntimeError("OpenSSL is required for the local TLS check")

    def run(*args):
        subprocess.run([openssl, *args], cwd=directory, check=True, stderr=subprocess.PIPE, timeout=30)

    config = directory / "openssl.cnf"
    config.write_text("""[req]
distinguished_name=dn
prompt=no
[dn]
CN=localhost
[ca]
basicConstraints=critical,CA:TRUE
keyUsage=critical,keyCertSign
subjectKeyIdentifier=hash
[server]
basicConstraints=critical,CA:FALSE
extendedKeyUsage=serverAuth
subjectAltName=IP:127.0.0.1
authorityKeyIdentifier=keyid
""", encoding="ascii")
    req = ("req", "-config", config.name, "-new", "-newkey", "rsa:2048", "-nodes")
    run(*req, "-x509", "-days", "1", "-extensions", "ca", "-subj", "/CN=Temporary test CA",
        "-keyout", "ca.key", "-out", "ca.pem")
    run(*req, "-keyout", "server.key", "-out", "server.csr")
    run("x509", "-req", "-in", "server.csr", "-days", "1", "-CA", "ca.pem", "-CAkey", "ca.key",
        "-set_serial", "2", "-extfile", config.name, "-extensions", "server", "-out", "server.pem")


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        data = {"/project.json": json.dumps(MANIFEST).encode(), "/top.sp": NETLIST}.get(self.path)
        if data is None:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def verify(exe, directory):
    env = os.environ.copy()
    env.pop("SSL_CERT_FILE", None)
    env.pop("RNL_ALLOW_LOOPBACK_HTTP", None)

    def check(*args):
        return subprocess.run([exe, "check", "--manifest", *args], cwd=directory, env=env,
                              capture_output=True, text=True, timeout=30)

    (directory / "project.json").write_text(json.dumps(MANIFEST), encoding="ascii")
    (directory / "top.sp").write_bytes(NETLIST)
    start = time.perf_counter()
    local = check("project.json")
    elapsed = time.perf_counter() - start
    if local.returncode:
        raise RuntimeError(local.stdout + local.stderr)
    print(f"Local Format 3 check including process startup: {elapsed * 1000:.2f} ms")

    certificates(directory)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(directory / "server.pem", directory / "server.key")
    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        server.socket = context.wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            url = f"https://127.0.0.1:{server.server_port}/project.json"
            env["RNL_ALLOW_LOOPBACK_HTTP"] = "1"
            untrusted = check(url, "--allow-network")
            if untrusted.returncode != 2 or "UnknownIssuer" not in untrusted.stderr:
                raise RuntimeError(f"Expected an untrusted certificate. {untrusted.stderr}")
            env["SSL_CERT_FILE"] = str(directory / "ca.pem")
            trusted = check(url, "--allow-network")
            if trusted.returncode or trusted.stdout != local.stdout:
                raise RuntimeError(trusted.stdout + trusted.stderr)
            print("TLS rejected the unknown issuer and accepted the explicit test root.")
        finally:
            server.shutdown()
            thread.join()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("assets", type=Path)
    args = parser.parse_args()
    archive, = (p for p in args.assets.glob("rnl-*") if p.name.endswith((".zip", ".tar.gz")))
    print(f"{args.exe.name}: {args.exe.stat().st_size} bytes, {archive.name}: {archive.stat().st_size} bytes")
    with tempfile.TemporaryDirectory() as tmp:
        verify(args.exe.resolve(), Path(tmp))


if __name__ == "__main__":
    main()

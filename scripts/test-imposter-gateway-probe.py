#!/usr/bin/env python3
"""Verify Lair-signed native admission and restart on a disposable loopback gateway."""
import argparse
import asyncio
from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import secrets
import socket
import ssl
import sqlite3
import subprocess
from threading import Thread
import tempfile
import time
import urllib.error
import urllib.request


def free_local_port():
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


@contextmanager
def gateway(binary, root, dna, secret, port, attempt):
    base = f"http://127.0.0.1:{port}"
    # Use a deliberately closed, disposable loopback bootstrap address.
    boot = f"https://127.0.0.1:{free_local_port()}"
    variables = {key: value for key, value in os.environ.items() if not key.startswith("H2HC_LINKER_")}
    variables = {
        **variables,
        "H2HC_LINKER_BOOTSTRAP_URL": boot,
        "H2HC_LINKER_ADMIN_SECRET": secret,
        "H2HC_LINKER_LOCAL_AUTHORITY_FALLBACK": "false",
        "H2HC_LINKER_NATIVE_DNA": dna,
        "H2HC_LINKER_NATIVE_DATA_DIR": str(root / "custody"),
        "H2HC_LINKER_SESSION_STORE": f"sqlite://{root / 'sessions.db'}",
        "H2HC_LINKER_KEY_FILE": str(root / "linker.ed25519"),
        "RUST_LOG": "info",
        "NO_COLOR": "1",
    }
    log = root / f"gateway-{attempt}.log"
    with log.open("wb") as output:
        process = subprocess.Popen(
            [binary, "--address", "127.0.0.1", "--port", str(port)],
            cwd=root, env=variables, stdout=output, stderr=subprocess.STDOUT,
        )
        try:
            for _ in range(120):
                if process.poll() is not None:
                    raise RuntimeError(log.read_text())
                try:
                    with urllib.request.urlopen(base + "/health", timeout=1) as response:
                        if response.status == 200:
                            break
                except urllib.error.URLError:
                    time.sleep(0.1)
            else:
                raise RuntimeError("disposable gateway health check timed out")
            key = re.search(r"pubkey=([A-Za-z0-9+/]{43}=)", log.read_text())
            if key is None:
                raise RuntimeError("gateway did not report its public receipt key")
            yield base + "/admin/agents", key[1], log
        finally:
            process.terminate()
            try:
                process.wait(timeout=12)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()



@contextmanager
def tls_frontend(root, gateway_port):
    """Forward standard verified WSS to the disposable loopback gateway."""
    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=root, check=True, capture_output=True, timeout=15)

    openssl("req", "-new", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
            "-nodes", "-subj", "/CN=Imposter disposable CA", "-days", "1", "-keyout", "ca.key",
            "-out", "ca.pem", "-addext", "basicConstraints=critical,CA:TRUE")
    openssl("req", "-new", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes",
            "-subj", "/CN=localhost", "-keyout", "frontend.key", "-out", "frontend.csr")
    (root / "leaf.ext").write_text("subjectAltName=DNS:localhost\nextendedKeyUsage=serverAuth\n")
    openssl("x509", "-req", "-in", "frontend.csr", "-CA", "ca.pem", "-CAkey", "ca.key",
            "-CAcreateserial", "-days", "1", "-extfile", "leaf.ext", "-out", "frontend.pem")
    openssl("x509", "-in", "ca.pem", "-outform", "DER", "-out", "ca.der")

    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(root / "frontend.pem", root / "frontend.key")

    async def relay(source, destination):
        while chunk := await source.read(16_384):
            destination.write(chunk)
            await destination.drain()

    async def forward(reader, writer):
        upstream_writer = None
        try:
            upstream_reader, upstream_writer = await asyncio.open_connection("127.0.0.1", gateway_port)
            tasks = [asyncio.create_task(relay(reader, upstream_writer)),
                     asyncio.create_task(relay(upstream_reader, writer))]
            _, pending = await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
            for task in pending:
                task.cancel()
            await asyncio.gather(*tasks, return_exceptions=True)
        finally:
            writer.close()
            if upstream_writer is not None:
                upstream_writer.close()

    loop = asyncio.new_event_loop()
    server = loop.run_until_complete(asyncio.start_server(forward, "127.0.0.1", 0, ssl=context))
    thread = Thread(target=loop.run_forever, daemon=True)
    thread.start()
    try:
        endpoint = server.sockets[0].getsockname()[1]
        yield f"wss://localhost:{endpoint}/conductor/v1", root / "ca.der"
    finally:
        async def shutdown():
            server.close()
            await server.wait_closed()
            pending = asyncio.all_tasks() - {asyncio.current_task()}
            for task in pending:
                task.cancel()
            await asyncio.gather(*pending, return_exceptions=True)
        asyncio.run_coroutine_threadsafe(shutdown(), loop).result(timeout=10)
        loop.call_soon_threadsafe(loop.stop)
        thread.join(timeout=10)
        loop.close()

def admit(admin, secret, agent):
    request = urllib.request.Request(
        admin, method="POST", headers={
            "Authorization": f"Bearer {secret}",
            "Content-Type": "application/json",
        },
        data=json.dumps({
            "agent_pubkey": agent,
            "capabilities": ["native_conductor", "dht_read", "dht_write"],
        }).encode(),
    )
    with urllib.request.urlopen(request, timeout=4) as response:
        if response.status not in (200, 204):
            raise RuntimeError(f"fixture admission returned {response.status}")


def run(probe, linker, release, root, verified_tls=False):
    deployment = release / "frontend/deployment.json"
    manifest = json.loads(deployment.read_bytes())
    dna = manifest["dna_hash"]
    secret = secrets.token_hex(32)
    passphrase = root / "lair-passphrase"
    with open(passphrase, "xb", opener=lambda path, flags: os.open(path, flags, 0o600)) as stream:
        stream.write(secrets.token_bytes(48))
    command = [
        probe, root / "conductor", passphrase,
        release / "frontend/imposter-browser-poc.happ", deployment,
    ]
    port = free_local_port()
    url = f"ws://127.0.0.1:{port}/conductor/v1"

    def call(name, *options, should_fail=False, trust_anchor=None):
        environment = os.environ.copy()
        environment.pop("IMPOSTER_GATEWAY_CA_DER", None)
        if trust_anchor:
            environment["IMPOSTER_GATEWAY_CA_DER"] = str(trust_anchor)
        result = subprocess.run([*command, *options], env=environment, capture_output=True, text=True, timeout=110)
        (root / f"{name}.stderr.log").write_text(result.stderr)
        if should_fail:
            if result.returncode == 0 or "register the exact native cell" not in result.stderr:
                raise RuntimeError(f"{name} did not fail closed: {result.stderr}")
            return None
        if result.returncode != 0:
            raise RuntimeError(f"{name} failed: {result.stderr}")
        status, = (json.loads(line) for line in result.stdout.splitlines() if line.startswith("{"))
        if not all(
            status["runtime"][key] == manifest[expected]
            for key, expected in (("dna", "dna_hash"), ("host", "host_agent_pub_key"), ("network_seed", "network_seed"))
        ):
            raise RuntimeError(f"{name} resolved a different deployment")
        return status

    initial = call("install")
    agent = initial["runtime"]["agent"]
    if agent == manifest["host_agent_pub_key"]:
        raise RuntimeError("guest unexpectedly equals host")
    with gateway(linker, root, dna, secret, port, "first") as (admin, key, log):
        call("unadmitted", "--gateway-loopback", url, key, should_fail=True)
        admit(admin, secret, agent)
        first = call("admitted", "--gateway-loopback", url, key)
        if "authenticated native cell registered" not in log.read_text():
            raise RuntimeError("gateway did not record registration")
        if verified_tls:
            with tls_frontend(root, port) as (wss, ca):
                call("unknown_ca", "--gateway", wss, key, should_fail=True)
                call("wrong_certificate_name", "--gateway", wss.replace("localhost", "127.0.0.1"), key,
                     should_fail=True, trust_anchor=ca)
                encrypted = call("verified_tls", "--gateway", wss, key, trust_anchor=ca)
                if encrypted["gateway_admission"] != "passed" or encrypted["runtime"]["agent"] != agent:
                    raise RuntimeError("verified WSS admission did not recover the same identity")
    with gateway(linker, root, dna, secret, port, "restart") as (_, saved_key, log):
        if saved_key != key:
            raise RuntimeError("gateway identity changed across restart")
        restarted = call("restarted", "--gateway-loopback", url, key)
        if "authenticated native cell registered" not in log.read_text():
            raise RuntimeError("restarted gateway did not record registration")
    for report in (first, restarted):
        if report["gateway_admission"] != "passed" or not report["runtime"]["resumed"] or report["runtime"]["agent"] != agent:
            raise RuntimeError("native admission or identity recovery failed")
    with sqlite3.connect(root / "custody/conductor-link.sqlite3") as db:
        receipts, = db.execute("SELECT count(*) FROM acceptance_log").fetchone()
    local_receipts = len(list((root / "conductor/imposter-custody-receipts").glob("*.json")))
    return {
        "deployment_dna": dna,
        "gateway_registration_after_restart": restarted,
        "gateway_registration_before_restart": first,
        "unadmitted_rejected": True,
        "gateway_custody_receipts": receipts,
        "conductor_verified_custody_receipts": local_receipts,
        "verified_tls_and_certificate_rejection": "passed" if verified_tls else "skipped",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--probe", type=Path, required=True)
    parser.add_argument("--linker", type=Path, required=True)
    parser.add_argument("--release", type=Path, required=True)
    parser.add_argument("--verified-tls", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="imposter-gateway-probe-") as tmp:
        result = run(args.probe.resolve(), args.linker.resolve(), args.release.resolve(), Path(tmp), args.verified_tls)
    print(json.dumps(result, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()

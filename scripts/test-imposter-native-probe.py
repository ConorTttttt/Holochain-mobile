#!/usr/bin/env python3
"""Exercise the exact Imposter hApp in independent, disposable native data directories."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time


def require(condition, message):
    if not condition:
        raise ValueError(message)


def run_suite(probe, release):
    manifest = release / "frontend/deployment.json"
    happ = release / "frontend/imposter-browser-poc.happ"
    deployment = json.loads(manifest.read_bytes())
    evidence = {}
    with tempfile.TemporaryDirectory(prefix="imposter-probe-") as directory:
        root = Path(directory)
        data = root / "conductor"
        secret = root / "lair-passphrase"
        other_secret = root / "other-passphrase"
        for file in (secret, other_secret):
            file.touch(mode=0o600, exist_ok=False)
            file.write_bytes(os.urandom(48))

        def probe_once(name, conductor=data, passphrase=secret, bundle=happ, settings=manifest, expected_error=None):
            started = time.monotonic()
            result = subprocess.run(
                [probe, conductor, passphrase, bundle, settings],
                capture_output=True, text=True, timeout=60,
            )
            evidence[name] = {"seconds": round(time.monotonic() - started, 3)}
            if expected_error:
                require(
                    result.returncode and expected_error in result.stderr,
                    f"{name} did not fail closed as expected: {result.stderr}",
                )
                evidence[name]["result"] = expected_error
                return None
            require(result.returncode == 0, f"{name}: {result.stderr}")
            status, = (json.loads(line) for line in result.stdout.splitlines() if line.startswith("{"))
            require(status["local_wasm_ping"] == "passed", "Local Wasm ping did not pass")
            require(status["get_game_state"] == "skipped", "Expected an offline probe")
            runtime = status["runtime"]
            for key, expected in (
                ("dna", deployment["dna_hash"]),
                ("host", deployment["host_agent_pub_key"]),
                ("network_seed", deployment["network_seed"]),
            ):
                require(runtime[key] == expected, f"Installed {key} differs")
            evidence[name].update(status)
            return runtime

        first = probe_once("first")
        resumed = probe_once("resumed")
        independent = probe_once("independent", root / "other", other_secret)
        require(not first["resumed"] and resumed["resumed"], "Unexpected resume status")
        require(first["agent"] == resumed["agent"], "Agent changed across processes")
        require(
            len({first["agent"], independent["agent"], first["host"]}) == 3,
            "Expected two independent guests and a distinct host",
        )
        tampered = root / "tampered.happ"
        tampered.write_bytes(happ.read_bytes() + b"x")
        rejected = root / "rejected"
        probe_once("tampered_bundle", rejected, bundle=tampered, expected_error="checksum differs")
        require(not rejected.exists(), "Invalid input created conductor data")
        wrong_host = root / "wrong-host.json"
        wrong_host.write_text(json.dumps({**deployment, "host_agent_pub_key": independent["agent"]}))
        probe_once("wrong_host", rejected, settings=wrong_host, expected_error="network seed does not bind")
        wrong_seed = root / "wrong-seed.json"
        wrong_seed.write_text(json.dumps({**deployment, "network_seed": deployment["network_seed"] + "a"}))
        probe_once("wrong_seed", rejected, settings=wrong_seed, expected_error="resolved DNA or network seed differs")
        require(not rejected.exists(), "Mismatched deployment created conductor data")
        probe_once("wrong_secret", passphrase=other_secret, expected_error="start native Wasmi conductor and Lair")
        identity = data / "imposter-identity.json"
        preserved = root / "preserved-identity.json"
        identity.rename(preserved)
        probe_once("missing_identity", expected_error="identity file missing in existing conductor data")
        require(not identity.exists(), "Probe generated a replacement identity")
        preserved.rename(identity)
        require(probe_once("recovered")["agent"] == first["agent"], "Saved identity was replaced")
    return evidence


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release", type=Path)
    parser.add_argument(
        "--probe", type=Path,
        default=Path(__file__).resolve().parents[1] / "target/debug/imposter-native-probe",
    )
    args = parser.parse_args()
    try:
        evidence = run_suite(args.probe.resolve(), args.release.resolve())
    except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"{error}\n")
    print(json.dumps(evidence, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()

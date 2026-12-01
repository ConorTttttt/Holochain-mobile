#!/usr/bin/env python3
"""Verify the public Imposter probe status across a force-stop on a disposable AVD or an explicitly selected Galaxy S23."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import time
import xml.etree.ElementTree as ET

PACKAGE = "dev.holochain.imposter.mobile"
AVD_NAME = "Imposter_API35"
STATUS = re.compile(
    r"(Created|Restored) agent\s+(uhCAk[A-Za-z0-9_-]{48})\s+"
    r"DNA\s+(uhC0k[A-Za-z0-9_-]{48})\s+Host\s+(uhCAk[A-Za-z0-9_-]{48})"
)
UI_PATH = "/data/local/tmp/imposter-probe-window.xml"


def run_suite(adb, serial, apk, deployment, physical_device=False):
    def run(*args, timeout=45):
        return subprocess.check_output([adb, "-s", serial, *args], timeout=timeout, text=True)

    simulated = run("shell", "getprop", "ro.kernel.qemu").strip() == "1"
    model = run("shell", "getprop", "ro.product.model").strip()
    if physical_device:
        if simulated or not re.fullmatch(r"SM-S91[168][A-Z0-9/]*", model):
            raise ValueError("Explicitly select a physical Galaxy S23 series device")
        abi_list = run("shell", "getprop", "ro.product.cpu.abilist").strip().split(",")
        if "arm64-v8a" not in abi_list:
            raise ValueError("The device did not report arm64-v8a")
    else:
        if not re.fullmatch(r"emulator-\d+", serial) or not simulated:
            raise ValueError("Explicitly select the disposable Imposter emulator")
        if run("emu", "avd", "name").splitlines()[0].strip() != AVD_NAME:
            raise ValueError(f"Use the dedicated {AVD_NAME} AVD")

    run("install", "-r", apk, timeout=120)

    def launch_and_wait():
        run("shell", "am", "force-stop", PACKAGE)
        run("shell", "am", "start", "-W", "-n", f"{PACKAGE}/.MainActivity")
        started = time.monotonic()
        while time.monotonic() - started < 120:
            run("shell", "uiautomator", "dump", UI_PATH)
            layout = ET.fromstring(run("exec-out", "cat", UI_PATH))
            for node in layout.iter("node"):
                message = node.get("text", "")
                match = STATUS.search(message)
                if "Local Wasmi ping passed" in message and match:
                    state, agent, dna, host = match.groups()
                    if dna != deployment["dna_hash"] or host != deployment["host_agent_pub_key"] or host == agent:
                        raise ValueError("Expected the fixture DNA, host and independent guest identity")
                    return {"state": state, "agent": agent, "dna": dna, "host": host}
            time.sleep(1)
        raise TimeoutError("The Imposter probe never reported successful local Wasm execution")

    first = launch_and_wait()
    resumed = launch_and_wait()
    if resumed["state"] != "Restored" or resumed["agent"] != first["agent"]:
        raise ValueError("The same Android identity must survive force-stop and relaunch")
    return {"serial": serial, "model": model, "physical_device": physical_device, "first": first, "resumed": resumed}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", required=True)
    parser.add_argument("--physical-device", action="store_true", help="Allow a directly selected Galaxy S23")
    parser.add_argument("--apk", required=True, type=Path)
    parser.add_argument("--deployment", required=True, type=Path)
    args = parser.parse_args()
    sdk = Path(os.getenv("ANDROID_HOME") or os.getenv("ANDROID_SDK_ROOT") or Path.home() / "Android/Sdk")
    try:
        evidence = run_suite(
            sdk / "platform-tools/adb", args.serial, args.apk.resolve(),
            json.loads(args.deployment.read_bytes()), args.physical_device,
        )
    except (OSError, ValueError, TimeoutError, subprocess.SubprocessError) as error:
        parser.exit(1, f"{error}\n")
    print(json.dumps(evidence, indent=2))


if __name__ == "__main__":
    main()

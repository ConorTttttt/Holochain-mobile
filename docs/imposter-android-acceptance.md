# Imposter Android acceptance

## Verified release inputs

Use the disposable browser acceptance fixture from GitHub Actions artifact `15336628212`. The fixture is host-bound to an ephemeral CI identity. It supports local bundle compatibility checks. A live mixed-client test needs a newly enrolled browser host and the exact associated bundle on every participant.

| Check | Result |
| --- | --- |
| Release archive SHA-256 | `fbb9b08d5b41fdea49d23dc2a4194fa8d9f8a1f31e2ed4dca1670b11ef58f561` |
| Extracted `fixture/release-manifest.json` SHA-256 | `9754129b187281cac0bec30f2daedd3c8c4a37836fc902b2e86c647d468264e3` |
| Exact hApp SHA-256 | `9b6f06305fbaf10714c7d6cc340eb2b66e55108b2173775cf170c49010135e83` |
| Native DNA hash | `uhC0kV8jPGzVaSfbb91Ak_m8sYfUbMxXXvLClSjpH7gdeAZ2Fdv6c` |
| Host agent | `uhCAkJqn-bgYamyofw6DL9yEgT0EA3-iNFAzyX3p4-nanOM8hs4FA` |
| Network seed | `g1.uhCAkJqn-bgYamyofw6DL9yEgT0EA3-iNFAzyX3p4-nanOM8hs4FA.1655554a51d87f1855086f28b58d8475` |
| Archive and fixture file inventories | Both `SHA256SUMS` checks passed. The embedded DNA matched the standalone bundle, and both Wasm hashes matched the release record. |
| Reviewed gateway, authenticated mode on numeric loopback | `/health` returned 200. A WebSocket upgrade returned 101 on `/ws` and 404 on `/conductor/v1`. Reapplying the review patch reproduced source tree `1d51b4dcecbcbf580d1c220f1b383fa3479c41d5`. |
| Browser cryptography control | The pinned Node 22.22.0 passed all 13 tests in the canonical, native-role and private-role vector suites on gameplay commit `8dc851e`. |
| Release input rejection | The verifier refused a modified hApp and a modified release manifest. |

[Browser acceptance artifact](https://github.com/ConorTttttt/imposter-holochain/actions/runs/46326383506/artifacts/15336628212) · [Release record](https://github.com/ConorTttttt/imposter-holochain/blob/0f3a92d458ebc87526a5e17b7b9d4c2cba950585/release/browser-alpha/private-alpha-1.json)

## Local native probe

Build with the mobile project's locked, patched dependencies. Run with a new app-private data path and secret per fixture identity.

```sh
REL=/absolute/path/to/extracted/fixture
MANIFEST_SHA=9754129b187281cac0bec30f2daedd3c8c4a37836fc902b2e86c647d468264e3
python3 scripts/verify-imposter-apk.py --release "$REL" --manifest-sha256 "$MANIFEST_SHA"
bash scripts/vendor-holochain.sh
cargo build --locked -p imposter-android-native --bin imposter-native-probe

python3 scripts/test-imposter-native-probe.py "$REL"
```

The probe calls the pinned game's local `game.ping` through the Holochain conductor. This checks Wasm execution independently of the transport. For a network test with the prototype linker, the CLI also accepts a numeric loopback `ws://…/conductor/v1` URL and its pinned public key. That mode additionally attempts a `get_game_state` read. Run it with disposable local services only.

Linux x86-64 acceptance passed with Rust 1.96.1 and the locked Wasmi build. The exact hApp installed and ran its released coordinator and integrity Wasm. The first process completed in 11.926 s and the resumed process in 8.167 s, including the local call and shutdown. These are Linux probe measurements.

- The first and resumed processes reported `uhCAkmBlO4_cN0DSAu9kChkK4Sa9gv-z8w7iDjoBV0Vhv8ioTyl3p`. The second fixture produced `uhCAkhDihHOFjNAHYq1dPMzZ4gIeZPjh6nb92GbIDepQAP2vUsKUj`. Both reported the exact fixture DNA, seed and independent host.
- The tampered bundle was rejected before creating conductor data. A wrong passphrase was rejected by the Lair startup path. With identity metadata withheld, startup refused to generate a replacement. Restoring the original metadata recovered the same agent and passed the local Wasm call again.
- The expanded suite also rejected a mismatched host binding and a different network seed before creating conductor state.
- A disposable bundle with a byte-different coordinator and the same DNA was refused the legacy grant even after recomputing the fixture checksum. This exercised the coordinator Wasm hash guard independently of bundle checksum validation.
- Earlier attempts are recorded in the architecture notes. The initial host rejected the 0.7.0 grant layout. A create-side translation alone still failed inline validation. The verified candidate translates the pinned guest ABI in both directions.

## Android probe

Use NDK r27c, API 26 for JNI, SDK Platform 35, Build Tools 35.0.0 and Gradle 8.9. Compile serially. On a systemd development host, run the build in its own scope with `MemoryHigh=3G`, `MemoryMax=4G` and `MemorySwapMax=0` while emulator workloads are idle.

```sh
rustup target add x86_64-linux-android
ANDROID_ABIS=x86_64 bash scripts/build-imposter-apk.sh "$REL" "$MANIFEST_SHA"
```

The x86-64 debug APK built successfully with Rust 1.96.1, OpenJDK 21.0.13 and the Android tools above. This resource-limited probe build used `CARGO_PROFILE_RELEASE_OPT_LEVEL=0` and `CARGO_PROFILE_RELEASE_STRIP=symbols`. It is **106,776,005 bytes** with SHA-256 `272ad8a67b862b33bd84412e5763d4b0c026c455a48298c83beca69f59157e69`. The verifier checked the app ID and launcher, exact packaged deployment and hApp bytes, x86-64 JNI library, 16 KiB ELF and APK alignment, and the APK v2 signature. The Android library exports the launcher bridge and depends only on the Android system libraries libc, libdl, liblog and libm.

For ARM64 use `rustup target add aarch64-linux-android` and `ANDROID_ABIS=arm64-v8a`. With a disposable `Imposter_API35` emulator, select its serial and run the probe acceptance script. It installs with `adb install -r` and confirms the public agent, DNA and local Wasm ping before and after a force-stop. It preserves app data between launches.

```sh
python3 scripts/emulator/test-imposter-probe.py --serial emulator-5554 \
  --apk android/imposter-mobile/app/build/outputs/apk/debug/app-debug.apk \
  --deployment "$REL/frontend/deployment.json"
```

Android launch and force-stop acceptance are still pending. The host has no `/dev/kvm` or exposed `vmx`/ `svm` flags. Emulator 37.3.10 reported an unavailable accelerator. Its software mode failed the API 35 AVD's initial disk check on the workspace filesystem. A disposable AVD on shared memory passed the initial check, then reported that creation of the userdata partition needed 7,372.80 MB against 4,984.08 MB available. Both attempts stopped before Android boot.

## Remaining integration gates

| Gate | Required evidence |
| --- | --- |
| Authenticated native network | Additive gateway candidate, signed admission and reconnect, browser-hosted Lobby lookup and exact join, authoritative roster agreement and a second native write after restart. Local disconnect preserves the seat on the pinned release. |
| Encrypted roles | Native public vector execution, genuine browser host and browser/Android guests, common RoleCommit, local HPKE proof, tampering and replay rejection, epoch rotation and revocation. |
| Complete games | Three and four players, multiple independent Android instances, consecutive games, network loss, gateway restart and suspend/resume. All clients agree on the native terminal result. |
| Voice and performance | Decode audio with increasing RTP counters on both direct ICE and forced TURN. Measure APK size, install and startup, idle and active RSS/CPU, zome/lobby/movement latency, frame rate, traffic, voice overhead and suspend recovery. Measure battery on physical hardware. |

Original desktop interoperability has its own PeerKit and role protocol gates.

## Phase 2 verification commands

The candidate gateway is built by applying the reviewed patch and then the separate native overlay. The candidate source tree is `1f4b637d45fed4b8b89e1be68843dd6bd186ff5d`, based on reviewed tree `1d51b4dcecbcbf580d1c220f1b383fa3479c41d5` at upstream `cab242d32c988fe5e4e9fd06ebc82ed043541aa2`. The existing release artifact and browser pins are unchanged. [Separate gateway review branch](https://github.com/ConorTttttt/imposter-holochain/tree/feat/imposter-android-gateway)

```sh
cargo +1.96.1 build --locked -p imposter-android-native --bin imposter-native-probe
python3 scripts/test-imposter-gateway-probe.py \
  --probe target/debug/imposter-native-probe \
  --linker /absolute/path/to/candidate/target/debug/h2hc-linker \
  --release "$REL" --verified-tls
```

This loopback test uses the exact published hApp and creates isolated gateway databases and an independent Lair guest. It records the gateway's native registration and the conductor's explicit Join acknowledgement. It uses a closed loopback bootstrap endpoint, so this fixture does not exercise DHT authorities or a browser-hosted Lobby. The optional WSS check terminates TLS at a local fixture proxy, rejects an unknown CA and wrong certificate name, and uses an explicit DER trust anchor for the valid case.

For a mixed-client run, launch the existing Imposter authorities, relay and the genuine HWC host using the same verified fixture. Obtain the host's native Lobby action and code. Preinstall the archived hApp in the native probe offline, then admit only the probe's public agent key through the private gateway. Use a trusted WSS endpoint and the public receipt key printed by the gateway. For the reviewed fixture’s private TLS proxy, set `IMPOSTER_GATEWAY_CA_DER` to its separately verified CA certificate in DER format. The probe still checks the server certificate chain and hostname.

```sh
target/debug/imposter-native-probe "$GUEST_DATA" "$GUEST_PASSPHRASE" \
  "$REL/frontend/imposter-browser-poc.happ" "$REL/frontend/deployment.json" \
  --gateway "$NATIVE_WSS_URL" "$LINKER_PUBLIC_KEY" \
  "$LOBBY_ACTION" "$LOBBY_CODE" "Linux guest"
```

Compare the probe's `lobby`, `seats` and `join_action` with the browser host's separate `get_authoritative_game_view` query. Record both client results with the exact deployment DNA. Process shutdown closes the network session and leaves the native seat record intact. Repeat with the same data and passphrase and a new browser-hosted Lobby when it is available.

### Galaxy S23 diagnostic

Select the physical device explicitly with `adb devices -l`. Keep the same APK signer when updating an installed probe. The following script checks the target model and ARM64 ABI, uses `adb install -r`, and verifies the fixture DNA, host and persistent identity after force-stop.

```sh
rustup target add aarch64-linux-android --toolchain 1.96.1
ANDROID_ABIS=arm64-v8a CARGO_PROFILE_RELEASE_OPT_LEVEL=0 \
  CARGO_PROFILE_RELEASE_STRIP=symbols IMPOSTER_APK_BUILD_DIR="$PWD/target/imposter-arm64" \
  bash scripts/build-imposter-apk.sh "$REL" "$MANIFEST_SHA"

python3 scripts/emulator/test-imposter-probe.py --physical-device --serial "$SERIAL" \
  --apk target/imposter-arm64/outputs/apk/debug/app-debug.apk \
  --deployment "$REL/frontend/deployment.json"

PID=$(adb -s "$SERIAL" shell pidof dev.holochain.imposter.mobile | tr -d '\r')
adb -s "$SERIAL" logcat -d --pid="$PID" > imposter-s23-startup.log
```

Use a dedicated fixture installation. The probe's Android activity exercises local Wasmi and app-private Lair identity. The Linux gateway probe and Android runtime are independent gates.

## Phase 2 recorded results

The native source tested on Linux is `11552154cbaaf2666e985ccd64f262c1e4207725`. The gateway source is `0e88ab60521414374378e8238e7652131da3d3b3`. The reviewed public overlay is Imposter commit `8954a47e305952272ff15a7391489f26b0efc058`. The release manifest and hApp SHA-256 values remain those in the first table.

| Evidence | Result |
| --- | --- |
| Reviewed gateway regression and native route tests | `cargo +1.96.1 test --lib -j 1` passed 207 tests, including real WebSocket rejection of an unadmitted agent, an existing browser-only admission, wrong DNA, forged and replayed proofs, unauthorized writes, remote calls, signals and registrations after revocation. An expired signed challenge was rejected separately. |
| Linux x86-64 Lair and WSS | The exact original hApp executed locally under 0.7.1 Wasmi. The unadmitted conductor was rejected. The gateway and conductor reported successful registration of the exact DNA before and after restart. The independent guest remained `uhCAkK8URgz2GwnLd6jogv96E41cRHzKoeersBjg_uQ93kQlj941v`. With a dedicated CA and matching hostname, native WSS admission passed. The unknown CA and wrong hostname controls failed closed. |
| Signed custody | The gateway retained six custody receipts in SQLite. The conductor independently verified and persisted six receipts. This fixture had no DHT authorities. |
| Browser vector control | Node 22.22.0 passed the four pinned canonical, native-role, private-role and sabotage test files. This control exercises the existing browser code. Native HPKE acceptance is pending the genuine Lobby gate. |
| Native DHT fixture attempt | The official Holochain 0.7.0 release binaries passed their published SHA-256 verification. Both private conductor admin interfaces independently returned the exact release DNA under distinct agents. Iroh reported `UnknownIssuer` for the local relay even with the fixture CA supplied to the child processes. It also rejected the pinned browser CI relay through this environment. Neither attempt produced a full storage arc. TLS verification stayed enabled. |
| Genuine HWC Lobby convergence | Pending. The historical fixture archive contains the host public key and no host signing profile. A disposable, host-authorized fixture is required to create a Lobby and independently confirm its roster. The signed native admission and publication custody results do not establish DHT or Lobby convergence. |

The first native build found missing Rust derives on the Lobby wire structs. The corrected locked build passed. The first loopback harness expected the wrong success status from the admin API and was corrected to accept its documented HTTP 204 response. Both controls are covered in the final run.

### ARM64 cross-compilation evidence

The signed diagnostic APK for `dev.holochain.imposter.mobile` is **88,068,760 bytes** (84.0 MiB). SHA-256 is `99f3cbd248bb2d49fdf2ae1c5922271e03dd88fe63457ee157f3f1700bae68e7`. The verifier passed the signature, ARM64 JNI architecture, 16 KiB ELF and ZIP alignment, manifest and launcher, and exact packaged hApp and deployment asset bytes. The original x86-64 APK was verified again after the ARM64 build.

The serial diagnostic build used Rust 1.96.1, NDK r27c, Android API 26 for JNI, SDK 35, Build Tools 35.0.0, and Gradle 8.9. The build applied `CARGO_PROFILE_RELEASE_OPT_LEVEL=0` and `CARGO_PROFILE_RELEASE_STRIP=symbols`, with a separate output directory. Rust compilation took 15m 43s and the complete build and verification took 16m 31s. The release profile name here selects the target directory and build settings. This APK is signed with the debug key. Optimisation measurements remain pending functional mixed-client acceptance.

ADB started after initialization of its private configuration directory and reported no connected device. The GitHub connector returned HTTP 403 for the repository's self-hosted runner inventory. Physical Galaxy S23 runtime and identity persistence remain pending.

The follow-up x86-64 software AVD used a separate shared-memory `ANDROID_AVD_HOME`, a copied Imposter hardware profile, a 2 GiB userdata setting, and the emulator's `-partition-size 2048` option. Emulator 37.3.10 passed its initial disk check and then still required 7,372.80 MB for userdata. The largest available writable mount reported 3,969.43 MB free at launch. The emulator stopped before Android boot. The smaller setting and writable mount were insufficient for this image. Android launch and force-stop verification therefore remain open for both ABIs.

Linux build binary SHA-256 values were `702fd64e88692d43ba247755051830d6d84528959ba24af013681142a18fe9d2` for the probe and `4cbbdc10cd38612f44129c6d8443a8bf9e5c5335ecc2368ac3507157ccdf775e` for the gateway. These are the local unoptimised diagnostic builds.

## Phase 3 partial progress — frontend contract and fixture recovery

The starting Android commit was `a978600b294be05e2338086424b0d505cacdb7ad`; Draft PR #2 and the separate gateway branch at `8954a47e305952272ff15a7391489f26b0efc058` were verified. This increment does not change the native runtime, reviewed gateway, hApp, APKs or deployment identities.

### Fixture recovery source review

The pinned installer harness defines both `bootstrap_url` and `relay_url` as `https://dev-test-bootstrap2.holochain.org/` in `TEST_NETWORK` and passes them to the native authority commands and fixture public config. See [the exact harness](https://github.com/ConorTttttt/imposter-holochain/blob/123b94521cffc8243304b590649367e7076b420a/ci/alpha-operator/mixed-browser-run.py#L37-L39). The [installer troubleshooting guide](https://github.com/ConorTttttt/imposter-holochain/blob/123b94521cffc8243304b590649367e7076b420a/docs/server-troubleshooting.md#L23) identifies the pinned Iroh embedded-root limitation. Importing the local HTTPS gateway CA into the browser or setting the native guest WSS trust anchor does not configure Iroh's relay trust.

The Phase 2 record already reports that this same CI relay was rejected from the prior environment, so the source confirmation is not a new connectivity pass. Reproduce the accepted fixture on a network-capable isolated runner; inspect the actual hostname, leaf and intermediates from that runner, and require independently logged native authority and gateway Iroh handshakes and full storage/target arcs. Keep TLS verification enabled. Use a fresh genuine HWC host profile and a new host-bound fixture with unchanged reviewed Wasm and independently recorded manifest/seed/DNA. Do not substitute the archived host key, or reuse the archived fixture for a newly bound host.

The pinned release has no native seat-removal function. For the requested leave/restart acceptance, prove local disconnect and selection closure, then reopen the same native seat and join a second independently created Lobby. Do not claim authoritative seat removal; that would require a separately reviewed game change.

### Executed frontend contract tests

At source commit `39b2deb3cefb49758f57e15273478956bea66d82`, run:

```sh
node --test mobile/imposter-bridge/guest-adapter.test.mjs
```

Node 22.16.0 on Linux passed all nine tests (0 failures): identity/app info and truthful readiness, typed guest lobby operations, denial of host/role/signing/arbitrary calls, invalid inputs, wrong DNA/identity, bounded pending work and disposal, out-of-order/duplicate replies, malformed response and timeout. The test uses a local Node MessageChannel with a test responder. It establishes only the frontend contract, not native calls, real network admission, encrypted role delivery or Android execution. The uploaded source and test blobs were compared with the locally executed Git object hashes: `def3e0d47555f1af661cd855565e10dca5a63407` and `8009da4159300bbfae40c9e1dfd1a714bc0fe444`.

This execution environment had GitHub connector access but no Rust compiler, Android SDK, original test worktree, attached device or direct GitHub DNS/network access from the shell. No native build, fresh browser fixture, DHT readiness, mixed Lobby, live browser regression, native HPKE vector run or Android runtime acceptance was performed in this increment. The new adapter remains unconnected to the native runtime and APK. The earlier 207 gateway tests and diagnostic APK results remain historical Phase 2 evidence and were not rerun.

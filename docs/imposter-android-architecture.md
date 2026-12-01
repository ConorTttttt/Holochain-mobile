# Imposter Android architecture

The Android alpha targets the browser release. The APK embeds a zero-arc Holochain conductor running Wasmi, an independent Lair identity and the same host-bound Imposter hApp used by the browser. The browser-playable milestone also requires native DHT authorities, the Imposter gateway and the existing authenticated gameplay and voice relay.

The upstream Imposter Android groundwork at `827f11e6bf4ff0f6bbefb39aeed27af9486d2367` prototypes a Tauri interface for the original desktop game and leaves its native game backend disconnected. Its joystick is a reuse candidate for the browser map. The Imposter browser integration uses the Kotlin/JNI shell patterns from the newer Turbo Kart mobile baseline. [Existing Imposter mobile groundwork](https://github.com/ConorTttttt/imposter-holochain/tree/827f11e6bf4ff0f6bbefb39aeed27af9486d2367/apps/imposter-mobile)

## Release baseline

| Component | Revision or checksum |
| --- | --- |
| Mobile worktree base | `6d4c5b30a9f6ba16ae8ae494760b92308052713a` |
| Browser gameplay and extension overlays | `8dc851efeaefe6103b6aa256749bc1aa96b48730` |
| Installer | `123b94521cffc8243304b590649367e7076b420a` |
| Release record at draft PR #22 head | `0f3a92d458ebc87526a5e17b7b9d4c2cba950585` |
| Native game source | `0f7b17592e682a7b7d77e9346528cba69a096cdc` with the gameplay revision's native overlays |
| Browser HWC and Node | `0c391226e78769d44ccb4661881ed8998b15f903` with the reviewed overlays, Node `22.22.0` |
| Reviewed Imposter linker | Upstream `cab242d32c988fe5e4e9fd06ebc82ed043541aa2`, patched tree `1d51b4dcecbcbf580d1c220f1b383fa3479c41d5`, executable SHA-256 `529c7514401d82d2c67e288636f3ac656e28a18d447fe2c78c8f03b218177e5f` |

The game Wasm was built with Holochain/HDK 0.7.0 and HDI 0.8.0. The mobile runtime uses its existing locked Holochain 0.7.1, HDI 0.8.1 and patched Wasmer 7.1.0. The runtime checks the hApp checksum, resolves the single provisioned, non-cloneable game role, verifies the DNA and the seed's host binding, and compares the installed cell and agent on every process startup. It installs the supplied bytes with the embedded seed. The source release still lists explicit freeze confirmation as pending. [Release record](https://github.com/ConorTttttt/imposter-holochain/blob/0f3a92d458ebc87526a5e17b7b9d4c2cba950585/release/browser-alpha/private-alpha-1.json)

### Wasm host-call compatibility

The first exact-bundle run reached installation. On the first call, the 0.7.0 coordinator's `init` sent a private capability grant using `access` and `functions`. The 0.7.1 host decoder rejected it because it expects `constraint` and `capability`. Translating the create input alone then failed when the 0.7.0 integrity callback received the private grant in the 0.7.1 layout.

The Imposter native crate opts into a vendor patch for this one grant. It pins the released coordinator and integrity Wasm hashes, requires the coordinator's init context, and verifies the tag, private visibility, strict ordering and exact list of eight functions before translating the host input. The local inline `CreateEntry` validation callback receives that private grant in its 0.7.0 layout and still executes the released integrity Wasm. The source chain retains the normal 0.7.1 private grant representation. The app bundle, Wasm, DNA, seed and host binding are unchanged. Mixed native authority validation still requires a same-deployment test.

## Gateway compatibility

The reviewed Imposter executable is built from the upstream linker plus `ci/sabotage/gameplay-gateway.patch`. Its browser transport uses challenge authentication and exact DNA/agent registration on `/ws`, and scoped HTTP routes for DHT and Kitsune. The mobile HcP2p adapter speaks binary MessagePack frames on `/conductor/v1`. The mobile path carries native Holochain wire types, signs publish-custody receipts and queues validation receipts across disconnects. The two request types and receipt systems require separate handlers.

Both linker lockfiles resolve Holochain transport types 0.7.0 and Kitsune2 0.5.0. The mobile client lockfile uses 0.7.1 types and Kitsune2 0.5.2. Gateway integration must test actual frames and native authority reads and receipts across those versions. The mobile WebSocket transport currently has no TLS feature enabled. The production client needs a TLS-verifying `wss` connector in addition to the new authenticated route.

| Behavior | Reviewed Imposter gateway | Mobile prototype | Required integration |
| --- | --- | --- | --- |
| Admission | Persistent agent allowlist and optional SQLite session storage. The reviewed deployment uses SQLite. | The conductor handler accepts a version `Hello`. The session-token field does not grant production admission. | Authenticate the native transport against the same allowlist. Bind each session to its agent, DNA and granted operations. |
| Registration and reconnect | Socket owner is checked for restricted delivery and cleanup. HTTP scope follows successful space registration. Sessions can survive socket loss. | The adapter reconnects and rejoins. The linker's routing map and its custody/inbox store have different lifetimes. | Share authoritative registration ownership across transports and use revocation on reconnect and dispatch. Never let stale cleanup remove the current owner. |
| Receipts | Restricted role/gameplay sends can confirm a queue handoff to a live recipient. | A signed publish receipt confirms custody. An authority validation receipt delivered through the inbox confirms a separate DHT outcome. | Persist accepted publish receipts and acknowledge inbox items only after durable handling. Record encrypted role success only after decrypting, pinning and verifying the native commitment. |
| Confidential routes | Same-DNA restricted HPKE role request/delivery and typed kill/sabotage routes on `/ws`. | No Imposter envelope handlers. | Add mobile dispatch through the reviewed capability, registration and revocation checks. Reuse the exact envelope format and keep private verification in the native client. |

The offline APK and native probe use the original conductor factory with no outgoing network transport. The Linux CLI can optionally target a numeric loopback fixture with a pinned linker public key for local development. That path carries the prototype protocol. An authenticated production mobile route and relay admission are required before enabling Android multiplayer. [Gateway source overlay](https://github.com/ConorTttttt/imposter-holochain/blob/8dc851efeaefe6103b6aa256749bc1aa96b48730/ci/sabotage/gameplay-gateway.patch) · [Mobile conductor routes](https://github.com/ConorTttttt/Holochain-mobile/tree/6d4c5b30a9f6ba16ae8ae494760b92308052713a/prototypes/h2hc-linker/src/conductor_link)

## Browser compatibility matrix

The accepted release builds the page from `release/browser-alpha/frontend/browser-demo.html` and the browser map, tasks, meetings, chat and voice modules. The pinned HWC overlays mediate selected Lobby, role and confidential gameplay functions. Their synthetic function names need to map to native operations and verified local state.

| Browser operation | Existing Android equivalent | Adapter and security boundary | Acceptance |
| --- | --- | --- | --- |
| `isWebConductor`, `connect`, `myPubKey` | In-process conductor and native Lair | Return the pinned local app's public key. Require the admitted cell before marking network ready. | Compare public agent across two launches and ensure it differs from the host and another guest. |
| Setup `installApp`, `appInfo("imposter-browser-poc")` | Native hApp install/resume | Verify bundled assets, agent, DNA, seed and host in Rust. Expose read-only app info. | Same exact fixture bytes and DNA in both clients. Reject mismatched hash or a different saved deployment. |
| `configureNetwork`, `getConnectionStatus`, `getNetworkStatus` | Mobile linker connector and connection counters | Native-configured HTTPS/WSS and pinned linker identity. Distinguish transport, authentication and registered cell readiness. | Exercise admission denial, TLS failure, disconnect and re-registration. |
| `join_browser_lobby`, `reopen_browser_lobby`, `get_selected_browser_lobby`, `get_browser_game_state` | Local conductor call path | Resolve the code through the native index and compare the DHT-authored Lobby's exact action and host. Pin an exact joined Lobby after observing the agent's seat. | Browser host and Android agree on the action, roster and signed join. Recover the same seat after restart. |
| `create_browser_lobby`, `new_browser_game`, `start_browser_round`, `finish_browser_round` | Local conductor calls | Retain native host checks and browser host binding. Android joins as a guest in the first alpha. | Browser host runs consecutive rounds while Android observes the same native results. |
| `get_browser_lobby_role` | Native Lair signing only | Port the reviewed HPKE encoding and attestations, key epochs, replay reservation and Merkle verification. Expose the local authorized role view only. | Public vectors, genuine mixed match and denial of wrong recipient, host, DNA, Lobby, seat, commitment and replay. |
| `complete_browser_console`, `press_browser_emergency`, `report_browser_body`, `browser_commit_vote`, `browser_reveal_vote`, `browser_resolve_meeting` | Local conductor calls | Use named typed operations. Recheck the signed seat, current round and action ancestry. Require the applicable verified role. | Progress a mixed match through the same task, meeting, vote, ejection and result records. |
| `request_browser_kill`, `request_browser_sabotage`, `repair_browser_sabotage`, `request_browser_medbay` | Local conductor calls and H2HC transport | Preserve the exact RoleCommit, typed authorization, HPKE ingress and existing native validators. | Authorized effects appear in native state across clients. Wrong role, stale and replayed requests are denied. |
| `signJoiningNonce` for movement, chat and voice | Native Lair signer | Reconstruct approved domain-separated transcripts in native code. Bind the fresh relay nonce to the real origin, DNA, Lobby, agent and current lease. The mobile origin requires independent native admission and seating. | Browser and Android exchange authenticated movement and chat. Prove direct and forced-TURN audio with decoded frames and increasing RTP counters. |
| Disconnect | Android lifecycle and native session shutdown | Clear selected-Lobby view and dispose subscriptions and private state. The pinned release has no native seat-release operation. | Reopen the same seat under the same identity. Keep authoritative seat release as a separate milestone. |

The planned WebView bridge uses one origin-restricted main-frame MessagePort with named operations, bounded payloads, request correlation and cancellation when the renderer or Lobby changes. The relay must explicitly accept the actual mobile asset origin with a currently admitted native session. The WebView may receive the local player's verified role view, while Lair secrets and HPKE recipient keys remain in the trusted runtime.

## Desktop compatibility

Matching DNA establishes the basis for native record interoperability. The original desktop client also uses PeerKit and the desktop role/signal flow. An independent desktop integration must establish real-time transport interoperability, common round selection and compatibility with the restricted encrypted role and gameplay paths before claiming mixed matches.

## Phase 2 gateway candidate

The reviewed gateway source and upstream linker revision `cab242d32c988fe5e4e9fd06ebc82ed043541aa2` register the HWC WebSocket at `/ws`. Neither router registers `/conductor/v1`. The prior control sent WebSocket upgrades to the gateway's loopback listener and received 101 and 404 respectively. The 404 occurs before authentication. The mobile fork implements a binary MessagePack protocol with typed Holochain operations and different frame and receipt semantics. Pointing the mobile adapter at the original gateway or rewriting the URL cannot negotiate that protocol.

| Contract | Reviewed browser route | Additive native route |
| --- | --- | --- |
| Transport and admission | HWC challenge on `/ws`, browser session, REST capabilities and per-session DNA registration | Binary `/conductor/v1`, pinned gateway key and dedicated `native_conductor` admission. The Lair identity signs a fresh challenge bound to the gateway, exact DNA, exact agent and expiry. |
| DHT queries | Reviewed HWC REST contract and authority lookups | Typed native query results carry their authority source. The configured DNA is fixed. The client rejects the unvalidated publish buffer. |
| DHT publication | Reviewed HWC publishing and capability checks | The session needs `dht_write`. The gateway checks authorship, action signature, entry hash and visibility, basis and DNA genesis. It commits ops to the custody database before issuing a signed receipt. Integrity validation remains the responsibility of native authorities. |
| Durability | Existing browser SQLite session and admission state | The established SQLite admission stays in use. A live native cell reauthenticates on each socket. The SQLite custody log and validation-receipt inbox survive gateway restart. The conductor stores verified custody receipts in app-private files and acknowledges validation receipts after handling them. |
| Session and revocation | Existing browser revocation broadcasts and restricted dispatch | The scopes for the old socket and its replacement remain distinct. Removing native admission closes that socket and denies registration using its old proof. Changing an identity between admission modes invalidates its old browser sessions. |
| Remote operations | Existing reviewed typed HPKE role, kill and sabotage envelopes | Native generic calls and signals are denied in both directions. This phase adds no way to dispatch confidential operations over the native route. |
| TLS and administration | Existing authenticated deployment and TLS proxy | Opt-in native listener on loopback with SQLite authentication and fallback disabled, forwarded by the TLS proxy. The client verifies certificates and hostnames on WSS using public roots or a configured private CA. An explicit numeric-loopback mode is available to the Linux fixture. |

Typed transport checks bind reads and writes to one DNA and one admitted writer. Native public DHT reads can look up public records from multiple Lobbies in that DNA. The probe pins the Lobby action and verifies its DNA, host, seed and code before calling the pinned `join_browser_lobby` zome. It checks the returned `PlayerJoin` author, agent and Lobby, then checks that the local authoritative view contains that exact join. Host-side confirmation must read the same acceptable `PlayerJoin` independently. The pinned zome exposes no seat removal. Closing the connection withdraws the zero-arc proxy and preserves the DHT seat.

The published fixture is bound to a disposable CI host whose signing key is absent from the archive. Its exact hApp is suitable for testing native admission and local execution. Mixed-client acceptance needs either the original disposable host or a fresh browser-enrolled fixture with these pinned Wasm artifacts, an explicitly recorded new host binding, and one exact hApp/DNA shared by the browser, native guest and authorities. The gateway remains at Holochain 0.7.0 and Kitsune2 0.5.0. The native runtime remains on Holochain 0.7.1 with Wasmi. [Gateway candidate](https://github.com/ConorTttttt/imposter-holochain/blob/8954a47e305952272ff15a7391489f26b0efc058/ci/sabotage/native-conductor-gateway.md)

## Phase 3 guest frontend contract (staging only)

The module `mobile/imposter-bridge/guest-adapter.mjs` introduces a guest-only compatibility facade for the pinned browser gameplay page. It takes an already established, trusted MessagePort and a pinned deployment DNA and HTTPS gateway origin. It does not install a page global, load remote content, open a network connection or implement a native dispatcher.

| Browser-facing operation | Typed native message | Native requirement before enabling |
| --- | --- | --- |
| `connect`, `myPubKey`, `appInfo` | `connect`, `app_info` | Return the actual verified installed cell and Lair agent. No frontend-generated identity. |
| `getConnectionStatus`, `getNetworkStatus`, `configureNetwork` | `connection_status`, `network_status`, `reconnect` | Report actual connection, admission and registration state. Reconnect only to the native-pinned gateway. |
| `get_selected_browser_lobby` | `selected_lobby` | Read the trusted native selection. |
| `get_browser_game_state` | `selected_lobby_state` | Validate exact selected Lobby and membership natively; return only a sanitized public/own-player view. |
| `join_browser_lobby` | `join_lobby_by_code` | Resolve the real DHT index, verify the native Lobby, expected host and code before calling the existing exact-action join path. |
| `reopen_browser_lobby` | `reopen_joined_lobby` | Verify an existing native seat for this agent and exact Lobby before selecting it. |

The facade validates request shape, action/agent/DNA hash prefixes and lengths, lobby code, display name and the pinned endpoint. It limits requests to 4 KiB, replies to 256 KiB and outstanding calls to eight. It correlates out-of-order replies and rejects pending calls when the port is disposed. These are frontend contract checks, not cryptographic validation or native authorization. A local timeout does not cancel an already committed native write; reconcile the native seat before retrying. The eventual native dispatcher must independently enforce its allowlist, exact cell/round binding, origin, leases, frame and queue bounds, result projection and lifecycle cancellation.

All host-only operations, application installation, arbitrary zome calls, signing, private role reads, kill/sabotage and other gameplay writes remain unavailable through this staged facade. Do not enable them by loosening the default deny branch. HPKE verification, mobile relay-origin admission, native dispatcher, APK asset staging and WebView wiring are separate gates.

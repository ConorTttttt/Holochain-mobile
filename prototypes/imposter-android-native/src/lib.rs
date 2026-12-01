use anyhow::{ensure, Context, Result};
use futures::future::BoxFuture;
use h2hc_conductor::{build_phone_conductor, Connector, H2hcOptions};
use h2hc_p2p::{ws::WsCounters, AcceptanceLog};
use h2hc_protocol::{AcceptanceBody, AcceptanceReceipt, ErrorKind, LinkerId, ProtocolError};
use holochain::conductor::config::{ConductorConfig, KeystoreConfig, WasmBackend};
use holochain::conductor::ConductorHandle;
use holochain::prelude::*;
use holochain_conductor_api::CellInfo;
use holochain_keystore::AgentPubKeyExt;
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use url::{Host, Url};

#[cfg(target_os = "android")]
mod android;

const APP_ID: &str = "imposter-browser-poc";
const ROLE: &str = "game";
const IDENTITY_FILE: &str = "imposter-identity.json";
const INSTALL_MARKER: &str = "imposter-install-complete";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Deployment {
    schema_version: u32,
    app_id: String,
    #[serde(deserialize_with = "parse_hash")]
    dna_hash: DnaHashB64,
    network_seed: String,
    #[serde(deserialize_with = "parse_hash")]
    host_agent_pub_key: AgentPubKeyB64,
    happ_bundle_sha256: String,
}

pub struct VerifiedRelease {
    deployment: Deployment,
    bundle: Vec<u8>,
}

impl VerifiedRelease {
    pub async fn verify(bundle: Vec<u8>, deployment: &[u8]) -> Result<Self> {
        let deployment: Deployment =
            serde_json::from_slice(deployment).context("decode deployment manifest")?;
        ensure!(
            deployment.schema_version == 1 && deployment.app_id == APP_ID,
            "unexpected deployment manifest version or app ID"
        );
        let host_prefix = format!("g1.{}.", deployment.host_agent_pub_key);
        ensure!(
            deployment.network_seed.starts_with(&host_prefix)
                && deployment.network_seed.len() > host_prefix.len(),
            "network seed does not bind the specified host"
        );
        ensure!(
            format!("{:x}", Sha256::digest(&bundle)) == deployment.happ_bundle_sha256,
            "hApp checksum differs from the deployment manifest"
        );
        let app = AppBundle::unpack(bundle.as_slice()).context("decode exact release hApp")?;
        ensure!(app.manifest().app_name() == APP_ID, "unexpected hApp name");
        let roles = app
            .resolve_cells(Default::default(), Default::default())
            .await
            .context("resolve release hApp under Holochain 0.7.1")?;
        let [(role, assignment)] = roles.role_assignments.as_slice() else {
            anyhow::bail!("expected one hApp role");
        };
        let [(dna, None)] = roles.dnas_to_register.as_slice() else {
            anyhow::bail!("expected one embedded DNA without a membrane proof");
        };
        let primary = assignment
            .as_primary()
            .context("expected a primary game role")?;
        ensure!(
            role == ROLE && primary.is_provisioned && primary.clone_limit == 0,
            "expected the provisioned, non-cloneable Imposter role"
        );
        ensure!(
            DnaHashB64::from(dna.dna_hash().clone()) == deployment.dna_hash
                && dna.dna_def().modifiers.network_seed == deployment.network_seed,
            "resolved DNA or network seed differs from the release"
        );
        Ok(Self { deployment, bundle })
    }
}

pub enum Network {
    Offline,
    LoopbackFixture {
        url: Url,
        linker: LinkerId,
    },
    Authenticated {
        url: Url,
        linker: LinkerId,
        trust_anchor: Option<Vec<u8>>,
    },
    #[cfg(not(target_os = "android"))]
    AuthenticatedLoopback {
        url: Url,
        linker: LinkerId,
    },
}

#[derive(Debug)]
struct ReceiptLog(PathBuf);

impl AcceptanceLog for ReceiptLog {
    fn record(
        &self,
        receipt: AcceptanceReceipt,
        body: AcceptanceBody,
    ) -> BoxFuture<'_, Result<(), String>> {
        let path = self.0.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || -> Result<()> {
                fs::create_dir_all(&path)?;
                let digest = Sha256::digest(&receipt.body);
                let mut file = tempfile::NamedTempFile::new_in(&path)?;
                serde_json::to_writer(file.as_file_mut(), &receipt)?;
                file.as_file().sync_all()?;
                file.persist(path.join(format!("{}-{digest:x}.json", body.seq)))?;
                fs::File::open(&path)?.sync_all()?;
                fs::File::open(
                    path.parent()
                        .context("receipt log has no parent directory")?,
                )?
                .sync_all()?;
                Ok(())
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
        })
    }
}

#[derive(Debug, Serialize)]
struct LobbyQuery {
    expected_lobby: ActionHash,
    expected_role_commit: Option<ActionHash>,
    expected_recipient: Option<AgentPubKey>,
    expected_seat: Option<u16>,
}

#[derive(Debug, Deserialize)]
struct LobbyView {
    dna: DnaHash,
    host: AgentPubKey,
    network_seed: String,
    lobby_action: ActionHash,
    lobby: LobbyCode,
    seats: Vec<LobbySeat>,
}

#[derive(Debug, Deserialize)]
struct LobbyCode {
    code: String,
}

#[derive(Debug, Deserialize)]
struct LobbySeat {
    agent: AgentPubKey,
    join_action: ActionHash,
}

#[derive(Debug, Serialize)]
struct LobbyJoin<'a> {
    code: &'a str,
    display_name: &'a str,
}

#[derive(Debug, Deserialize)]
struct PlayerJoin {
    lobby: ActionHash,
    player: AgentPubKey,
    display_name: String,
}

#[derive(Serialize)]
pub struct LobbyEvidence {
    pub lobby: String,
    pub host: String,
    pub seats: Vec<String>,
    pub join_action: String,
}

#[derive(Clone, Serialize)]
pub struct Status {
    pub agent: String,
    pub dna: String,
    pub host: String,
    pub network_seed: String,
    pub resumed: bool,
    pub network: &'static str,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    #[serde(deserialize_with = "parse_hash")]
    agent: AgentPubKeyB64,
    #[serde(deserialize_with = "parse_hash")]
    dna: DnaHashB64,
}

fn parse_hash<'de, D, H>(deserializer: D) -> Result<H, D::Error>
where
    D: Deserializer<'de>,
    H: std::str::FromStr,
    H::Err: std::fmt::Display,
{
    String::deserialize(deserializer)?
        .parse()
        .map_err(serde::de::Error::custom)
}

pub struct Runtime {
    conductor: ConductorHandle,
    cell: CellId,
    pub status: Status,
}

impl Runtime {
    pub async fn start(
        root: &Path,
        mut passphrase: sodoken::LockedArray,
        release: VerifiedRelease,
        network: Network,
    ) -> Result<Self> {
        ensure!(
            (32..=128).contains(&passphrase.lock().len()),
            "invalid Lair unlock secret length"
        );
        let passphrase = Arc::new(Mutex::new(passphrase));
        let (connector, options, network) = match network {
            Network::Offline => {
                let connector: Connector = Arc::new(|| {
                    Box::pin(async {
                        Err(ProtocolError::new(
                            ErrorKind::Offline,
                            "offline bundle probe",
                        ))
                    })
                });
                (connector, H2hcOptions::default(), "offline")
            }
            Network::LoopbackFixture { url, linker } => {
                validate_fixture_url(&url)?;
                let (connector, options) = gateway_connection(url, linker, None);
                (connector, options, "loopback-fixture")
            }
            Network::Authenticated {
                url,
                linker,
                trust_anchor,
            } => {
                ensure!(
                    url.scheme() == "wss" && url.host().is_some() && exact_conductor_path(&url),
                    "configure a verified wss:// /conductor/v1 endpoint"
                );
                ensure!(
                    trust_anchor
                        .as_ref()
                        .is_none_or(|cert| (1..=65_536).contains(&cert.len())),
                    "invalid size for gateway trust anchor"
                );
                let (connector, options) = gateway_connection(url, linker, trust_anchor);
                (
                    connector,
                    authenticated_options(options, root, &release),
                    "authenticated",
                )
            }
            #[cfg(not(target_os = "android"))]
            Network::AuthenticatedLoopback { url, linker } => {
                validate_fixture_url(&url)?;
                let (connector, options) = gateway_connection(url, linker, None);
                (
                    connector,
                    authenticated_options(options, root, &release),
                    "authenticated-loopback",
                )
            }
        };
        let identity_file = root.join(IDENTITY_FILE);
        let saved_identity: Option<Identity> = match fs::read(&identity_file) {
            Ok(bytes) => Some(serde_json::from_slice(&bytes).context("invalid identity file")?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if root.exists() {
                    ensure!(
                        root.read_dir()?.next().is_none(),
                        "identity file missing in existing conductor data"
                    );
                }
                None
            }
            Err(error) => return Err(error).context("read identity file"),
        };
        if let Some(identity) = &saved_identity {
            ensure!(
                identity.dna == release.deployment.dna_hash,
                "existing identity belongs to a different deployment"
            );
        }
        fs::create_dir_all(root)?;
        let config = ConductorConfig {
            data_root_path: Some(root.to_path_buf().into()),
            keystore: KeystoreConfig::LairServerInProc { lair_root: None },
            wasm_backend: Some(WasmBackend::Wasmi),
            ..Default::default()
        };
        let conductor = build_phone_conductor(config, passphrase, connector, options)
            .await
            .context("start native Wasmi conductor and Lair")?;
        match Self::install_or_resume(&conductor, &identity_file, saved_identity, release, network)
            .await
        {
            Ok((cell, status)) => Ok(Self {
                conductor,
                cell,
                status,
            }),
            Err(error) => {
                let _ = conductor.shutdown().await;
                Err(error)
            }
        }
    }

    async fn install_or_resume(
        conductor: &ConductorHandle,
        identity_file: &Path,
        saved_identity: Option<Identity>,
        release: VerifiedRelease,
        network: &'static str,
    ) -> Result<(CellId, Status)> {
        let deployment = release.deployment;
        let app_id = APP_ID.into();
        let saved_app = conductor.get_app_info(&app_id).await?;
        let data_dir = identity_file
            .parent()
            .context("missing conductor data path")?;
        let install_marker = data_dir.join(INSTALL_MARKER);
        let installed_before = install_marker.try_exists()?;
        ensure!(
            !installed_before || saved_app.is_some(),
            "saved hApp is missing from existing conductor data"
        );
        let resumed = saved_identity.is_some();
        let agent: AgentPubKey = if let Some(identity) = saved_identity {
            identity.agent.into()
        } else {
            ensure!(saved_app.is_none(), "installed hApp has no identity file");
            let agent = conductor.keystore().new_sign_keypair_random().await?;
            let identity = Identity {
                agent: agent.clone().into(),
                dna: deployment.dna_hash.clone(),
            };
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(identity_file)?;
            file.write_all(&serde_json::to_vec(&identity)?)?;
            file.sync_all()?;
            fs::File::open(data_dir)?.sync_all()?;
            agent
        };
        agent
            .sign_raw(
                conductor.keystore(),
                b"imposter.android.local-identity.v1".to_vec().into(),
            )
            .await
            .context("saved agent key is unavailable in Lair")?;
        ensure!(
            AgentPubKeyB64::from(agent.clone()) != deployment.host_agent_pub_key,
            "Android guest identity equals the release host"
        );
        if saved_app.is_none() {
            conductor
                .clone()
                .install_app_bundle(InstallAppPayload {
                    source: AppBundleSource::Bytes(release.bundle.into()),
                    agent_key: Some(agent.clone()),
                    installed_app_id: Some(app_id.clone()),
                    network_seed: None,
                    roles_settings: None,
                    ignore_genesis_failure: false,
                    restore_from_dht: false,
                })
                .await
                .context("install exact release hApp and complete genesis")?;
        }
        let app = conductor
            .get_app_info(&app_id)
            .await?
            .context("installed hApp unavailable")?;
        ensure!(
            app.agent_pub_key == agent && app.cell_info.len() == 1,
            "installed identity or role differs"
        );
        let Some([CellInfo::Provisioned(game)]) = app.cell_info.get(ROLE).map(Vec::as_slice) else {
            anyhow::bail!("installed hApp lacks its single provisioned game cell");
        };
        let cell = game.cell_id.clone();
        let definition = conductor
            .get_dna_definition(&cell)
            .await?
            .context("installed DNA definition unavailable")?;
        ensure!(
            cell.agent_pubkey() == &agent
                && DnaHashB64::from(cell.dna_hash().clone()) == deployment.dna_hash
                && definition.modifiers.network_seed == deployment.network_seed,
            "installed cell agent, DNA or seed differs from the release"
        );
        if !installed_before {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(install_marker)?
                .sync_all()?;
            fs::File::open(data_dir)?.sync_all()?;
        }
        conductor
            .clone()
            .enable_app(app_id)
            .await
            .context("enable exact release hApp")?;
        Ok((
            cell,
            Status {
                agent: AgentPubKeyB64::from(agent).to_string(),
                dna: deployment.dna_hash.to_string(),
                host: deployment.host_agent_pub_key.to_string(),
                network_seed: deployment.network_seed,
                resumed,
                network,
            },
        ))
    }

    pub async fn check_local_wasm(&self) -> Result<()> {
        self.conductor
            .easy_call_zome::<_, (), _>(
                self.cell.agent_pubkey(),
                None,
                self.cell.clone(),
                ROLE,
                "ping",
                (),
            )
            .await
            .context("execute a local ping on the exact release Wasm")
    }

    pub async fn check_gateway_admission(&self) -> Result<()> {
        ensure!(
            matches!(
                self.status.network,
                "authenticated" | "authenticated-loopback"
            ),
            "authenticated gateway is disabled"
        );
        // The conductor can enable a cell while its asynchronous network join
        // fails. Require the linker's explicit Join acknowledgement for this probe.
        self.conductor
            .holochain_p2p()
            .join(
                self.cell.dna_hash().clone(),
                self.cell.agent_pubkey().clone(),
                None,
                None,
            )
            .await
            .context("register the exact native cell with the authenticated gateway")
    }

    pub async fn check_game_read(&self) -> Result<()> {
        ensure!(
            self.status.network == "loopback-fixture",
            "native read requires the enabled loopback fixture"
        );
        let response: serde_json::Value = self
            .conductor
            .easy_call_zome(
                self.cell.agent_pubkey(),
                None,
                self.cell.clone(),
                ROLE,
                "get_game_state",
                (),
            )
            .await
            .context("execute get_game_state on the exact release Wasm")?;
        ensure!(
            response.get("phase").is_some(),
            "get_game_state returned no phase"
        );
        Ok(())
    }

    async fn read_lobby(&self, lobby: &ActionHash) -> Result<LobbyView> {
        let view: LobbyView = self
            .conductor
            .easy_call_zome(
                self.cell.agent_pubkey(),
                None,
                self.cell.clone(),
                ROLE,
                "get_authoritative_game_view",
                LobbyQuery {
                    expected_lobby: lobby.clone(),
                    expected_role_commit: None,
                    expected_recipient: None,
                    expected_seat: None,
                },
            )
            .await
            .context("read authoritative browser Lobby")?;
        ensure!(
            &view.lobby_action == lobby
                && &view.dna == self.cell.dna_hash()
                && AgentPubKeyB64::from(view.host.clone()).to_string() == self.status.host
                && view.network_seed == self.status.network_seed,
            "native Lobby does not match the verified deployment and expected action"
        );
        Ok(view)
    }

    pub async fn join_lobby(
        &self,
        expected_action: ActionHashB64,
        code: &str,
        display_name: &str,
    ) -> Result<LobbyEvidence> {
        ensure!(
            matches!(
                self.status.network,
                "authenticated" | "authenticated-loopback"
            ),
            "enable the authenticated native gateway before joining a Lobby"
        );
        ensure!(code.len() <= 128 && !code.is_empty(), "invalid Lobby code");
        ensure!(
            (1..=32).contains(&display_name.len()),
            "invalid display name"
        );
        let lobby = ActionHash::from(expected_action);
        let before = self.read_lobby(&lobby).await?;
        ensure!(
            before.lobby.code == code,
            "code does not identify the expected Lobby"
        );
        let record: Record = self
            .conductor
            .easy_call_zome(
                self.cell.agent_pubkey(),
                None,
                self.cell.clone(),
                ROLE,
                "join_browser_lobby",
                LobbyJoin { code, display_name },
            )
            .await
            .context("commit the native PlayerJoin record")?;
        let join_action = record.action_address();
        let Entry::App(entry) = record
            .entry()
            .as_option()
            .context("PlayerJoin lacks entry")?
        else {
            anyhow::bail!("PlayerJoin has unexpected entry type");
        };
        let bytes: SerializedBytes = entry.clone().into();
        let join: PlayerJoin =
            holochain_serialized_bytes::decode(bytes.bytes()).context("decode PlayerJoin entry")?;
        ensure!(
            record.action().author() == self.cell.agent_pubkey()
                && &join.player == self.cell.agent_pubkey()
                && join.lobby == lobby
                && !join.display_name.is_empty(),
            "native PlayerJoin does not bind the expected Lobby and agent"
        );
        let view = self.read_lobby(&lobby).await?;
        ensure!(
            view.seats
                .iter()
                .any(|seat| &seat.agent == self.cell.agent_pubkey()
                    && &seat.join_action == join_action),
            "native roster has not observed the exact PlayerJoin"
        );
        Ok(LobbyEvidence {
            lobby: ActionHashB64::from(lobby).to_string(),
            host: AgentPubKeyB64::from(view.host).to_string(),
            seats: view
                .seats
                .into_iter()
                .map(|seat| AgentPubKeyB64::from(seat.agent).to_string())
                .collect(),
            join_action: ActionHashB64::from(join_action.clone()).to_string(),
        })
    }

    pub async fn shutdown(self) -> Result<()> {
        self.conductor.shutdown().await??;
        Ok(())
    }
}

fn gateway_connection(
    url: Url,
    linker: LinkerId,
    trust_anchor: Option<Vec<u8>>,
) -> (Connector, H2hcOptions) {
    let verify_tls = url.scheme() == "wss";
    let trust_anchor = trust_anchor.map(Arc::<[u8]>::from);
    let url = url.to_string();
    let counters = Arc::new(WsCounters::default());
    let connector: Connector = Arc::new(move || {
        let url = url.clone();
        let counters = counters.clone();
        let trust_anchor = trust_anchor.clone();
        Box::pin(async move {
            let connect = async {
                if verify_tls {
                    h2hc_p2p::ws::connect_verified(&url, counters, trust_anchor.as_deref()).await
                } else {
                    h2hc_p2p::ws::connect(&url, counters).await
                }
            };
            tokio::time::timeout(std::time::Duration::from_secs(10), connect)
                .await
                .map_err(|_| {
                    ProtocolError::new(ErrorKind::Timeout, "gateway connection timed out")
                })?
        })
    });
    let options = H2hcOptions {
        expected_linker: Some(linker),
        ..Default::default()
    };
    (connector, options)
}

fn authenticated_options(
    mut options: H2hcOptions,
    root: &Path,
    release: &VerifiedRelease,
) -> H2hcOptions {
    options.native_admission_dna = Some(release.deployment.dna_hash.clone().into());
    options.acceptance_log = Arc::new(ReceiptLog(root.join("imposter-custody-receipts")));
    options
}

fn exact_conductor_path(url: &Url) -> bool {
    url.path() == "/conductor/v1"
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
}

fn validate_fixture_url(url: &Url) -> Result<()> {
    let loopback = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    };
    ensure!(
        loopback && url.scheme() == "ws" && exact_conductor_path(url),
        "only the disposable loopback /conductor/v1 fixture is supported"
    );
    Ok(())
}

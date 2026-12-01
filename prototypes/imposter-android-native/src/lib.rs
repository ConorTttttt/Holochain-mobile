use anyhow::{ensure, Context, Result};
use h2hc_conductor::{build_phone_conductor, Connector, H2hcOptions};
use h2hc_p2p::ws::WsCounters;
use h2hc_protocol::{ErrorKind, LinkerId, ProtocolError};
use holochain::conductor::config::{ConductorConfig, KeystoreConfig, WasmBackend};
use holochain::conductor::ConductorHandle;
use holochain::prelude::*;
use holochain_conductor_api::CellInfo;
use holochain_keystore::AgentPubKeyExt;
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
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
    LoopbackFixture { url: Url, linker: LinkerId },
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
                let url = url.to_string();
                let counters = Arc::new(WsCounters::default());
                let connector: Connector = Arc::new(move || {
                    let url = url.clone();
                    let counters = counters.clone();
                    Box::pin(async move { h2hc_p2p::ws::connect(&url, counters).await })
                });
                (
                    connector,
                    H2hcOptions {
                        expected_linker: Some(linker),
                        ..Default::default()
                    },
                    "loopback-fixture",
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

    pub async fn shutdown(self) -> Result<()> {
        self.conductor.shutdown().await??;
        Ok(())
    }
}

fn validate_fixture_url(url: &Url) -> Result<()> {
    let loopback = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    };
    ensure!(
        loopback
            && url.scheme() == "ws"
            && url.path() == "/conductor/v1"
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "only the disposable loopback /conductor/v1 fixture is supported"
    );
    Ok(())
}

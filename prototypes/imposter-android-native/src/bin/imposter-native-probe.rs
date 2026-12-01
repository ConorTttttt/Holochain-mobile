use anyhow::{ensure, Context, Result};
use base64::Engine as _;
use h2hc_protocol::LinkerId;
use imposter_android_native::{Network, Runtime, VerifiedRelease};
use serde_json::json;
use std::fs;
use std::path::PathBuf;

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    ensure!(
        matches!(args.len(), 4 | 6 | 7 | 10),
        "usage: imposter-native-probe <data-dir> <passphrase-file> <happ> <deployment.json> [<loopback-linker-url> <base64-linker-key> | --gateway|--gateway-loopback <url> <base64-linker-key> [<lobby-action> <lobby-code> <display-name>]]"
    );
    let data_dir = PathBuf::from(&args[0]);
    let passphrase_file = PathBuf::from(&args[1]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = fs::symlink_metadata(&passphrase_file)?;
        ensure!(
            metadata.is_file() && metadata.permissions().mode() & 0o077 == 0,
            "use a regular, private Lair passphrase file"
        );
    }
    let release = VerifiedRelease::verify(fs::read(&args[2])?, &fs::read(&args[3])?).await?;
    let arg = |index: usize| args[index].to_str().context("invalid UTF-8 argument");
    let linker = |index| -> Result<LinkerId> {
        let key = base64::engine::general_purpose::STANDARD.decode(arg(index)?)?;
        Ok(LinkerId(key.try_into().map_err(|_| {
            anyhow::anyhow!("expected a 32-byte linker key")
        })?))
    };
    let network = match args.len() {
        4 => Network::Offline,
        6 => Network::LoopbackFixture {
            url: arg(4)?.parse()?,
            linker: linker(5)?,
        },
        _ => {
            let url = arg(5)?.parse()?;
            let linker = linker(6)?;
            match arg(4)? {
                "--gateway" => {
                    let trust_anchor = std::env::var_os("IMPOSTER_GATEWAY_CA_DER")
                        .map(fs::read)
                        .transpose()
                        .context("read explicitly configured gateway CA")?;
                    Network::Authenticated {
                        url,
                        linker,
                        trust_anchor,
                    }
                }
                #[cfg(not(target_os = "android"))]
                "--gateway-loopback" => Network::AuthenticatedLoopback { url, linker },
                _ => anyhow::bail!("expected --gateway or --gateway-loopback"),
            }
        }
    };
    let passphrase = sodoken::LockedArray::from(fs::read(passphrase_file)?);
    let host = Runtime::start(&data_dir, passphrase, release, network).await?;
    let read = async {
        host.check_local_wasm().await?;
        if host.status.network == "loopback-fixture" {
            host.check_game_read().await?;
            Ok::<_, anyhow::Error>("passed")
        } else {
            Ok("skipped")
        }
    }
    .await;
    let admission = async {
        if matches!(
            host.status.network,
            "authenticated" | "authenticated-loopback"
        ) {
            host.check_gateway_admission().await?;
            Ok::<_, anyhow::Error>("passed")
        } else {
            Ok("skipped")
        }
    }
    .await;
    let lobby = async {
        if admission.is_err() {
            return Ok(None);
        }
        if args.len() == 10 {
            let evidence = host.join_lobby(arg(7)?.parse()?, arg(8)?, arg(9)?).await?;
            return Ok::<_, anyhow::Error>(Some(evidence));
        }
        Ok(None)
    }
    .await;
    let status = host.status.clone();
    host.shutdown().await?;
    println!(
        "{}",
        json!({"runtime": status, "local_wasm_ping": "passed", "get_game_state": read?, "gateway_admission": admission?, "lobby": lobby?})
    );
    Ok(())
}

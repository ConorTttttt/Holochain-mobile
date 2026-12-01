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
        args.len() == 4 || args.len() == 6,
        "usage: imposter-native-probe <data-dir> <passphrase-file> <happ> <deployment.json> [<loopback-linker-url> <base64-linker-key>]"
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
    let network = if let [_, _, _, _, url, key] = args.as_slice() {
        let key = base64::engine::general_purpose::STANDARD
            .decode(key.to_str().context("invalid linker key argument")?)?;
        Network::LoopbackFixture {
            url: url
                .to_str()
                .context("invalid linker URL argument")?
                .parse()?,
            linker: LinkerId(
                key.try_into()
                    .map_err(|_| anyhow::anyhow!("expected a 32-byte linker key"))?,
            ),
        }
    } else {
        Network::Offline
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
    let status = host.status.clone();
    host.shutdown().await?;
    println!(
        "{}",
        json!({"runtime": status, "local_wasm_ping": "passed", "get_game_state": read?})
    );
    Ok(())
}

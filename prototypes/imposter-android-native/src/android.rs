use super::{Network, Runtime, Status, VerifiedRelease};
use anyhow::{Context, Result};
use jni::{
    objects::{JByteArray, JObject, JString},
    sys::jstring,
    JNIEnv,
};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

struct ProcessRuntime {
    _executor: tokio::runtime::Runtime,
    _conductor: Runtime,
    status: Status,
}

static HOST: OnceLock<Mutex<Option<ProcessRuntime>>> = OnceLock::new();

fn start(
    directory: PathBuf,
    deployment: Vec<u8>,
    bundle: Vec<u8>,
    passphrase: sodoken::LockedArray,
) -> Result<Status> {
    let mut host = HOST
        .get_or_init(|| Mutex::new(None))
        .lock()
        .map_err(|_| anyhow::anyhow!("native runtime lock failed"))?;
    if let Some(host) = host.as_ref() {
        return Ok(host.status.clone());
    }
    let executor = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let conductor = executor.block_on(async {
        let release = VerifiedRelease::verify(bundle, &deployment).await?;
        let runtime = Runtime::start(&directory, passphrase, release, Network::Offline).await?;
        if let Err(error) = runtime.check_local_wasm().await {
            let _ = runtime.shutdown().await;
            return Err(error);
        }
        Ok::<_, anyhow::Error>(runtime)
    })?;
    let status = conductor.status.clone();
    *host = Some(ProcessRuntime {
        _executor: executor,
        _conductor: conductor,
        status: status.clone(),
    });
    Ok(status)
}

#[no_mangle]
pub extern "system" fn Java_dev_holochain_imposter_mobile_NativeBridge_start(
    mut env: JNIEnv,
    _receiver: JObject,
    directory: JString,
    deployment: JByteArray,
    bundle: JByteArray,
    passphrase: JByteArray,
) -> jstring {
    let result = (|| -> Result<Status> {
        let directory: String = env.get_string(&directory)?.into();
        let deployment = env.convert_byte_array(deployment)?;
        let bundle = env.convert_byte_array(bundle)?;
        let passphrase = sodoken::LockedArray::from(env.convert_byte_array(passphrase)?);
        start(directory.into(), deployment, bundle, passphrase).context("offline runtime probe")
    })();
    let response = match result {
        Ok(status) => serde_json::json!({ "ok": true, "runtime": status }),
        Err(error) => serde_json::json!({ "ok": false, "error": format!("{error:#}") }),
    };
    env.new_string(response.to_string())
        .map_or(std::ptr::null_mut(), JString::into_raw)
}

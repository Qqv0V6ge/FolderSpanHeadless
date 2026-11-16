#[allow(dead_code)]
#[path = "../tests/support/sftp_peer.rs"]
mod peer;
use std::{io::Write, path::PathBuf};
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let root = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or_else(|| anyhow::anyhow!("temporary state directory required"))?,
    );
    std::fs::create_dir_all(&root)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700))?;
    }
    let server = peer::Peer::start().await;
    let private = root.join("user-key");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&private)?;
    let pem = server
        .user_key
        .to_openssh(russh::keys::ssh_key::LineEnding::LF)?;
    file.write_all(pem.as_bytes())?;
    file.sync_all()?;
    println!(
        "{}",
        serde_json::json!({"port":server.port,"knownHosts":server.known_hosts(),"privateKeyPath":private,"fingerprint":server.host.fingerprint(russh::keys::HashAlg::Sha256).to_string()})
    );
    std::io::stdout().flush()?;
    tokio::signal::ctrl_c().await?;
    Ok(())
}

use anyhow::Result;
use folderspan_headless_rust::{
    config::{Config, Credentials, private_directory},
    instance_lock::InstanceLock,
    server,
};
use tokio_util::sync::CancellationToken;
fn main() -> Result<()> {
    let Some(mut config) = Config::parse(std::env::args().skip(1))? else {
        return Ok(());
    };
    private_directory(&config.data_dir)?;
    config.data_dir = folderspan_headless_rust::config::canonical_path(&config.data_dir)?;
    let jvm = server::jvm_data_dir()?;
    std::fs::create_dir_all(&jvm)?;
    let _jvm_lock = InstanceLock::acquire(&jvm.join("instance.lock"))?;
    let _own_lock = InstanceLock::acquire(&config.data_dir.join("instance.lock"))?;
    let (credentials, key) = Credentials::load(&config.data_dir, config.reset_key)?;
    if let Some(key) = key {
        println!("Web UI key (shown once): {key}");
    }
    if config.reset_key {
        return Ok(());
    }

    // Drop the runtime before the instance locks so blocking I/O finishes while the locks are held.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let cancel = CancellationToken::new();
        let signal = cancel.clone();
        #[cfg(unix)]
        {
            let mut interrupt =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
            let mut term =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
            tokio::spawn(async move {
                tokio::select! {_=interrupt.recv()=>{},_=term.recv()=>{}}
                signal.cancel();
            });
        }
        #[cfg(not(unix))]
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            signal.cancel();
        });
        let app = server::App::new(config.clone(), credentials)?;
        let listener = folderspan_headless_rust::listeners::bind_public(config.port)?;
        println!(
            "FolderSpanHeadlessRust v1: http://localhost:{} and https://localhost:{}",
            listener.local_addr()?.port(),
            listener.local_addr()?.port()
        );
        server::serve(listener, app, cancel).await
    })
}

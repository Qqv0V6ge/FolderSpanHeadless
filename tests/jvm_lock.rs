#![cfg(target_os = "linux")]
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::timeout,
};
#[tokio::test]
#[ignore = "requires FOLDERSPAN_JAVA pointing to a full JDK"]
async fn jvm_filechannel_and_rust_lock_exclude_each_other() {
    let java = std::env::var("FOLDERSPAN_JAVA").expect("set FOLDERSPAN_JAVA");
    let root = tempfile::tempdir_in(
        folderspan_headless_rust::config::canonical_path(&std::env::temp_dir()).unwrap(),
    )
    .unwrap();
    let xdg = root.path().join("xdg");
    let jvm = xdg.join("FolderSpan");
    std::fs::create_dir_all(&jvm).unwrap();
    let lock = jvm.join("instance.lock");
    let own = root.path().join("rust");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/LockProbe.java");
    let mut holder = Command::new(&java)
        .arg(&fixture)
        .arg(&lock)
        .arg("hold")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut output = BufReader::new(holder.stdout.take().unwrap()).lines();
    assert_eq!(
        timeout(Duration::from_secs(20), output.next_line())
            .await
            .unwrap()
            .unwrap()
            .as_deref(),
        Some("LOCKED")
    );
    let blocked = Command::new(env!("CARGO_BIN_EXE_folderspan-headless-rust"))
        .arg("--data-dir")
        .arg(&own)
        .arg("--reset-web-ui-key")
        .env("XDG_DATA_HOME", &xdg)
        .output()
        .await
        .unwrap();
    assert!(!blocked.status.success());
    assert!(!own.join("web-ui-key.sha256").exists());
    holder.stdin.take().unwrap().write_all(b"x").await.unwrap();
    assert!(holder.wait().await.unwrap().success());
    let mut native = Command::new(env!("CARGO_BIN_EXE_folderspan-headless-rust"))
        .arg("--data-dir")
        .arg(&own)
        .arg("--port")
        .arg("0")
        .env("XDG_DATA_HOME", &xdg)
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut output = BufReader::new(native.stdout.take().unwrap()).lines();
    timeout(Duration::from_secs(25), async {
        while let Some(line) = output.next_line().await.unwrap() {
            if line.starts_with("FolderSpanHeadlessRust v1:") {
                return;
            }
        }
        panic!("native runtime exited before listening");
    })
    .await
    .unwrap();
    let blocked = Command::new(&java)
        .arg(&fixture)
        .arg(&lock)
        .arg("try")
        .output()
        .await
        .unwrap();
    assert_eq!(blocked.status.code(), Some(3));
    unsafe {
        libc::kill(native.id().unwrap() as i32, libc::SIGINT);
    }
    assert!(
        timeout(Duration::from_secs(10), native.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
    let released = Command::new(java)
        .arg(fixture)
        .arg(lock)
        .arg("try")
        .output()
        .await
        .unwrap();
    assert!(released.status.success());
}

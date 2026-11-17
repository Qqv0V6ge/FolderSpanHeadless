use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::timeout,
};

#[test]
#[ignore = "internal child probe for the cross-platform JVM lock test"]
fn lock_probe() {
    let path = std::env::var_os("FOLDERSPAN_TEST_LOCK_PATH").expect("child lock path");
    let _lock =
        match folderspan_headless_rust::instance_lock::InstanceLock::acquire(Path::new(&path)) {
            Ok(lock) => lock,
            Err(_) => std::process::exit(3),
        };
    println!("LOCKED");
    if std::env::var("FOLDERSPAN_TEST_LOCK_MODE").as_deref() == Ok("hold") {
        use std::io::{Read, Write};
        std::io::stdout().flush().unwrap();
        std::io::stdin().read_exact(&mut [0]).unwrap();
    }
}

#[tokio::test]
#[ignore = "requires FOLDERSPAN_JAVA pointing to a full JDK"]
async fn jvm_and_rust_system_locks_are_mutually_exclusive() {
    let java = std::env::var_os("FOLDERSPAN_JAVA").expect("set FOLDERSPAN_JAVA");
    let root = tempfile::tempdir_in(
        folderspan_headless_rust::config::canonical_path(&std::env::temp_dir()).unwrap(),
    )
    .unwrap();
    let lock = root.path().join("实例 lock 文件");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/LockProbe.java");
    for rust_holds in [false, true] {
        let mut native = Command::new(std::env::current_exe().unwrap());
        native
            .args(["--exact", "lock_probe", "--ignored", "--nocapture"])
            .env("FOLDERSPAN_TEST_LOCK_PATH", &lock)
            .env(
                "FOLDERSPAN_TEST_LOCK_MODE",
                if rust_holds { "hold" } else { "try" },
            );
        let mut jvm = Command::new(&java);
        jvm.arg(&fixture)
            .arg(&lock)
            .arg(if rust_holds { "try" } else { "hold" });
        let (holder, contender) = if rust_holds {
            (&mut native, &mut jvm)
        } else {
            (&mut jvm, &mut native)
        };
        let mut holder = holder
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut output = BufReader::new(holder.stdout.take().unwrap()).lines();
        timeout(Duration::from_secs(30), async {
            while let Some(line) = output.next_line().await.unwrap() {
                if line.ends_with("LOCKED") {
                    return;
                }
            }
            panic!("holder exited before taking the lock");
        })
        .await
        .unwrap();
        let blocked = timeout(Duration::from_secs(30), contender.output())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(blocked.status.code(), Some(3), "{blocked:?}");
        holder.stdin.take().unwrap().write_all(b"x").await.unwrap();
        assert!(
            timeout(Duration::from_secs(10), holder.wait())
                .await
                .unwrap()
                .unwrap()
                .success()
        );
        let released = timeout(Duration::from_secs(30), contender.output())
            .await
            .unwrap()
            .unwrap();
        assert!(released.status.success(), "{released:?}");
    }
}

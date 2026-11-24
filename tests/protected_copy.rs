#![cfg(target_os = "linux")]

use std::{fs, os::unix::fs::PermissionsExt, process::Command};

fn binary() -> Command {
    Command::new(env!("CARGO_BIN_EXE_folderspan-headless"))
}

#[test]
fn rejects_unsafe_batch_identifier() -> anyhow::Result<()> {
    let data = tempfile::tempdir()?;
    let result = binary()
        .args(["protected-copy", "status", "--data-dir"])
        .arg(data.path())
        .args(["--batch", "../outside"])
        .output()?;
    assert_eq!(result.status.code(), Some(2));
    assert!(!data.path().join("protected-copy").exists());
    Ok(())
}

#[test]
fn insecure_profile_is_rejected_without_echoing_secrets() -> anyhow::Result<()> {
    let data = tempfile::tempdir()?;
    let profile = data.path().join("profile.json");
    let sentinel = "protected-copy-secret-test";
    fs::write(&profile, sentinel)?;
    fs::set_permissions(&profile, fs::Permissions::from_mode(0o644))?;
    let result = binary()
        .args(["protected-copy", "qualify", "--data-dir"])
        .arg(data.path())
        .arg("--profile")
        .arg(&profile)
        .output()?;
    assert_eq!(result.status.code(), Some(2));
    assert!(!String::from_utf8_lossy(&result.stdout).contains(sentinel));
    assert!(!String::from_utf8_lossy(&result.stderr).contains(sentinel));
    Ok(())
}

#[path = "support/protected_copy_peer.rs"]
mod peer;

use anyhow::{Context, Result, ensure};
use axum::body::Bytes;
use peer::{Fault, Peer, ReadMode, State};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Output,
    time::Duration,
};
use tempfile::TempDir;

const DIRECT: &str = "pilot/direct.bin";
const MULTIPART: &str = "pilot/sub/multipart.bin";
const SMB_PASSWORD: &str = "samba-test-secret";
const ACCESS: &str = "isolated-test-access";
const SECRET: &str = "isolated-test-secret";

struct Pilot {
    root: TempDir,
    data: PathBuf,
    profile: PathBuf,
}

impl Pilot {
    fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let data = root.path().join("data");
        fs::create_dir(&data)?;
        fs::set_permissions(&data, fs::Permissions::from_mode(0o700))?;
        let profile = root.path().join("profile.json");
        Ok(Self {
            root,
            data,
            profile,
        })
    }

    fn profile(&self, peer: &Peer, smb: &str) -> Value {
        json!({
            "smb": {"host": smb, "share": "source", "username": "root", "password": SMB_PASSWORD},
            "s3": {
                "endpoint": peer.endpoint, "region": "us-east-1", "bucket": "test-bucket",
                "prefix": "pilot", "forcePathStyle": true,
                "accessKeyId": ACCESS, "secretAccessKey": SECRET, "caCertificate": peer.cert
            }
        })
    }

    fn write_profile(&self, profile: &Value) -> Result<()> {
        fs::write(&self.profile, serde_json::to_vec(profile)?)?;
        fs::set_permissions(&self.profile, fs::Permissions::from_mode(0o600))?;
        Ok(())
    }

    fn command(&self, action: &str, batch: Option<&str>) -> tokio::process::Command {
        let mut command = tokio::process::Command::from(binary());
        command
            .kill_on_drop(true)
            .args(["protected-copy", action, "--data-dir"])
            .arg(&self.data);
        if action != "status" {
            command.arg("--profile").arg(&self.profile);
        }
        if let Some(id) = batch {
            command.args(["--batch", id]);
        }
        command
    }

    async fn call(&self, action: &str, batch: Option<&str>, exit: i32) -> Result<Value> {
        let result = tokio::time::timeout(
            Duration::from_secs(60),
            self.command(action, batch).output(),
        )
        .await??;
        check_output(&result, exit)
    }

    fn record(&self, batch: &str, index: usize) -> PathBuf {
        self.data
            .join(format!("protected-copy/batches/{batch}/file-{index}.json"))
    }
}

fn check_output(result: &Output, exit: i32) -> Result<Value> {
    let stdout = std::str::from_utf8(&result.stdout)?;
    let stderr = std::str::from_utf8(&result.stderr)?;
    for secret in [SMB_PASSWORD, ACCESS, SECRET] {
        assert!(
            !stdout.contains(secret) && !stderr.contains(secret),
            "credential leaked"
        );
    }
    assert_eq!(
        result.status.code(),
        Some(exit),
        "stdout={stdout}, stderr={stderr}"
    );
    Ok(if stdout.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(stdout)?
    })
}

fn assert_files(value: &Value, expected: &[(&str, &str, Option<&str>)]) {
    let files = value["files"].as_array().expect("files");
    let mut counts = std::collections::BTreeMap::new();
    assert_eq!(files.len(), expected.len(), "{value}");
    for (path, status, reason) in expected {
        let file = files
            .iter()
            .find(|file| file["relativePath"] == *path)
            .expect(path);
        assert_eq!(file["status"], *status, "{file}");
        assert_eq!(file["reasonCode"].as_str(), *reason, "{file}");
        assert_eq!(file["description"].is_string(), reason.is_some(), "{file}");
        *counts.entry(*status).or_insert(0) += 1;
    }
    assert_eq!(value["counts"], json!(counts));
}

fn writes(state: &State, key: &str) -> usize {
    state
        .requests
        .iter()
        .filter(|(op, path)| path == key && matches!(op.as_str(), "put" | "complete"))
        .count()
}

fn batch_requests(state: &State) -> usize {
    state
        .requests
        .iter()
        .filter(|(_, path)| !path.starts_with("pilot/_folderspan-a0-probe/"))
        .count()
}

#[tokio::test]
async fn qualification_is_required_and_bound_to_connection() -> Result<()> {
    let peer = Peer::start().await?;
    let pilot = Pilot::new()?;
    let mut profile = pilot.profile(&peer, "127.0.0.1:1");
    pilot.write_profile(&profile)?;
    pilot.call("start", Some("absent"), 2).await?;
    assert!(peer.state.lock().unwrap().requests.is_empty());

    let result = pilot.call("qualify", None, 0).await?;
    assert_eq!(result["qualified"], true);
    let keys = result["probeKeys"].as_array().context("probe keys")?;
    assert_eq!(keys.len(), 2);
    {
        let state = peer.state.lock().unwrap();
        for key in keys {
            let key = key.as_str().unwrap();
            assert_eq!(writes(&state, key), 2);
            assert!(state.objects[key].iter().all(|byte| *byte == 17));
        }
        assert_eq!(batch_requests(&state), 0, "{:?}", state.requests);
    }
    for (field, value) in [
        ("prefix", json!("another-prefix")),
        ("accessKeyId", json!("different-id")),
        ("sessionToken", json!("different-token")),
        ("secretAccessKey", json!("different-secret")),
    ] {
        let mut changed = profile.clone();
        changed["s3"][field] = value;
        pilot.write_profile(&changed)?;
        pilot.call("start", Some("scope-mismatch"), 2).await?;
    }
    pilot.write_profile(&profile)?;
    peer.state.lock().unwrap().deny_missing = true;
    let failed = pilot.call("qualify", None, 2).await?;
    assert_eq!(failed["reasonCode"], "missing_check_failed");
    pilot.call("start", Some("no-longer-qualified"), 2).await?;
    profile["s3"]["endpoint"] = json!(peer.endpoint.replacen("https://", "http://", 1));
    pilot.write_profile(&profile)?;
    pilot.call("qualify", None, 2).await?;
    fs::remove_file(&pilot.profile)?;
    let actual = pilot.root.path().join("private.json");
    fs::write(&actual, b"{}")?;
    fs::set_permissions(&actual, fs::Permissions::from_mode(0o600))?;
    std::os::unix::fs::symlink(&actual, &pilot.profile)?;
    pilot.call("qualify", None, 2).await?;
    assert_eq!(batch_requests(&peer.state.lock().unwrap()), 0);
    Ok(())
}

struct Samba(String);

impl Drop for Samba {
    fn drop(&mut self) {
        let _ = Command::new("podman").args(["rm", "-f", &self.0]).output();
    }
}

impl Samba {
    async fn start(image: &str, lab: &Path) -> Result<(Self, String)> {
        let config = r#"[global]
server role = standalone server
security = user
server signing = mandatory
server min protocol = SMB2
map to guest = Never
follow symlinks = no
wide links = no
mangled names = no
log file = /tmp/samba.log
[source]
path = /lab/source
read only = yes
valid users = root
"#;
        fs::write(lab.join("smb.conf"), config)?;
        let volume = format!("{}:/lab:Z", lab.display());
        let output = Command::new("podman")
            .args(["run", "--rm", "-d", "--pull=never", "-p", "127.0.0.1::445", "-v", &volume, image, "sh", "-ec"])
            .arg(format!("printf '%s\\n%s\\n' '{SMB_PASSWORD}' '{SMB_PASSWORD}' | smbpasswd -s -a -c /lab/smb.conf root && exec smbd -F --no-process-group -s /lab/smb.conf"))
            .output()?;
        ensure!(
            output.status.success(),
            "podman: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let samba = Self(String::from_utf8(output.stdout)?.trim().to_owned());
        let address = Command::new("podman")
            .args(["port", &samba.0, "445/tcp"])
            .output()?;
        ensure!(
            address.status.success(),
            "port: {}",
            String::from_utf8_lossy(&address.stderr)
        );
        let address = String::from_utf8(address.stdout)?.trim().to_owned();
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                if tokio::net::TcpStream::connect(&address).await.is_ok() {
                    // The forwarding socket may be bound before Samba starts accepting SMB.
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .context("Samba did not start")?;
        Ok((samba, address))
    }
}

#[tokio::test]
#[ignore = "requires a local podman Samba image; set FOLDERSPAN_TEST_SAMBA_IMAGE"]
async fn samba_copy_conflicts_and_process_recovery() -> Result<()> {
    let image =
        std::env::var("FOLDERSPAN_TEST_SAMBA_IMAGE").context("set FOLDERSPAN_TEST_SAMBA_IMAGE")?;
    let peer = Peer::start().await?;
    let pilot = Pilot::new()?;
    let lab = tempfile::tempdir()?;
    let source = lab.path().join("source");
    fs::create_dir(&source)?;
    let (_samba, address) = Samba::start(&image, lab.path()).await?;
    let profile = pilot.profile(&peer, &address);
    pilot.write_profile(&profile)?;
    pilot.call("qualify", None, 0).await?;
    let empty = pilot.call("start", Some("empty"), 0).await?;
    assert_files(&empty, &[]);
    assert_eq!(batch_requests(&peer.state.lock().unwrap()), 0);

    let direct = Bytes::from(vec![17; 4096]);
    let multipart = Bytes::from(vec![31; 16 * 1024 * 1024]);
    fs::create_dir(source.join("sub"))?;
    fs::write(source.join("direct.bin"), &direct)?;
    fs::write(source.join("sub/multipart.bin"), &multipart)?;
    let result = pilot.call("start", Some("normal"), 0).await?;
    assert_files(
        &result,
        &[
            ("direct.bin", "copied", None),
            ("sub/multipart.bin", "copied", None),
        ],
    );
    assert_eq!(result, pilot.call("status", Some("normal"), 0).await?);
    assert_eq!(result, pilot.call("resume", Some("normal"), 0).await?);
    assert_eq!(result, pilot.call("start", Some("normal"), 3).await?);
    let mut other_source = profile.clone();
    other_source["smb"]["share"] = json!("different-share");
    pilot.write_profile(&other_source)?;
    pilot.call("resume", Some("normal"), 2).await?;
    pilot.write_profile(&profile)?;
    {
        let state = peer.state.lock().unwrap();
        for (key, value) in [(DIRECT, &direct), (MULTIPART, &multipart)] {
            assert_eq!(&state.objects[key], value);
            assert_eq!(writes(&state, key), 1);
        }
    }

    for (batch, matched) in [
        ("existing-direct", DIRECT),
        ("existing-multipart", MULTIPART),
    ] {
        let (conflict, value) = if matched == DIRECT {
            (MULTIPART, &direct)
        } else {
            (DIRECT, &multipart)
        };
        {
            let mut state = peer.state.lock().unwrap();
            state.objects.insert(matched.into(), value.clone());
            state
                .objects
                .insert(conflict.into(), Bytes::from_static(b"original"));
        }
        let result = pilot.call("start", Some(batch), 3).await?;
        for (file, key) in result["files"]
            .as_array()
            .unwrap()
            .iter()
            .zip([DIRECT, MULTIPART])
        {
            assert_eq!(
                file["status"],
                if key == matched {
                    "matched"
                } else {
                    "conflict"
                }
            );
        }
        let state = peer.state.lock().unwrap();
        assert_eq!(&state.objects[conflict][..], b"original");
        assert_eq!(writes(&state, DIRECT), 1);
        assert_eq!(writes(&state, MULTIPART), 1);
    }

    for (batch, matched) in [("race-direct", DIRECT), ("race-multipart", MULTIPART)] {
        {
            let mut state = peer.state.lock().unwrap();
            for key in [DIRECT, MULTIPART] {
                state.objects.remove(key);
                state.faults.insert(key.into(), Fault::Race);
            }
            state.race_body.insert(
                matched.into(),
                if matched == DIRECT {
                    direct.clone()
                } else {
                    multipart.clone()
                },
            );
        }
        let result = pilot.call("start", Some(batch), 3).await?;
        for (file, key) in result["files"]
            .as_array()
            .unwrap()
            .iter()
            .zip([DIRECT, MULTIPART])
        {
            assert_eq!(
                file["status"],
                if key == matched {
                    "matched"
                } else {
                    "conflict"
                }
            );
        }
        let state = peer.state.lock().unwrap();
        let conflict = if matched == DIRECT { MULTIPART } else { DIRECT };
        assert_eq!(&state.objects[conflict][..], b"concurrent content");
    }

    {
        let mut state = peer.state.lock().unwrap();
        for (key, fault) in [
            (DIRECT, Fault::RejectAndDeny),
            (MULTIPART, Fault::RaceAndTruncate),
        ] {
            state.objects.remove(key);
            state.faults.insert(key.into(), fault);
        }
    }
    let result = pilot.call("start", Some("reject-unreadable"), 3).await?;
    assert_files(
        &result,
        &[
            ("direct.bin", "needs_review", Some("target_unavailable")),
            (
                "sub/multipart.bin",
                "needs_review",
                Some("target_unavailable"),
            ),
        ],
    );
    {
        let mut state = peer.state.lock().unwrap();
        // A later missing response is still insufficient to reconcile the rejected attempt.
        state.reads.insert(DIRECT.into(), ReadMode::Missing);
        state.reads.insert(MULTIPART.into(), ReadMode::Denied);
    }
    let result = pilot.call("resume", Some("reject-unreadable"), 3).await?;
    assert_files(
        &result,
        &[
            ("direct.bin", "needs_review", Some("target_unavailable")),
            (
                "sub/multipart.bin",
                "needs_review",
                Some("target_unavailable"),
            ),
        ],
    );

    {
        let mut state = peer.state.lock().unwrap();
        state.reads.clear();
        for key in [DIRECT, MULTIPART] {
            state.objects.remove(key);
            state.faults.insert(key.into(), Fault::LostResponse);
        }
    }
    let expect_pending = [
        ("direct.bin", "needs_review", Some("submission_uncertain")),
        (
            "sub/multipart.bin",
            "needs_review",
            Some("submission_uncertain"),
        ),
    ];
    let result = pilot.call("start", Some("lost"), 3).await?;
    assert_files(&result, &expect_pending);
    let before = {
        let mut state = peer.state.lock().unwrap();
        state.reads.insert(DIRECT.into(), ReadMode::Missing);
        state.reads.insert(MULTIPART.into(), ReadMode::Truncated);
        [writes(&state, DIRECT), writes(&state, MULTIPART)]
    };
    assert_files(
        &pilot.call("resume", Some("lost"), 3).await?,
        &expect_pending,
    );
    peer.state.lock().unwrap().reads.clear();
    let result = pilot.call("resume", Some("lost"), 0).await?;
    assert_files(
        &result,
        &[
            ("direct.bin", "matched", None),
            ("sub/multipart.bin", "matched", None),
        ],
    );
    {
        let mut state = peer.state.lock().unwrap();
        assert_eq!([writes(&state, DIRECT), writes(&state, MULTIPART)], before);
        assert_eq!(state.objects[DIRECT], direct);
        assert_eq!(state.objects[MULTIPART], multipart);
        state.objects.remove(DIRECT);
    }
    let result = pilot.call("resume", Some("lost"), 3).await?;
    assert_files(
        &result,
        &[
            (
                "direct.bin",
                "matched",
                Some("previously_confirmed_target_changed"),
            ),
            ("sub/multipart.bin", "matched", None),
        ],
    );

    let before = {
        let mut state = peer.state.lock().unwrap();
        state.objects.insert(DIRECT.into(), direct.clone());
        state.objects.remove(MULTIPART);
        state.faults.insert(MULTIPART.into(), Fault::BeforeCommit);
        writes(&state, MULTIPART)
    };
    let result = pilot.call("start", Some("retry"), 3).await?;
    assert_files(
        &result,
        &[
            ("direct.bin", "matched", None),
            ("sub/multipart.bin", "not_submitted", Some("not_submitted")),
        ],
    );
    fs::write(source.join("sub/multipart.bin"), b"changed version")?;
    let result = pilot.call("resume", Some("retry"), 3).await?;
    assert_files(
        &result,
        &[
            ("direct.bin", "matched", None),
            (
                "sub/multipart.bin",
                "source_unavailable",
                Some("source_version_changed"),
            ),
        ],
    );
    assert_eq!(writes(&peer.state.lock().unwrap(), MULTIPART), before);
    fs::write(source.join("sub/multipart.bin"), &multipart)?;
    let result = pilot.call("resume", Some("retry"), 0).await?;
    assert_files(
        &result,
        &[
            ("direct.bin", "matched", None),
            ("sub/multipart.bin", "copied", None),
        ],
    );
    assert_eq!(writes(&peer.state.lock().unwrap(), MULTIPART), before + 1);

    {
        let mut state = peer.state.lock().unwrap();
        state.objects.remove(MULTIPART);
        state.faults.insert(MULTIPART.into(), Fault::EmbeddedError);
    }
    let result = pilot.call("start", Some("embedded"), 3).await?;
    assert_files(
        &result,
        &[
            ("direct.bin", "matched", None),
            (
                "sub/multipart.bin",
                "needs_review",
                Some("submission_uncertain"),
            ),
        ],
    );

    let marker = pilot.root.path().join("commit-reached");
    {
        let mut state = peer.state.lock().unwrap();
        state.objects.remove(DIRECT);
        state.objects.insert(MULTIPART.into(), multipart.clone());
        state.hold_before_commit = Some(marker.clone());
    }
    let mut process = pilot.command("start", Some("stopped")).spawn()?;
    tokio::time::timeout(Duration::from_secs(10), async {
        while !marker.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .context("the submit checkpoint did not reach the peer")?;
    let status = pilot.call("status", Some("stopped"), 0).await?;
    let busy = pilot.call("resume", Some("stopped"), 3).await?;
    assert_eq!(status, busy);
    process.kill().await?;
    let before = writes(&peer.state.lock().unwrap(), DIRECT);
    let result = pilot.call("resume", Some("stopped"), 3).await?;
    assert_files(
        &result,
        &[
            ("direct.bin", "needs_review", Some("submission_uncertain")),
            ("sub/multipart.bin", "matched", None),
        ],
    );
    assert_eq!(writes(&peer.state.lock().unwrap(), DIRECT), before);

    let record = pilot.record("stopped", 1);
    assert!(record.exists(), "{}", record.display());
    fs::write(record, b"{ corrupt")?;
    let snapshot = batch_requests(&peer.state.lock().unwrap());
    pilot.call("status", Some("stopped"), 1).await?;
    pilot.call("resume", Some("stopped"), 1).await?;
    assert_eq!(batch_requests(&peer.state.lock().unwrap()), snapshot);

    let shim_source = pilot.root.path().join("fail-sync.c");
    let shim = pilot.root.path().join("fail-sync.so");
    fs::write(
        &shim_source,
        r#"
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

int fsync(int fd) {
    char descriptor[64], path[4096];
    snprintf(descriptor, sizeof(descriptor), "/proc/self/fd/%d", fd);
    ssize_t n = readlink(descriptor, path, sizeof(path) - 1);
    if (n >= 0) {
        path[n] = 0;
        const char *ending = "/protected-copy/batches/sync-failure";
        if ((size_t)n >= strlen(ending) && !strcmp(path + n - strlen(ending), ending)) {
            strncat(path, "/file-0.json", sizeof(path) - (size_t)n - 1);
            FILE *record = fopen(path, "r");
            if (record) {
                char data[2048];
                size_t count = fread(data, 1, sizeof(data) - 1, record);
                fclose(record);
                data[count] = 0;
                if (strstr(data, "\"submission\":\"unknown\"")) {
                    errno = EIO;
                    return -1;
                }
            }
        }
    }
    int (*real_fsync)(int) = dlsym(RTLD_NEXT, "fsync");
    return real_fsync(fd);
}
"#,
    )?;
    let compile = Command::new("cc")
        .args(["-shared", "-fPIC"])
        .arg(&shim_source)
        .arg("-o")
        .arg(&shim)
        .arg("-ldl")
        .output()?;
    ensure!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let before = writes(&peer.state.lock().unwrap(), DIRECT);
    let failure = pilot
        .command("start", Some("sync-failure"))
        .env("LD_PRELOAD", shim)
        .output()
        .await?;
    check_output(&failure, 1)?;
    let status = pilot.call("status", Some("sync-failure"), 0).await?;
    assert_eq!(status["files"][0]["status"], "needs_review");
    assert_eq!(writes(&peer.state.lock().unwrap(), DIRECT), before);

    fs::write(source.join(" unmappable.bin"), b"no space trimming")?;
    fs::write(lab.path().join("outside"), b"outside source")?;
    std::os::unix::fs::symlink(lab.path().join("outside"), source.join("outside-link"))?;
    fs::create_dir(source.join("_folderspan-a0-probe"))?;
    fs::write(source.join("_folderspan-a0-probe/reserved"), b"reserved")?;
    {
        let mut state = peer.state.lock().unwrap();
        state.objects.insert(DIRECT.into(), direct.clone());
        state.objects.insert(MULTIPART.into(), multipart.clone());
    }
    let snapshot = batch_requests(&peer.state.lock().unwrap());
    let result = pilot.call("start", Some("mapping"), 3).await?;
    for name in [" unmappable.bin", "_folderspan-a0-probe"] {
        let file = result["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["relativePath"] == name)
            .unwrap_or_else(|| panic!("missing {name:?} in {result}"));
        assert_eq!(file["reasonCode"], "unmappable_name", "{result}");
    }
    assert!(
        result["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|file| file["relativePath"] != "outside-link"
                || file["status"] == "source_unavailable")
    );
    assert_eq!(batch_requests(&peer.state.lock().unwrap()), snapshot + 2);
    let state = peer.state.lock().unwrap();
    assert!(
        !state
            .requests
            .iter()
            .any(|(op, _)| matches!(op.as_str(), "out-of-scope" | "unexpected" | "bad-condition"))
    );
    assert!(
        state
            .requests
            .iter()
            .any(|(op, key)| op == "abort" && key == MULTIPART)
    );
    assert_eq!(fs::read(source.join("direct.bin"))?, direct);
    assert_eq!(fs::read(source.join("sub/multipart.bin"))?, multipart);
    Ok(())
}

use folderspan_headless::{
    config::canonical_path, files::FilePolicy, reply::Reply, session::Session,
};
use serde_json::{Value, json};
use std::path::Path;

#[test]
fn path_boundary_accepts_an_exact_file_root_without_following_links() {
    let root = tempfile::tempdir_in(canonical_path(&std::env::temp_dir()).unwrap()).unwrap();
    let session = Session::new(root.path()).unwrap();
    let policy = FilePolicy { private: vec![] };
    let inside_boundary = |root: &Path, target: &Path, allow_missing| {
        let body = json!({"root":root,"path":target,"allowMissing":allow_missing});
        let reply = policy
            .handle(
                "POST",
                "/api/web-ui/platform/files/boundary",
                &serde_json::to_vec(&body).unwrap(),
                &session,
            )
            .unwrap();
        serde_json::from_slice::<bool>(&reply.body).unwrap()
    };
    let file = root.path().join("shared.txt");
    std::fs::write(&file, b"shared").unwrap();
    let missing = root.path().join("missing.txt");
    assert!(inside_boundary(&file, &file, false));
    assert!(!inside_boundary(&file, &file.join("child"), true));
    assert!(!inside_boundary(&file, &missing, true));
    assert!(!inside_boundary(&missing, &missing, true));
    assert!(inside_boundary(root.path(), &missing, true));
    #[cfg(unix)]
    {
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(!inside_boundary(&link, &link, false));
        assert!(!inside_boundary(root.path(), &link, false));
    }
}

#[test]
fn file_and_directory_rename_move_are_handle_relative_and_never_replace() {
    let root = tempfile::tempdir_in(canonical_path(&std::env::temp_dir()).unwrap()).unwrap();
    let private = root.path().join("private");
    std::fs::create_dir(&private).unwrap();
    std::fs::write(private.join("credential"), b"secret").unwrap();
    let session = Session::new(&private).unwrap();
    let policy = FilePolicy {
        private: vec![private.clone()],
    };
    let a = root.path().join("source");
    let b = root.path().join("destination");
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    let call = |operation: &str, value: Value| {
        policy.handle(
            "POST",
            &format!("/api/web-ui/platform/files/{operation}"),
            &serde_json::to_vec(&value).unwrap(),
            &session,
        )
    };
    let source = a.join("中文.txt");
    std::fs::write(&source, b"original").unwrap();
    call(
        "rename",
        json!({"path":a,"oldName":"中文.txt","newName":"renamed-文.txt"}),
    )
    .unwrap();
    let renamed = a.join("renamed-文.txt");
    assert!(!source.exists());
    assert_eq!(std::fs::read(&renamed).unwrap(), b"original");
    std::fs::write(a.join("occupied"), b"keep").unwrap();
    let error = call(
        "rename",
        json!({"path":a,"oldName":"renamed-文.txt","newName":"occupied"}),
    )
    .unwrap_err();
    assert_eq!(Reply::from_error(error).status, 409);
    assert_eq!(std::fs::read(a.join("occupied")).unwrap(), b"keep");
    assert_eq!(std::fs::read(&renamed).unwrap(), b"original");
    let moved = b.join("moved");
    call("move", json!({"from":renamed,"to":moved})).unwrap();
    assert!(!renamed.exists());
    assert_eq!(std::fs::read(&moved).unwrap(), b"original");
    assert!(call("move", json!({"from":moved,"to":private.join("new")})).is_err());
    assert!(
        call(
            "move",
            json!({"from":root.path(),"to":root.path().join("ancestor")})
        )
        .is_err()
    );
    assert_eq!(std::fs::read(&moved).unwrap(), b"original");
    assert_eq!(
        std::fs::read(private.join("credential")).unwrap(),
        b"secret"
    );
    let directory = a.join("directory");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(directory.join("child"), b"child").unwrap();
    call(
        "rename",
        json!({"path":a,"oldName":"directory","newName":"renamed-dir"}),
    )
    .unwrap();
    let moved_dir = b.join("moved-dir");
    call("move", json!({"from":a.join("renamed-dir"),"to":moved_dir})).unwrap();
    assert_eq!(std::fs::read(moved_dir.join("child")).unwrap(), b"child");
}

#[cfg(windows)]
#[test]
fn windows_junction_parents_and_leaf_are_not_renamed_or_followed() {
    let root = tempfile::tempdir_in(canonical_path(&std::env::temp_dir()).unwrap()).unwrap();
    let private = root.path().join("private");
    std::fs::create_dir(&private).unwrap();
    std::fs::write(private.join("credential"), b"secret").unwrap();
    let alias = root.path().join("alias");
    let result = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(&alias)
        .arg(&private)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "junction fixture failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let session = Session::new(&private).unwrap();
    let policy = FilePolicy {
        private: vec![private.clone()],
    };
    for from in [&alias, &alias.join("credential")] {
        let result = policy.handle(
            "POST",
            "/api/web-ui/platform/files/move",
            &serde_json::to_vec(&json!({"from":from,"to":root.path().join("moved")})).unwrap(),
            &session,
        );
        assert!(result.is_err());
    }
    assert_eq!(
        std::fs::read(private.join("credential")).unwrap(),
        b"secret"
    );
    std::fs::remove_dir(&alias).unwrap();
}

#[test]
fn file_metadata_uses_extensions_and_updates_readonly_files_and_directories() {
    let root = tempfile::tempdir_in(canonical_path(&std::env::temp_dir()).unwrap()).unwrap();
    let private = root.path().join("private");
    std::fs::create_dir(&private).unwrap();
    let session = Session::new(&private).unwrap();
    let policy = FilePolicy {
        private: vec![private],
    };
    let file = root.path().join("picture.JPG");
    let directory = root.path().join("sample");
    std::fs::write(&file, b"file contents").unwrap();
    std::fs::create_dir(&directory).unwrap();
    let permissions = file.metadata().unwrap().permissions();
    let mut readonly = permissions.clone();
    readonly.set_readonly(true);
    std::fs::set_permissions(&file, readonly).unwrap();

    let millis = 1_600_000_500_000_u64;
    let expected = std::time::UNIX_EPOCH + std::time::Duration::from_millis(millis);
    let result = (|| -> anyhow::Result<()> {
        for path in [&file, &directory] {
            policy.handle(
                "POST",
                "/api/web-ui/platform/files/set-modified-time",
                &serde_json::to_vec(&json!({"path":path,"millis":millis}))?,
                &session,
            )?;
            anyhow::ensure!(
                path.metadata()?.modified()? == expected,
                "timestamp differs for {path:?}"
            );
        }
        anyhow::ensure!(
            file.metadata()?.permissions().readonly(),
            "file write permissions changed"
        );
        Ok(())
    })();
    std::fs::set_permissions(&file, permissions).unwrap();
    result.unwrap();

    let get = |operation: &str, path: &std::path::Path| {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("path", path.to_str().unwrap())
            .finish();
        let reply = policy
            .handle(
                "GET",
                &format!("/api/web-ui/platform/files/{operation}?{query}"),
                b"",
                &session,
            )
            .unwrap();
        serde_json::from_slice::<Value>(&reply.body).unwrap()
    };
    let file_info = get("details", &file);
    assert_eq!(file_info["mineType"], ".jpg");
    assert!(!file_info["user"].as_str().unwrap().is_empty());
    assert_eq!(get("details", &directory)["size"], -1);
    assert_eq!(get("canonical", &file), json!(file));
}

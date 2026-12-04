use std::process::Command;

#[test]
fn reports_the_application_version() {
    let output = Command::new(env!("CARGO_BIN_EXE_folderspan-headless"))
        .arg("--version")
        .output()
        .expect("start the installed command");
    assert!(output.status.success());
    let output = String::from_utf8(output.stdout).expect("UTF-8 version response");
    let version = concat!(" v", env!("CARGO_PKG_VERSION"));
    assert!(output.trim().ends_with(version));
}

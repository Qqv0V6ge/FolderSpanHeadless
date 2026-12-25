<p align="center">
  <a href="README.md">简体中文</a> · <strong>English</strong>
</p>

[![FolderSpan Headless. Manage server files in a browser. Watch the 60-second demo, with Headless at 00:43.](docs/readme/folderspan-headless-en.png)](#video-demo)

<p align="center">
  <strong><a href="#download">Download</a></strong> ·
  <a href="#quick-start">Start</a> ·
  <a href="#build-from-source">Build</a> ·
  <a href="#video-demo">Video</a>
</p>

**FolderSpan Headless** lets you manage files on a server or an always-on computer from a browser. Run the Rust host where your files live. Give your family a read-only key for a shared album and use a separate key to upload and organize photos. The host runs without a desktop environment or Java.

This repository contains the standard host. It handles file operations and checks access permissions. The [FolderSpan client](https://github.com/Qqv0V6ge/FolderSpan) provides the companion web interface.

## Download

Choose the package for the **machine running Headless**. Start with the JS edition, or choose Wasm if your browser supports Kotlin/Wasm. Both standard portable packages include the web interface.

| Host | CPU | Archive |
| --- | --- | --- |
| Linux | x64, ARM64 | TAR.GZ |
| Windows | x64, ARM64 | ZIP |
| macOS | Apple silicon ARM64, Intel x64 | TAR.GZ |

- Check [Latest release](https://github.com/Qqv0V6ge/FolderSpanHeadless/releases/latest) for native packages. If none are available, [build from source](#build-from-source).
- For a preview, check the latest successful standard build in [Package FolderSpanHeadless](https://github.com/Qqv0V6ge/FolderSpan/actions/workflows/package-native-headless.yml). Look for `headless-<platform>-<js|wasm>-standard` under **Artifacts**. Artifacts expire after 14 days.

## Quick start

Extract the entire archive. Open an interactive terminal in the program directory and run `./folderspan-headless` on Linux or macOS, or `.\folderspan-headless.exe` in Windows PowerShell.

1. **Grant access to one folder.** Press `6` for **Access control**, then choose **Add key**. For a first test, choose **Custom permissions** and grant read-only access to a test folder. Press `Ctrl+S` to review and save. Copy the key before closing the dialog. **You will see it only once.**
2. **Start the service.** Press `Esc` to return to the main menu. Press `1` for **Service controls**, choose **Start service** and check **Running status** for the current web address.
3. **Open your files.** Open the address in a browser, check the Runtime address and sign in with the key. From another device, use the host's address on that network.

[Illustrated guide](https://folderspan.com/en/docs/client/next/tutorial-headless/quick-start/) · [Access keys](https://folderspan.com/en/docs/client/next/tutorial-headless/access-keys/) · [Web sign-in](https://folderspan.com/en/docs/client/next/tutorial-headless/web-login/) · [Troubleshooting](https://folderspan.com/en/docs/client/next/tutorial-headless/access-and-troubleshooting/)

## Video demo

This 60-second FolderSpan tour covers file transfers, sharing and sync. **Jump to 00:43** for the Rust host and browser dashboard.

https://github.com/user-attachments/assets/fface1cc-4ca3-4c3f-be53-0b2a2c5322b1

[Download the English video (MP4 · 1080p)](https://raw.githubusercontent.com/Qqv0V6ge/FolderSpan/073be8e2087a372492074c99909280650d84eee2/docs/readme/folderspan-en.mp4)

## What you can do

| Task | How it works |
| --- | --- |
| Browse, upload and download files | Open an authorized host folder in the browser. Your key determines what you can do there. |
| Access network storage | Add SMB, SFTP, FTP, WebDAV or S3 connections in the web interface. |
| Transfer files on the local network | Connect the host to nearby devices and open folders those devices have shared with it. |
| Give each person different permissions | Press `6` in the terminal to manage keys. Set read-only or read/write access per folder and control access to network storage, devices and sharing separately. |

Standard supports LAN peers. Cross-network rooms require a Pro host. Files copied between the host and a peer bypass the browser. Imports from and exports to your browser’s computer pass through the host in chunks. The host can read their contents, so sign in only to a host you trust.

Keep the host running, the browser page open and the session connected during transfers, sync and sharing.

<details>
<summary>Configure the listening address, data directory and unattended startup</summary>

Press `2` in the main menu to set the listening address, port, data directory, web root and allowed frontend origins. For a test on the host itself, set the listening address to `127.0.0.1`.

Before running under systemd or another service manager, initialize the key under the same system user and data directory. Use `--data-dir` to select that directory. Run `./folderspan-headless --help` for all options. See [Service controls and deployment](https://folderspan.com/en/docs/client/next/tutorial-headless/service-and-deployment/).

</details>

<details>
<summary>Download from a direct link to the host, a connected device or WebDAV</summary>

Open **Toolbox → Download manager**. Choose a writable host folder, a device authenticated by the host over a direct connection, or a WebDAV folder that supports conditional publication. A scoped key needs outbound HTTP, access to the destination type and permission to write to the original folder. Device destinations also need rename and read permissions. Submit links over HTTPS or a loopback connection to the host.

The host retains accepted tasks and verified source files. It can finish delivery to a host folder after the page closes. If a connection, WebDAV session or folder unlock expires, sign in to the same host with the same key. Reconnect and unlock the destination, then resume the original task. If the host loses a delivery receipt, it verifies the file before retrying. To save a copy in your browser, open the completed task's destination and use the browser's save dialog.

If prompted to update the Runtime or change keys, check the companion web build and the outbound HTTP permission.

</details>

## Build from source

Use Rust 1.89.0 to build the standard host.

```bash
git clone https://github.com/Qqv0V6ge/FolderSpanHeadless.git
cd FolderSpanHeadless
cargo build --release --locked
```

The executable is in `target/release/`. **Cargo builds only the host.** Get the matching JS or Wasm web artifact from the [client packaging workflow](https://github.com/Qqv0V6ge/FolderSpan/actions/workflows/package-native-headless.yml). Place the extracted `web-ui/` beside the executable or specify its path.

```bash
./target/release/folderspan-headless --web-root /path/to/web-ui
```

<details>
<summary>Build the JS interface if no artifact is available</summary>

Follow the [client build guide](https://github.com/Qqv0V6ge/FolderSpan/blob/master/readme.en.md#build-from-source) to set up the JDK and Android SDK. Use a sibling client checkout at `../FolderSpan/` on the commit specified by `clientCommit` in this repository's `release-inputs.json`. From the host repository, run these commands in Bash.

```bash
(cd ../FolderSpan && ./gradlew --no-daemon -PincludeProMain=false \
  -PfolderspanBuildType=release :app:webApp:jsBrowserDistribution)
python3 tools/web_artifact.py --kind js --edition standard \
  --source ../FolderSpan/app/webApp/build/dist/js/productionExecutable \
  --output web-ui --lock upstream.lock.json \
  --client-commit "$(git -C ../FolderSpan rev-parse HEAD)" \
  --host-commit "$(git rev-parse HEAD)"
./target/release/folderspan-headless --web-root ./web-ui
```

</details>

<details>
<summary>Host the web interface separately and verify the companion build</summary>

For a separately hosted frontend, set `FOLDERSPAN_WEB_UI_ALLOWED_ORIGINS` on the host. Use complete origins such as `https://files.example.com`, separated by commas.

The `upstream.lock.json` generated during packaging records the host commit, client commit, protocol version and web directory digest. Run the following command from the source directory to verify the files.

```bash
python3 tools/web_artifact.py --verify /path/to/web-ui --lock /path/to/upstream.lock.json
```

Developers with access to the private implementation can check it out under the Git-ignored `pro/` directory and build with `--features pro`. Use the Pro host and external web artifact from the same private workflow run.

</details>

<details>
<summary>Source layout and version information</summary>

| Directory | Purpose |
| --- | --- |
| `src/tui/`, `src/runtime/` | Terminal console, configuration, state and instance locking |
| `src/management/` | Web management protocol, authentication, sessions and static files |
| `src/storage/`, `src/peer/` | Host files, network storage, device connections and transfers |
| `tools/`, `tests/` | Web artifact checks, third-party licenses, packaging and tests |

Run `folderspan-headless --version` to identify the installed host. Release tags follow `vX.Y.Z` and match `Cargo.toml`. The `release-inputs.json` file pins the client commit, web target and reviewed documentation commit.

A protected tag starts the standard build for all six platforms. Actions keeps its packages and manifests in `headless-standard-vX.Y.Z` for 14 days. The matching Pro release workflow verifies both editions and creates one draft release in this repository for maintainer review. Use `SHA256SUMS.txt` for the standard edition or `pro-SHA256SUMS.txt` for Pro. Pro also requires the separate Web package from the same release.

</details>

## License

The standard host uses the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE) for scope. Third-party components retain their own licenses. The portable archive includes attribution in `third-party-licenses/index.json`. The private Pro implementation is licensed separately.

## Report an issue

When [filing an issue](https://github.com/Qqv0V6ge/FolderSpanHeadless/issues), include the host version or commit, web target, operating system, architecture and steps to reproduce. Remove access keys and private paths from diagnostic output before sharing it.

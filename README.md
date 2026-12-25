<p align="center">
  <strong>简体中文</strong> · <a name="english" href="https://github.com/Qqv0V6ge/FolderSpanHeadless/blob/main/README.en.md">English</a>
</p>

[![FolderSpan Headless，用浏览器管理服务器文件。点击观看 60 秒演示，Headless 从第 43 秒开始。](https://raw.githubusercontent.com/Qqv0V6ge/FolderSpanHeadless/main/docs/readme/folderspan-headless-zh.png)](#演示视频)

<p align="center">
  <strong><a href="#下载与平台支持">下载</a></strong> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="#源码构建">源码构建</a> ·
  <a href="#演示视频">视频</a>
</p>

**FolderSpan Headless** 让你用浏览器管理服务器或常开电脑上的文件。把 Rust 程序放在存有文件的主机上，给家人一把只能查看相册的密钥，给自己一把能上传和整理照片的密钥。主机无需桌面环境，也不用安装 Java。

本仓库提供普通版宿主源码。宿主负责文件操作和权限检查，配套的 Web 界面由 [FolderSpan 客户端](https://github.com/Qqv0V6ge/FolderSpan)构建。

## 下载与平台支持

按**运行 Headless 的主机**选择普通版便携包。首次使用推荐 JS 版，选择 Wasm 版前请确认浏览器支持 Kotlin/Wasm。两种便携包都包含配套的 Web 界面。

| 主机系统 | 处理器架构 | 压缩包 |
| --- | --- | --- |
| Linux | x64、ARM64 | TAR.GZ |
| Windows | x64、ARM64 | ZIP |
| macOS | Apple 芯片 ARM64、Intel x64 | TAR.GZ |

- 在 [最新发布](https://github.com/Qqv0V6ge/FolderSpanHeadless/releases/latest) 查看原生版发布状态。若尚未发布，可[从当前源码构建](#源码构建)。
- 如有可用预览包，打开 [Package FolderSpanHeadless](https://github.com/Qqv0V6ge/FolderSpan/actions/workflows/package-native-headless.yml) 最近一次成功的普通版构建，在 **Artifacts** 查找 `headless-<平台>-<js|wasm>-standard`。制品保留 14 天。

## 快速开始

完整解压便携包，在程序所在目录打开交互终端。Linux 和 macOS 运行 `./folderspan-headless`，Windows PowerShell 运行 `.\folderspan-headless.exe`。

1. **授权一个目录。** 按 `6` 打开「访问控制」，选择「新增密钥」。第一次可以选「自定义授权」，把一个测试目录设为只读。按 `Ctrl+S` 复核并保存，关闭窗口前记下**只显示一次**的密钥。
2. **启动服务。** 按 `Esc` 返回主菜单，按 `1` 打开「服务启停」，选择「启动服务」。在「运行状态」里查看本次启动的 Web 地址。
3. **打开文件。** 在浏览器打开能访问的主机地址，核对 Runtime 地址，输入刚保存的密钥登录。用另一台设备访问时，请使用主机在该网络中的地址。

[图文教程](https://folderspan.com/docs/client/next/tutorial-headless/quick-start/) · [访问密钥与授权](https://folderspan.com/docs/client/next/tutorial-headless/access-keys/) · [登录与切换主机](https://folderspan.com/docs/client/next/tutorial-headless/web-login/) · [连接排查](https://folderspan.com/docs/client/next/tutorial-headless/access-and-troubleshooting/)

## 演示视频

这段 60 秒的 FolderSpan 演示介绍了文件传输、分享和同步。**从 00:43 开始**可以看到 Rust Headless 和浏览器管理入口。

https://github.com/user-attachments/assets/b928d770-9594-477d-ba34-1150790992f1

[下载中文原片（MP4 · 1080p）](https://raw.githubusercontent.com/Qqv0V6ge/FolderSpan/073be8e2087a372492074c99909280650d84eee2/docs/readme/folderspan-zh.mp4)

## 在浏览器和终端中管理文件

| 你想做什么 | 在哪里操作 |
| --- | --- |
| 浏览、上传和下载主机文件 | 在浏览器中打开已授权的目录，按密钥授予的权限操作。 |
| 访问网络存储 | 在 Web 界面添加 SMB、SFTP、FTP、WebDAV 或 S3 连接。 |
| 与局域网设备传输文件 | 由宿主发现并连接局域网设备，访问对方授权的共享目录。 |
| 给不同的人分配权限 | 在终端按 `6` 管理密钥，为每个目录设置只读或读写权限，分别控制网络存储、设备和分享功能。 |

普通版支持局域网设备连接。跨网房间需要 Pro 宿主。宿主和设备间的文件内容不经过浏览器。导入或导出浏览器所在电脑的文件时，文件会分块经过宿主，宿主可读取内容。请只登录可信宿主。

运行传输、同步或分享任务时，请保持宿主、浏览器页面和会话连接可用。

<details>
<summary>配置监听地址、数据目录与无人值守启动</summary>

在主菜单按 `2` 打开「部署配置」，设置监听地址、端口、数据目录、Web 资源目录和允许的前端来源。仅在本机试用时可将监听地址设为 `127.0.0.1`。

使用 systemd 等方式启动前，先用相同的系统用户和数据目录完成密钥初始化。可用 `--data-dir` 指定目录，运行 `./folderspan-headless --help` 查看启动参数。详见[服务启停与部署配置](https://folderspan.com/docs/client/next/tutorial-headless/service-and-deployment/)。

</details>

<details>
<summary>把直链下载保存到主机、直连设备或 WebDAV</summary>

在「工具箱 → 下载管理」提交链接。目标可以是主机上的授权目录、宿主已认证的直连设备，或支持条件提交的 WebDAV 目录。受限密钥需要出站 HTTP 权限、目标类型的访问权限和原目录的写权限。设备目标还需要重命名和读取权限。请通过 HTTPS 或宿主回环连接提交链接。

任务和已核验的源文件暂存在宿主上。关闭页面后，已受理的任务仍可交付到主机本地目录。如果连接、WebDAV 会话或目录解锁失效，用同一把密钥登录原宿主，重新连接并解锁目标，再继续原任务。提交回执丢失时，宿主会先核实文件身份和内容。需要浏览器副本时，从已完成任务的保存位置另存。

如果界面提示更新 Runtime 或更换密钥，请检查配套 Web 制品和出站 HTTP 授权。

</details>

## 源码构建

使用 Rust 1.89.0 构建普通版宿主。

```bash
git clone https://github.com/Qqv0V6ge/FolderSpanHeadless.git
cd FolderSpanHeadless
cargo build --release --locked
```

可执行文件位于 `target/release/`。**Cargo 只构建宿主。** 从[客户端打包工作流](https://github.com/Qqv0V6ge/FolderSpan/actions/workflows/package-native-headless.yml)获取配套的 JS 或 Wasm Web 制品，将 `web-ui/` 放在可执行文件旁，或显式指定目录。

```bash
./target/release/folderspan-headless --web-root /path/to/web-ui
```

<details>
<summary>没有可用制品时，构建配套的 JS 界面</summary>

按[客户端源码说明](https://github.com/Qqv0V6ge/FolderSpan#源码运行)准备 JDK 和 Android SDK。将客户端源码放在同级的 `../FolderSpan/`，使用本仓库 `release-inputs.json` 中 `clientCommit` 指定的提交。回到宿主仓库，在 Bash 中运行以下命令。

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
<summary>独立部署 Web 界面与校验配套制品</summary>

单独部署前端时，在宿主设置 `FOLDERSPAN_WEB_UI_ALLOWED_ORIGINS`，填入完整来源，例如 `https://files.example.com`。多个来源以逗号分隔。

打包时生成的 `upstream.lock.json` 记录宿主提交、客户端提交、协议版本和 Web 目录摘要。在源码目录执行以下命令校验配套文件。

```bash
python3 tools/web_artifact.py --verify /path/to/web-ui --lock /path/to/upstream.lock.json
```

有权访问私有实现的开发者可将其检出到 Git 忽略的 `pro/`，再用 `--features pro` 构建。Pro 宿主和外置 Web 制品应来自同一次私有工作流运行。

</details>

<details>
<summary>源码目录与版本信息</summary>

| 目录 | 职责 |
| --- | --- |
| `src/tui/`、`src/runtime/` | 终端管理台、配置、状态目录和实例锁 |
| `src/management/` | Web 管理协议、身份验证、会话与静态资源 |
| `src/storage/`、`src/peer/` | 主机文件、网络存储、设备连接与传输 |
| `tools/`、`tests/` | Web 制品校验、第三方许可收集、打包与测试 |

运行 `folderspan-headless --version` 查看版本。正式标签 `vX.Y.Z` 与 `Cargo.toml` 版本对应。`release-inputs.json` 固定配套的客户端提交、Web 类型和已审核的文档提交。

受保护的标签触发普通版六平台构建。工作流将便携包和清单保存为 `headless-standard-vX.Y.Z`，在 Actions 中保留 14 天。配套 Pro 正式构建核对两个版本后，在本仓库生成一份含普通版和 Pro 下载表的 Release 草稿，由维护者审核后发布。普通版使用 `SHA256SUMS.txt`，Pro 版使用 `pro-SHA256SUMS.txt`。Pro 需要另下同一发布中的配套 Web 包。

</details>

## 开源许可

普通版宿主采用 [Apache License 2.0](LICENSE)，范围见 [NOTICE](NOTICE)。第三方组件沿用各自许可，归属信息见便携包中的 `third-party-licenses/index.json`。Pro 实现的许可由独立仓库维护。

## 问题反馈

[提交问题](https://github.com/Qqv0V6ge/FolderSpanHeadless/issues)时，请附上宿主版本或提交、Web 类型、系统和架构、复现步骤以及诊断信息。请先遮盖访问密钥和私人路径。

---
description: "A0 SMB → S3 受保护复制试点实施任务"
---

# Tasks · SMB → S3 受保护复制试点

**输入** [规格](spec.md) · [实施计划](plan.md) · [技术研究](research.md) · [数据模型](data-model.md) · [命令契约](contracts/protected-copy-cli.md) · [验收指南](quickstart.md)

**范围** 本机 Linux 上由 Headless 管理员手动发起一批复制，从一个获准 SMB 共享根到一个经验证的 S3 隔离前缀。验收基线为已发布的客户端和配套 Web 制品。

## Format · `[ID] [P?] [Story] 描述`

- `[P]` 表示其共同前置完成后，可与同组不同文件或隔离环境的任务并行。
- `[US1]`、`[US2]`、`[US3]` 对应规格中的三个 P1 用户故事。代码路径以 Headless 仓库根为基准。

## Phase 1 · 环境与测试样本

- [X] T001 [P] 按 `Cargo.toml` 与 `specs/002-smb-s3-protected-copy/quickstart.md` 复核本机 Rust、磁盘、Samba 测试环境和配对制品，准备普通写入、分片写入与同名异内容的隔离样本。实际服务验证使用已授权的试点桶和前缀。
- [X] T002 [P] 在 `tests/support/protected_copy_peer.rs` 准备可控的 S3 测试端，记录普通写入、分片提交、目标读取及中止请求，并支持抢先创建同名对象、提交前断开、提交后丢响应和暂时不可读取。测试连接使用隔离测试端，生产命令的 HTTPS 规则遵循命令契约。

## Phase 2 · 共用基础

- [X] T003 [P] 在 `src/main.rs`、`src/lib.rs`、`src/storage.rs` 和 `src/storage/protected_copy.rs` 接入本机 Linux 的 `protected-copy` 命令分流，解析四个命令、数据目录、配置文件和批次标识。校验 `批次清单.管理员指定的批次标识`，其格式与命令参数一致。既有启动参数仍进入原服务或终端流程。 [批次清单字段](data-model.md#批次及文件记录) · [命令契约](contracts/protected-copy-cli.md#命令)
- [X] T004 [P] 在 `src/storage/remote/smb.rs` 复用已签名连接和路径防护，增加只读共享根内的稳定读取。对同一文件句柄比较打开和关闭属性，校验实际读取字节数，遇到共享冲突、重解析点、变化或不可核验属性时返回可识别原因。为 `源文件版本.原始相对路径`、`源文件版本.稳定读取到的字节数` 提供可核对的输入，保留既有 SMB 下载调用行为。 [源版本字段](data-model.md#批次及文件记录) · [读取依据](research.md#获准的-smb-读取与源版本)
- [X] T005 [P] 在 `src/storage/remote/s3.rs` 复用普通与分片传输，增加 A0 专用的无标记写入及目标回读。只对普通对象写入与分片最终提交发送并签名条件头。定义明确拒绝、已提交和结果未知的类型化返回，以及含长度和 SHA-256 的完整回读证据。保留响应体及长度检查，按已知自有上传标识中止分片。围绕 `批次清单.确定的目标键`、`逐文件记录.写入阶段` 和 `逐文件记录.已知自有分片标识` 约束读写范围和清理对象。 [批次及记录字段](data-model.md#批次及文件记录) · [条件提交依据](research.md#目标服务资格与同名保护)
- [X] T006 在 `src/storage/protected_copy.rs` 实现属主专用、逐级防跟随的私有配置读取和范围绑定。在同一文件描述符校验普通文件、属主和权限。解析 `试点配置.SMB 地址`、`试点配置.共享名`、`试点配置.域`、`试点配置.用户及凭据`、`试点配置.S3 端点`、`试点配置.区域`、`试点配置.桶`、`试点配置.前缀`、`试点配置.路径风格`、`试点配置.访问凭据`、`试点配置.可选会话令牌`，并校验 `范围绑定.SMB 已规范地址`、`范围绑定.共享根`、`范围绑定.源身份`、`范围绑定.S3 已规范端点`、`范围绑定.区域`、`范围绑定.桶`、`范围绑定.前缀` 和 `范围绑定.路径风格`。 [配置及范围字段](data-model.md#试点配置与资格) · [私有配置字段](contracts/protected-copy-cli.md#私有配置字段)
- [X] T007 在 `src/storage/protected_copy.rs` 复用 `src/runtime/config.rs` 和 `src/runtime/instance_lock.rs`，实现独立复制锁、私有目录和同目录原子写入，补充父目录同步及版本校验。按 `批次清单.版本`、`批次清单.管理员指定的批次标识`、`批次清单.范围绑定` 和 `逐文件记录.文件标识` 定位权威状态。将待核对的提交前置条件接入写入流程，保存失败或状态损坏时停止新的提交。 [批次及记录字段](data-model.md#批次及文件记录) · [保存与恢复](data-model.md#私有保存和失败恢复)

## Phase 3 · US1 手动复制获准的文件（P1）

**目标** 管理员能使用经验证的目标服务发起单批复制并检查结果。

**独立验证** 普通与分片正常样本的目标内容匹配，源文件得到保全。未通过资格或越界的请求产生零批次对象写入。

### 验收测试

- [X] T008 [P] [US1] 在 `tests/protected_copy.rs` 先编写 `qualify`、`start` 和 `status` 的契约及流程测试，覆盖普通与分片匹配、空源目录、越界和不能无损映射的名称、配置权限、资格或范围失配、JSON 结果与凭据脱敏。确认新增用例在相应行为实现前失败。 [命令契约](contracts/protected-copy-cli.md) · [SC-001](spec.md#measurable-outcomes)
- [X] T009 [P] [US1] 在接通 A0 批次前运行 `tests/managed_access.rs`，核对现有登录、目录及读写权限，记录 `cargo test --locked --test managed_access` 结果。 [现有宿主契约](../001-headless-baseline/contracts/host-operations.md)

### 实现与验收

- [X] T010 [US1] 在 `src/storage/protected_copy.rs` 接入资格验证，使用管理员授权的独立测试键验证普通与分片创建、占名拒绝后原内容保全、回读和缺失判定，并绑定到实际配置及身份。按模型原子保存 `目标资格.版本`、`目标资格.范围绑定`、`目标资格.目标凭据身份摘要`、`目标资格.测试时间`、`目标资格.普通写入与分片提交的验证结果` 和 `目标资格.回读与缺失判定结果`。 [资格字段](data-model.md#试点配置与资格)
- [X] T011 [US1] 在 `src/storage/protected_copy.rs` 接通 `start`，冻结 `批次清单.由源根枚举的文件相对路径与确定的目标键`，识别保留子前缀、不可无损映射、越界、重解析点及映射冲突。按文件顺序暂存并在目标提交前固定 `源文件版本.文件在清单中的标识`、`源文件版本.原始相对路径`、`源文件版本.稳定读取到的字节数` 和 `源文件版本.SHA-256`。写入由目标资格、范围绑定、已保存待核对状态及条件提交共同约束。 [批次及源版本字段](data-model.md#批次及文件记录) · [试点保留子前缀](data-model.md#试点配置与资格)
- [X] T012 [US1] 在 `src/storage/protected_copy.rs` 接通 `status` 和调用退出状态，从已持久化结果派生 `批次摘要.批次标识`、`批次摘要.逐状态计数`、`批次摘要.逐文件状态及原因`，按 `逐文件记录.有限原因码` 输出可核查的脱敏结果。运行 `tests/protected_copy.rs` 的正常、权限、资格和基本命令用例。 [摘要与结果字段](data-model.md#批次及文件记录) · [结果契约](contracts/protected-copy-cli.md#结果与退出状态)

**验收点** 一个合格隔离目标可完成手动复制。原子条件写入和写入前的持久化已经生效，可用于受控演示。

## Phase 4 · US2 保全已有的同名对象（P1）

**目标** 目标已匹配或同名异内容的结果可核对，普通写入与分片提交均保护已有对象。

**独立验证** 对每种写入分别预置同名目标、在提交前抢先创建目标，比较对象的完整内容及写入次数，验证零覆盖。

### 验收测试

- [X] T013 [US2] 在 `tests/protected_copy.rs` 先补普通和分片的预先同名及并发创建用例，分别验证同内容跳过、异内容冲突、原对象摘要一致和授权前缀外零写入。覆盖拒绝响应后读取被拒绝或截断时的待核对。 [SC-002](spec.md#measurable-outcomes)

### 实现与验收

- [X] T014 [P] [US2] 在 `src/storage/remote/s3.rs` 按 T005 的返回约定落实条件拒绝的确定性及内容核验。对一次完整回读提供能核对长度与 SHA-256 的证据。权限、截断及无法确认的结果保持可识别，原有上传仍走原路径。该证据用于 `源文件版本.稳定读取到的字节数` 和 `源文件版本.SHA-256` 的对照。 [源版本字段](data-model.md#批次及文件记录) · [提交核对依据](research.md#提交核对重试与可测量结果)
- [X] T015 [P] [US2] 在 `src/storage/protected_copy.rs` 消费 T005 的目标证据和条件拒绝约定，按完整匹配、同名冲突、待核对写入 `逐文件记录.固定源版本`、`逐文件记录.确认状态` 和 `逐文件记录.有限原因码`。已匹配项跳过新增写入，冲突项保全已有对象。 [逐文件字段](data-model.md#批次及文件记录) · [文件状态](data-model.md#文件状态与恢复)
- [X] T016 [US2] 运行 `tests/protected_copy.rs` 的普通与分片同名矩阵，核对普通上传及分片最终提交的条件请求、目标完整内容与退出状态。 [验收指南](quickstart.md#故障用例)

## Phase 5 · US3 核实提交结果并恢复批次（P1）

**目标** 断开、重启和重复触发后，管理员能依据原批次继续处理可重试项并解释其他结果。

**独立验证** 用固定的已提交、确未提交及仍待核对样本分别恢复，核对写入次数、内容和逐文件结果。

### 验收测试

- [X] T017 [P] [US3] 在 `tests/protected_copy.rs` 先编写手动恢复的进程级用例。覆盖提交前断开、4 KiB 普通提交和 16 MiB 分片提交后丢响应、宿主重启、源版本变化、重复触发、目录同步失败及持久化记录损坏。确认新增恢复用例在命令接通前失败。 [SC-003](spec.md#measurable-outcomes)
- [X] T018 [P] [US3] 在 `src/storage/remote/s3.rs` 增加适配器回归断言，覆盖响应丢失后的暂时缺失、分片完成的 HTTP 成功内嵌错误、读取失败及明确终止结果。分别证明适配器返回的已知终止与结果未知可被区分。 [S3 恢复依据](research.md#提交核对重试与可测量结果)

### 实现与验收

- [X] T019 [US3] 在 `src/storage/protected_copy.rs` 接通 `resume`，核验原范围、资格及冻结的源版本。持锁恢复 `逐文件记录.文件标识`、`逐文件记录.固定源版本`、`逐文件记录.写入阶段`、`逐文件记录.确认状态`、`逐文件记录.有限原因码`、`逐文件记录.尝试次数` 和 `逐文件记录.已知自有分片标识`。待核对先读目标，暂时缺失或证据不足时保留待核对。仅明确未提交且源版本仍匹配的项可从头重试。保留历史确认和后来发现的目标变化。 [逐文件字段](data-model.md#批次及文件记录) · [状态转移](data-model.md#文件状态与恢复)
- [X] T020 [US3] 在 `tests/protected_copy.rs` 运行完整恢复用例，用 `status` 的结果核对管理员能辨认可重试、冲突及待核对项，核实已确认完成的文件零重复提交、未经核实的写入零误报完成。 [SC-003 与 SC-004](spec.md#measurable-outcomes)

## Phase 6 · 试点与兼容验收

- [X] T021 [P] 按 `specs/002-smb-s3-protected-copy/quickstart.md` 在一个已授权的实际 S3 服务及 Samba 只读共享运行资格和试点。验证普通写入与分片提交的同名保护、回读和缺失判定，记录具体服务、授权范围、真实样本和恢复耗时。环境与权限可用后完成此项。 [实际服务验收](quickstart.md#隔离环境与普通复制)
- [X] T022 [P] 按 `specs/002-smb-s3-protected-copy/quickstart.md` 用已核对摘要的 JS 与 Wasm 分别配对新宿主，实测登录、目录浏览和常规读写。复制与 Web 管理使用其中各自隔离的试点数据，验收同一宿主根下的并行运行。使用已提交锁记录作为制品核对依据。 [配对验证](quickstart.md#现有-web-配对)
- [X] T023 按 `specs/002-smb-s3-protected-copy/quickstart.md` 用 T021 的服务和同批代表性文件，在另一个获准隔离前缀运行 cron 与 rclone 基线对照。记录失败定位、恢复步骤、人工介入次数及整文件重传耗时。 [人工对照](quickstart.md#人工对照)
- [X] T024 [P] 在 `.github/workflows/check.yml` 与 `AGENTS.md` 的验证基线下运行 `cargo fmt --all -- --check`、`cargo clippy --locked --all-targets -- -D warnings`、`cargo test --locked --all-targets` 和 `python3 -m unittest discover -s tests`，核对适用的平台和既有协议回归。
- [X] T025 在 `specs/002-smb-s3-protected-copy/quickstart.md` 记录实际设备、目录、提交、命令、可核对结果及未覆盖项。按工作区指南评估新增 SMB 与 S3 数据流涉及的协议与隐私说明，并核对交付只使用 Headless 仓库和已发布的管理契约。 [项目宪章](../../.specify/memory/constitution.md) · [成功标准](spec.md#measurable-outcomes)

## Dependencies & Execution Order

```text
环境与样本 T001–T002
  → 共用基础并行 T003 / T004 / T005，随后 T006 → T007
  → US1 T008 / T009 → T010 → T011 → T012
  → US2 T013 → T014 / T015 → T016
  → US3 T017 / T018 → T019 → T020
  → 试点和兼容 T021 / T022 / T024，T021 → T023
  → 汇总 T025
```

US2 集成依赖 US1 的批次入口及目标资格。US3 集成依赖 US1 的清单和 US2 的文件结果。各故事有独立样本和单独验收判据。自动化验收使用隔离故障样本，真实端点准备与本机实现可以分别推进。新测试应在相应故事实现前观察到预期失败。

## Parallel Examples

- **US1** 并行编写 `tests/protected_copy.rs` 的命令契约测试和运行 `tests/managed_access.rs` 的既有基线。资格与批次处理依次接入。
- **US2** 在同名矩阵用例就绪后，按 T005 的返回约定并行完善 `src/storage/remote/s3.rs` 的证据处理与 `src/storage/protected_copy.rs` 的结果分类，再跑集成。
- **US3** 并行编写 `tests/protected_copy.rs` 的进程级重启测试和 `src/storage/remote/s3.rs` 的适配器断言，再接入 `resume`。

## Implementation Strategy

先以 US1 验证一批手动复制及基本保护。A0 最小交付覆盖 US1、US2、US3，并在所有故障场景满足原有目标零覆盖、已确认完成文件零重复提交、未经核实写入零误报完成。通过目标服务资格和配套回归后，使用真实样本及工具对照判定试点收益。 [实施计划](plan.md) · [成功标准](spec.md#measurable-outcomes)

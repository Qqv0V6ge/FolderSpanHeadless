# Implementation Plan · SMB → S3 受保护复制试点

**分支** `main` · **功能** `002-smb-s3-protected-copy` · **日期** 2026-11-24  
**输入** [功能规格](spec.md) · [试点决策](../../.specify/assessments/ai-task-breakdown/decision.md#smb--s3-受保护复制的试点决策)

## Summary

在现有 Headless 二进制提供本机管理员的 `protected-copy` 命令。首轮限一批手动触发的新增复制，从一个获准 SMB 共享根到一个经过验证的 S3 隔离前缀。共享的存储适配层负责稳定读取和条件提交，私有批次记录支持重启后手动恢复。结果未知时先核对目标内容。同名目标应得到保全，已确认文件跳过。 [技术研究](research.md) · [本机命令契约](contracts/protected-copy-cli.md)

## Technical Context

| 项目 | 选择 |
| --- | --- |
| 语言与版本 | Rust 2024，最低 Rust 1.88。保持现有 Cargo 锁定依赖。 |
| 依赖 | 复用 `smb2`、`reqwest`、`tokio`、`serde_json`、`sha2`、`tempfile` 与现有文件权限和锁实现。 |
| 存储 | Headless 私有数据根保存版本化批次清单、按文件的原子记录、目标资格以及一个当前文件的私有暂存。 |
| 测试 | 可控 SMB/S3 故障样本、现有管理协议回归、一个实际 S3 服务的资格验证、配对 JS/Wasm 文件操作、既有工具对照。 [验收指南](quickstart.md) |
| 平台 | 本机 Linux x86_64 隔离试点。其他平台维持现有宿主行为，复制试点的跨平台支持取决于后续验证。 |
| 项目类型 | Rust 宿主现有二进制，新增本机管理员命令。 |
| 性能 | 单批顺序处理，内存为有界流式缓冲，磁盘暂存最多当前一份文件。按代表样本记录稳定读取、回读、整文件重试和人工恢复耗时。 |
| 约束与规模 | 一个源根、一个目标服务、一个隔离前缀。首轮采用 Amazon S3 通用桶作为参考，使用实际试点凭据验证目标资格。只在确认未提交时允许整文件重试。 |

## Constitution Check

| 原则 | 设计前提及设计复核 |
| --- | --- |
| 宿主职责 | 通过。复制入口、私有状态和存储行为均由 Headless 承担，交付范围限本仓库。 [本机命令契约](contracts/protected-copy-cli.md) |
| 已发布客户端契约 | 通过。受保护的 SMB 读取与 S3 提交仅由新命令触发。共享适配器现有调用路径、管理协议 v1 和静态资源调用方沿用基线。验收含管理协议回归及实际宿主与配对 JS/Wasm 验证。 [配对验证](quickstart.md#现有-web-配对) |
| 运行状态隔离 | 通过。复制仅使用 Headless 私有子目录和独立状态锁。监听实例沿用现有共享锁。配置经属主和权限校验，状态不保存访问秘密，写入前先持久化待核对记录。 [数据模型](data-model.md) |
| 发布制品校验 | 通过。本轮以现有配套制品为基线。已读核对普通版的 JS 与 Wasm 候选树摘要和已提交锁记录。若实施涉及便携包，按现行规则核对二进制架构、制品摘要和许可证。 [配对验证](quickstart.md#现有-web-配对) |
| 按影响验证 | 通过。验收覆盖并发冲突、普通及分片提交结果丢失、重启后重跑、授权范围和现有调用方。试点走普通版宿主路径。若实施触及 Pro 行为，补对应构建及获准制品验证。 [故障用例](quickstart.md#故障用例) |

新增 Headless 到获准 SMB/S3 的数据流应按工作区指南核对涉及的协议与隐私说明，依据实际实现记录数据范围、接收方和用户控制。实施范围沿用本仓库约束。 [项目宪章](../../.specify/memory/constitution.md)

## Project Structure

### Documentation (this feature)

```text
specs/002-smb-s3-protected-copy/
├── spec.md
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
├── contracts/
│   └── protected-copy-cli.md
└── checklists/
    └── requirements.md
```

### Source Code (repository root)

```text
src/
├── main.rs                       # 在现有启动分流前识别本机复制子命令
├── lib.rs                        # 为二进制提供单一的复制入口
├── storage.rs                    # 注册试点存储模块
├── runtime/
│   ├── config.rs                 # 复用私有写入与路径校验
│   └── instance_lock.rs          # 复用独立复制锁
└── storage/
    ├── protected_copy.rs         # 本机命令、目标资格与批次状态转换
    ├── protected_copy/state.rs   # 私有、版本化的批次持久化
    └── remote/
        ├── smb.rs                # 复用路径校验，增加受保护的稳定读取
        └── s3.rs                 # 复用上传流程，增加受保护提交与内容核对
tests/
├── protected_copy.rs             # 新增本机命令与复制故障的验收
├── support/protected_copy_peer.rs # 记录操作并注入 S3 提交和回读故障
└── managed_access.rs             # 既有管理授权和传输回归
```

**结构决定** 复用单一 Rust 宿主及存储适配器。私有试点模块拥有批次状态和命令行为，存储适配器拥有传输及保护语义。记录写入复用现有私有原子替换，试点补父目录同步。测试中的故障注入由隔离测试端提供。 [入口与状态研究](research.md#宿主入口与状态)

## 设计交付

- **阶段 0** 已确定本机入口、SMB 边界、S3 资格、同名保护和提交核对策略。 [技术研究](research.md)
- **阶段 1** 已明确配置与状态转移、可观察的命令结果、实测服务及配对制品的验收步骤。 [数据模型](data-model.md) · [命令契约](contracts/protected-copy-cli.md) · [快速验收](quickstart.md)
- **待试点验证** 实际 S3 端点资格、故障恢复结果、代表性重传耗时及对照成本。测试验收使用事先授权的隔离目录和目标前缀。

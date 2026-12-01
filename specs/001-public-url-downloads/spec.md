# Feature Specification: Headless 公开版下载交付

**Created** 2026-11-28

**Status** Draft

**Input** FolderSpan OpenSpec 统筹变更 `add-cross-platform-download-manager`。

## User Scenarios & Testing

### User Story 1 - 运行配套 Web 下载 (Priority: P1)

**Independent Test** — 选定授权目标并开始下载，核对任务及写入文件符合开发版契约。

**Acceptance Scenarios**

1. **Given** 用户安装公开版及匹配的 JS/Wasm，**When** 选定授权目标并开始下载，**Then** 任务及写入文件符合开发版契约。

### User Story 2 - 识别宿主版本不匹配 (Priority: P2)

**Independent Test** — 打开下载管理，核对界面提示更新配套宿主。

**Acceptance Scenarios**

1. **Given** 客户端连接未提供新下载能力的宿主，**When** 打开下载管理，**Then** 界面提示更新配套宿主。

### Edge Cases

- 源文件、权限或目标连接发生变化时，显示具体状态并保留可核实的断点。
- 写入回执丢失时，先核实原提交结果再决定是否重试。

## Requirements

### Functional Requirements

- **FR-001** — 系统 MUST 同步适用的普通宿主能力并通过鉴权、恢复与目标交付契约检查。
- **FR-002** — 系统 MUST 公开版的宿主及配套 Web 版本可追溯。

### Key Entities

- **任务** — 归属、执行端、源下载阶段、目标阶段和稳定目录。
- **断点** — 已确认范围及目标提交状态。

## Success Criteria

### Measurable Outcomes

- **SC-001** — 普通 JS 和 Wasm 各完成一次源下载及目标交付。
- **SC-002** — 发布锁定信息可核对配套制品版本与摘要。

## Assumptions

承接统筹任务 4.5、5.3 的普通版部分。 同一任务只有一个受授权目标。未确定的写入状态必须由原端点复核。

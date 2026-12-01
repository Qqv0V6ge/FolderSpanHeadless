# Feature Specification: Headless 持久下载

**Created** 2026-11-28

**Status** Draft

**Input** FolderSpan OpenSpec 统筹变更 `add-cross-platform-download-manager`。

## User Scenarios & Testing

### User Story 1 - 关闭网页后下载继续 (Priority: P1)

**Independent Test** — 关闭网页后重新登录，核对显示同一任务，已完成文件位于最初确认的宿主目录。

**Acceptance Scenarios**

1. **Given** 用户已提交可在宿主独立执行的下载，**When** 关闭网页后重新登录，**Then** 显示同一任务，已完成文件位于最初确认的宿主目录。

### User Story 2 - 重启后续传 (Priority: P2)

**Independent Test** — 重启宿主后继续，核对仅请求未确认的范围，最终文件一致。

**Acceptance Scenarios**

1. **Given** 可验证的源已经确认部分区间，**When** 重启宿主后继续，**Then** 仅请求未确认的范围，最终文件一致。

### User Story 3 - 恢复远程目标写入 (Priority: P3)

**Independent Test** — 同一目标重新连接且通过写权限核验，核对继续交付原文件，只有确认写入才完成。

**Acceptance Scenarios**

1. **Given** 源文件已下载，所选设备或网络位置断线，**When** 同一目标重新连接且通过写权限核验，**Then** 继续交付原文件，只有确认写入才完成。

### Edge Cases

- 源文件、权限或目标连接发生变化时，显示具体状态并保留可核实的断点。
- 写入回执丢失时，先核实原提交结果再决定是否重试。

## Requirements

### Functional Requirements

- **FR-001** — 系统 MUST 持久化下载队列、确切目标和已确认断点。
- **FR-002** — 系统 MUST 受理与控制核验任务归属、出站权限及目标写权限。相同受理标识不会创建重复任务。
- **FR-003** — 系统 MUST 对可验证的源支持并行分段和重启恢复，来源变化时等待用户确认重下。
- **FR-004** — 系统 MUST 所选宿主、设备和网络目标按授权写入。会话失效后等待原目标恢复。

### Key Entities

- **任务** — 归属、执行端、源下载阶段、目标阶段和稳定目录。
- **断点** — 已确认范围及目标提交状态。

## Success Criteria

### Measurable Outcomes

- **SC-001** — 在关闭页面及重启宿主后查询到同一任务，最终文件哈希与源文件一致。
- **SC-002** — 本机、设备、网络三类目标均有实测或契约证明。

## Assumptions

承接统筹任务 4.1–4.3。 同一任务只有一个受授权目标。未确定的写入状态必须由原端点复核。

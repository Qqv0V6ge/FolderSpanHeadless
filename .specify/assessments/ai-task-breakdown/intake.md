# 想法收录：FolderSpanHeadless 独立功能扩展

- **Slug**：`ai-task-breakdown`
- **创建日期**：2026-11-24
- **来源**：用户在对话中提出的文字，目标仓库为 `FolderSpanHeadless/`
- **类型**：`exploration`

## 原始想法

> 帮我扩展 FolderSpanHeadless 给我功能建议只修改 FolderSpanHeadless 不去修改 FolderSpan 的情况。
>
> slug=ai-task-breakdown

## 中性转述

探索可以在 `FolderSpanHeadless` 仓库内独立交付的功能扩展，并给出候选方向。功能交付应使用现有 `FolderSpan` 客户端及其配套 Web 制品。

## 来源与背景

- **提出人**：本次对话中的用户。
- **触发原因**：[NEEDS CLARIFICATION: 当前最需要解决的使用场景或痛点是什么？]
- **仓库背景**：`FolderSpanHeadless` 负责 Rust 宿主、终端管理、管理协议及便携包。Compose Web 页面和共享业务逻辑由 `FolderSpan` 提供。现有功能及配套要求见[宿主基线](../../../specs/001-headless-baseline/spec.md)。

## 待澄清问题

- [NEEDS CLARIFICATION: `ai-task-breakdown` 是否指面向用户的 AI 任务拆解功能？若是，用户希望拆解哪类任务？]
- [NEEDS CLARIFICATION: 主要使用者是谁，最常见的操作场景和期望结果是什么？]
- [NEEDS CLARIFICATION: 功能需要通过命令行、交互终端还是浏览器访问？]
- [NEEDS CLARIFICATION: 如果方向涉及 AI，可向模型提供哪些输入，输出止于建议还是还需用户触发后续操作？]

# 任务清单

> 来源：design.md
> 生成时间：2026-07-15

## 实施任务

- [x] 【仓库迁移】(后端) 增加仓库来源数据
  - 目标：为仓库增加来源类型和规范化本地路径，并让已有仓库继续按远程仓库加载。
  - 涉及文件：`src-tauri/src/db/schema.rs`、`src-tauri/src/db/migrations/mod.rs`、
    `src-tauri/src/db/migrations/v15.rs`、`src-tauri/src/models/repo.rs`
  - 预期结果：新旧数据库均可返回带来源类型的仓库，本地路径存在数据库唯一约束。
- [x] 【Git 状态】(后端) 增加本地仓库安全检查
  - 目标：读取当前分支、上游、远程地址和完整工作区状态，并提供不切换分支的仅快进拉取。
  - 涉及文件：`src-tauri/src/utils/git.rs`
  - 预期结果：已暂存、未暂存或未跟踪变更均会阻止远程拉取，Git 状态不会被检查操作改变。
- [x] 【本地纳管】(后端) 实现本地仓库添加
  - 目标：校验已有本地 Git 仓库、规范化路径并拒绝重复记录，成功后建立 Skill 索引。
  - 涉及文件：`src-tauri/src/services/repo_service.rs`、`src-tauri/src/commands/repo.rs`
  - 预期结果：有效目录可加入，无效或重复目录不会创建仓库及 Skill 记录。
- [x] 【安全刷新】(后端) 重构刷新和索引替换
  - 目标：实现安全拉取、脏工作区仅扫描、无上游仅扫描，以及扫描成功后的事务化索引替换。
  - 涉及文件：`src-tauri/src/services/repo_service.rs`、`src-tauri/src/commands/repo.rs`
  - 预期结果：刷新不丢失本地变更；失败时保留旧索引；本地修复和删除不操作用户目录。
- [x] 【IPC 契约】(全栈) 同步仓库接口类型
  - 目标：同步 Rust、TypeScript、API 和 Store 的仓库来源及刷新动作类型。
  - 涉及文件：`src-tauri/src/models/repo.rs`、`src/types/index.ts`、`src/api/repo.ts`、
    `src/stores/repositoryStore.ts`
  - 预期结果：远程与本地添加请求类型明确，刷新结果可区分拉取扫描和两类仅扫描。
- [x] 【仓库界面】(前端) 增加本地仓库交互
  - 目标：支持来源切换和目录选择，并在列表、详情与刷新结果中展示本地仓库信息。
  - 涉及文件：`src/components/RepositoryManagement/RepositoryAddDialog.tsx`、
    `src/components/RepositoryManagement/RepositoryCard.tsx`、
    `src/components/RepositoryManagement/RepositoryDetailDrawer.tsx`、`src/index.css`
  - 预期结果：用户可添加本地仓库，并能识别来源、路径及跳过远程同步的原因。
- [ ] 【自动化测试】(全栈) 覆盖安全与兼容场景
  - 目标：覆盖迁移、路径校验、重复路径、脏工作区、无上游、安全拉取和远程仓库回归。
  - 涉及文件：`src-tauri/src/services/repo_service.rs`、`src-tauri/src/utils/git.rs`、
    `src/stores/repositoryStore.test.ts`
  - 预期结果：正常、失败和边界场景均有自动化测试，文件、暂存区、分支及旧索引得到保护。
  - 验证状态：`cargo check --tests` 已通过；`cargo test --lib` 完成编译，但测试进程因 Windows
    `STATUS_ENTRYPOINT_NOT_FOUND (0xc0000139)` 未能启动。
- [ ] 【联调】联调与功能测试
  - 目标：验证添加、刷新、导入、统计、编辑和删除的完整流程，并回归远程仓库。
  - 涉及文件：仓库管理前后端入口及测试文件。
  - 预期结果：TypeScript 构建、前端测试和 Rust 测试通过，spec 验收场景全部满足。
  - 验证状态：前端构建及相关测试通过；Rust 测试运行仍受 Windows 测试进程入口点错误阻塞。

## 完成状态

> 进度：6/8 已完成

## 审查修复

- [x] 区分本地路径不存在、不可访问、不是目录和 Git 元数据不可访问错误。
- [x] 本地仓库刷新后同步当前分支与远程地址，并与 Skill 索引在同一事务内提交。
- [x] 仓库目录或技能目录打开失败时在详情界面展示可见错误提示。
- [x] 桌面打开目录命令校验路径并将系统打开失败返回前端。
- [x] 删除内部记录失败时保留确认框并展示可见错误。
- [x] 修复旧数据库在 v15 迁移前创建新列索引导致的启动崩溃。
- [x] 修复 v6/v7 重复迁移导致仓库来源丢失和重复列启动崩溃。

> 复验：`cargo check --tests --locked`、前端构建和定向测试通过；Rust 测试进程仍受 Windows
> `STATUS_ENTRYPOINT_NOT_FOUND (0xc0000139)` 阻塞。
>
> 独立代码复审：PASS。
>
> Phase 1 行为验收：PASS_WITH_CONCERNS；报告见 `verify-report.md`。
>
> Phase 2：反馈 #1-#4 已修复并通过局部 re-verify；14/14 条演示路径均通过，后续验证无新增反馈；
> 干系人明确豁免演示截图归档；Phase 2 已完成。

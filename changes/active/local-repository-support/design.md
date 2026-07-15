# 本地仓库支持技术设计

> 来源：spec.md
> 生成时间：2026-07-15
> 阶段：design

## Why

### 背景与现状

仓库管理当前只有远程仓库模型。`add_repo` 会把远程地址克隆到 `~/.skiller/repos/{repo_id}`，`refresh_repo`
会拉取该副本，并在副本失效时删除后重新克隆。仓库信息保存在 SQLite `repos` 表，前端通过 Zustand Store 和 Tauri IPC
调用 Rust 仓库命令。

现有刷新流程先删除仓库关联 Skill，再重新扫描；如果扫描失败，旧索引已经丢失。现有 Git 拉取还会切换分支，这些行为
不能用于用户拥有的本地仓库目录。

### 设计目标 / 非目标

| 类型 | 说明 |
| --- | --- |
| ✅ 目标 | 在同一仓库管理界面中支持远程仓库和已有本地 Git 仓库 |
| ✅ 目标 | 本地仓库直接引用原目录，并复用 Skill 扫描、导入、统计和编辑能力 |
| ✅ 目标 | 根据工作区状态和远程跟踪关系选择安全拉取或仅扫描 |
| ✅ 目标 | 拉取或扫描失败时保留旧 Skill 索引和本地工作区状态 |
| ✅ 目标 | 保持已有远程仓库的数据与操作行为兼容 |
| ❌ 非目标 | 支持非 Git 普通目录 |
| ❌ 非目标 | 自动配置远程、跟踪分支、认证方式或同步计划 |
| ❌ 非目标 | 自动 stash、reset、checkout、clean、强制拉取或解决冲突 |
| ❌ 非目标 | 复制、移动、重新克隆或删除用户的本地仓库目录 |

## What

### 技术方案

#### 架构决策

| 模块 | 职责 | 依赖 |
| --- | --- | --- |
| 仓库类型模型 | 区分 `remote` 与 `local`，保持前后端类型一致 | `repos` 表、Rust/TypeScript 类型 |
| 本地仓库校验器 | 校验目录、Git 元数据、规范化路径和重复记录 | 文件系统、Git 工具、SQLite |
| Git 状态检查 | 获取当前分支、上游、远程地址和工作区是否干净 | `src-tauri/src/utils/git.rs` |
| 仓库刷新编排 | 按仓库类型、工作区状态和上游状态选择刷新路径 | Git 状态检查、Skill 扫描 |
| Skill 索引替换 | 先扫描完整结果，再在事务内替换仓库 Skill 索引 | 仓库服务、Skill 服务、SQLite |
| Tauri 仓库命令 | 暴露添加、刷新、修复、删除和进度事件 | 仓库服务、日志服务 |
| 前端仓库管理 | 来源选择、目录选择、来源标识和刷新结果提示 | API 封装、Zustand Store |

```text
添加本地仓库
  → 选择目录
  → 校验 Git 仓库与规范化路径唯一性
  → 扫描完整 Skill 结果
  → 事务写入仓库记录与 Skill 索引

刷新本地仓库
  → 校验目录
  → 检查工作区状态
      ├─ 有本地变更：跳过拉取 → 扫描
      ├─ 工作区干净、无上游：跳过拉取 → 扫描
      └─ 工作区干净、有上游：仅快进拉取 → 扫描
  → 扫描成功后事务替换 Skill 索引
```

远程仓库仍走现有克隆、拉取和重新克隆修复路径。本地仓库刷新路径不得调用目录删除、重新克隆、分支切换或工作区
清理方法。

#### 数据模型变更

| 操作 | 表/实体 | 字段 | 类型 | 约束 | 说明 |
| --- | --- | --- | --- | --- | --- |
| 新增 | `repos` | `repo_type` | TEXT | NOT NULL，默认 `remote` | 取值为 `remote` 或 `local` |
| 新增 | `repos` | `normalized_local_path` | TEXT | 可空 | 仅本地仓库保存规范化绝对路径 |
| 新增 | `repos` | 路径唯一索引 | INDEX | `normalized_local_path` 非空时唯一 | 阻止等价本地路径重复添加 |
| 修改 | Rust `Repo` | `repo_type` | `RepoType` | 必有 | 返回仓库来源类型 |
| 修改 | Rust `CreateRepoRequest` | 来源与路径字段 | `RepoType`、可选路径 | 按来源校验 | 远程使用 URL，本地使用目录 |
| 修改 | TypeScript `Repo` | `repo_type` | `'remote' \| 'local'` | 必有 | 支持界面来源识别 |
| 修改 | TypeScript `CreateRepoRequest` | 判别联合类型 | Remote/Local | 按类型必填 | 避免无效字段组合 |
| 修改 | `RepoSyncEvent` | `sync_action` | 可选枚举字符串 | 向后兼容 | 表示拉取扫描或仅扫描原因 |

迁移新增 `v15`：已有记录统一写入 `repo_type = 'remote'`，`normalized_local_path = NULL`。现有 `url` 字段继续保持
非空；本地仓库有远程地址时保存该地址，没有远程地址时保存空字符串，从而避免重建 `repos` 表和扩大迁移风险。

本地路径唯一性采用双重保护：服务层先按平台规则生成规范化绝对路径并查询重复记录，数据库唯一索引处理并发写入。
Windows 规范化值统一大小写，Unix 保持大小写语义。

#### 类型与接口定义

**核心类型**

```text
enum RepoType {
  Remote,
  Local,
}

enum RepoSyncAction {
  PulledAndScanned,
  ScannedOnlyNoUpstream,
  ScannedOnlyDirtyWorktree,
}

struct GitRepositoryState {
  branch: String,
  upstream: Option<String>,
  remote_url: Option<String>,
  is_worktree_clean: bool,
}
```

TypeScript 的 `CreateRepoRequest` 使用 `repo_type` 作为判别字段：

```text
RemoteRepoRequest: repo_type='remote', name, url, branch, description?, auth fields?
LocalRepoRequest: repo_type='local', name, local_path, description?
```

**Tauri IPC 接口**

| 接口 | 方法 | 路径/签名 | 入参 | 出参 | 说明 |
| --- | --- | --- | --- | --- | --- |
| 获取仓库 | IPC | `get_repos() -> Result<Vec<Repo>, String>` | 无 | 仓库列表 | 返回 `repo_type` |
| 添加仓库 | IPC | `add_repo(request: CreateRepoRequest) -> Result<Repo, String>` | 判别联合请求 | 新仓库 | 按来源克隆或引用目录 |
| 更新仓库 | IPC | `update_repo(request: UpdateRepoRequest) -> Result<Repo, String>` | 可编辑字段 | 更新后仓库 | 不允许修改仓库来源和本地路径 |
| 刷新仓库 | IPC | `refresh_repo(id, request_id) -> Result<(), String>` | 仓库 ID、请求 ID | 异步事件 | 事件增加 `sync_action` |
| 修复仓库 | IPC | `repair_repo(id, request_id) -> Result<(), String>` | 仓库 ID、请求 ID | 异步事件 | 远程保留原修复；本地只校验并安全刷新 |
| 删除仓库 | IPC | `delete_repo(id) -> Result<(), String>` | 仓库 ID | 无 | 本地仅删除数据库记录和索引 |

`repoApi` 保持现有方法名称，修改 TypeScript 入参与返回类型，不新增 HTTP 接口。

**关键服务与 Git 工具签名**

```text
validate_local_repo(path: &Path) -> Result<GitRepositoryState, SkillerError>
normalize_local_repo_path(path: &Path) -> Result<String, SkillerError>
inspect_repository_state(path: &Path) -> Result<GitRepositoryState, SkillerError>
pull_current_upstream_ff_only(path: &Path, auth: &GitAuthConfig) -> Result<(), SkillerError>
add_local_repo(conn: &Connection, request: CreateRepoRequest) -> Result<Repo, SkillerError>
refresh_local_repo(conn: &Connection, repo: &Repo) -> Result<RepoRefreshResult, SkillerError>
discover_repo_skills(repo: &Repo) -> Result<Vec<DiscoveredSkill>, SkillerError>
replace_repo_skills(conn: &Connection, repo: &Repo, skills: Vec<DiscoveredSkill>) -> Result<(), SkillerError>
```

`pull_current_upstream_ff_only` 只在工作区干净且上游存在时调用，不切换分支；无法快进时返回错误，保留工作区不变。

#### 刷新一致性

刷新分为文件系统阶段和数据库阶段：

1. 读取仓库记录并校验本地目录。
2. 本地仓库检查工作区状态；远程仓库沿用现有流程。
3. 满足安全条件时执行仅快进拉取，否则记录仅扫描原因。
4. 将所有可导入 Skill 扫描为内存结果，不修改现有数据库索引。
5. 扫描成功后，在单个数据库事务内删除旧索引并写入新索引。
6. 事务成功后更新 `last_sync`、`updated_at` 并发送成功事件。

拉取失败、扫描失败或事务失败时不更新同步时间，并保留刷新前的 Skill 索引。Git 拉取发生在数据库事务之前，避免网络
操作长时间占用 SQLite 写事务。

#### 前端组件设计

| 组件 | 变更 |
| --- | --- |
| `RepositoryAddDialog` | 顶部增加远程/本地来源切换；本地模式展示只读路径和“选择目录”按钮，隐藏 URL、分支和认证字段 |
| `RepositoryCard` | 增加本地/远程徽标；本地仓库优先展示本地路径 |
| `RepositoryDetailDrawer` | 展示仓库来源、本地路径、远程地址和本次刷新结果 |
| `repositoryStore` | 添加过程使用中性状态名称；处理新增 `sync_action` 并生成提示 |
| `repoApi` | 接收判别联合请求，沿用现有 Tauri 命令名 |

本地目录通过现有 `desktopApi.selectFolder()` 选择。选择后用目录名预填仓库名称，最终有效性和重复性由后端校验，前端
只负责必填校验和错误展示。

#### 错误处理策略

| 错误类型 | 处理方式 | 异常类/事件状态 |
| --- | --- | --- |
| 路径不存在、不是目录或不可访问 | 拒绝添加或刷新，展示明确路径错误 | `ValidationError` / `error` |
| 不是 Git 仓库 | 拒绝添加，不创建记录 | `ValidationError` |
| 规范化路径重复 | 拒绝添加并提示已有仓库 | `ValidationError` 或唯一约束错误映射 |
| 脏工作区 | 不作为失败；跳过拉取并扫描 | `success` + `ScannedOnlyDirtyWorktree` |
| 无上游 | 不作为失败；跳过拉取并扫描 | `success` + `ScannedOnlyNoUpstream` |
| 无法快进、认证或网络失败 | 终止刷新，不扫描、不替换索引 | `GitError` / `error` |
| Skill 扫描失败 | 不替换旧索引 | 原始扫描异常 / `error` |
| 本地目录失效后的修复 | 返回路径错误，不重新克隆 | `ValidationError` / `error` |
| 删除内部记录失败 | 回滚数据库事务，不操作目录 | `DatabaseError` |

### 关键决策与理由

| 决策 | 可选方案 | 选择 | 理由 |
| --- | --- | --- | --- |
| 仓库来源建模 | 根据路径猜测 / 显式类型字段 | 显式 `repo_type` | 判断稳定，可在刷新、修复和删除入口统一保护 |
| 本地目录管理 | 复制到内部目录 / 直接引用 | 直接引用 | 符合需求，避免重复占用空间和目录分叉 |
| 无远程仓库刷新 | 报错 / 仅扫描 | 仅扫描 | 保持 Skill 索引更新，同时不要求用户配置远程 |
| 脏工作区刷新 | 自动 stash / 拉取 / 仅扫描 | 仅扫描 | 不改变用户文件、暂存区和分支，保证本地变更零丢失 |
| 本地拉取方式 | 复用会 checkout 的旧方法 / 新增当前上游快进拉取 | 新增安全拉取方法 | 本地仓库禁止隐式切换分支，`ff-only` 可避免自动合并 |
| 索引更新方式 | 先删后扫 / 先扫后事务替换 | 先扫后事务替换 | 扫描失败时旧索引仍可用，满足失败保护要求 |
| 重复路径防护 | 只做前端校验 / 服务与数据库双重保护 | 双重保护 | 防止路径等价和并发添加造成重复记录 |
| 本地 URL 存储 | 重建表允许 NULL / 空字符串兼容 | 保留非空字段 | 减少 SQLite 表迁移风险，来源语义由 `repo_type` 明确表达 |
| 修复行为 | 本地仓库重新克隆 / 本地只校验刷新 | 只校验并安全刷新 | 本地目录归用户所有，不能删除或替换 |

### 风险与权衡

| 风险 | 概率 | 影响 | 缓解措施 |
| --- | --- | --- | --- |
| Windows 路径大小写、符号链接导致重复 | 中 | 中 | 保存规范化绝对路径并增加唯一索引，覆盖路径测试 |
| 工作区状态判断遗漏未跟踪文件 | 低 | 高 | 状态检查必须包含已暂存、未暂存和未跟踪文件 |
| 本地拉取在检查后出现并发文件修改 | 低 | 高 | 拉取继续使用 Git 安全检查与 `ff-only`，失败时不扫描、不替换索引 |
| 扫描结果事务化需要调整现有扫描职责 | 中 | 中 | 先提取无数据库副作用的发现阶段，再集中替换索引 |
| 旧远程仓库行为回归 | 中 | 高 | `repo_type` 默认远程，保留原流程并增加回归测试 |
| 本地目录被外部移动或删除 | 中 | 中 | 每次访问前校验，禁止自动建目录或重新克隆 |

**发布策略：**

- 发布方式：随桌面应用版本一次性发布。
- 数据迁移：启动时执行 `v15`，已有仓库标记为 `remote`。
- 回滚条件：已有远程仓库无法加载、刷新或修复时停止发布。
- 回滚限制：回滚旧版本前应保留新增列；SQLite 旧代码会忽略附加列，无需删除本地仓库目录。

### 变更文件清单

| 文件路径 | 操作 | 变更说明 |
| --- | --- | --- |
| `src-tauri/src/db/schema.rs` | 修改 | 新安装数据库加入仓库来源和规范化路径字段 |
| `src-tauri/src/db/migrations/mod.rs` | 修改 | 注册 `v15` 迁移 |
| `src-tauri/src/db/migrations/v15.rs` | 新增 | 迁移已有仓库并创建本地路径唯一索引 |
| `src-tauri/src/models/repo.rs` | 修改 | 增加仓库类型和刷新动作类型 |
| `src-tauri/src/utils/git.rs` | 修改 | 增加仓库状态检查与当前上游安全拉取 |
| `src-tauri/src/services/repo_service.rs` | 修改 | 添加本地仓库、安全刷新、事务化索引替换和删除保护 |
| `src-tauri/src/commands/repo.rs` | 修改 | 传递来源类型和刷新动作事件 |
| `src/types/index.ts` | 修改 | 同步仓库、请求和刷新事件类型 |
| `src/api/repo.ts` | 修改 | 适配本地仓库判别请求 |
| `src/stores/repositoryStore.ts` | 修改 | 处理本地添加状态和刷新提示 |
| `src/stores/repositoryStore.test.ts` | 修改 | 覆盖新增状态和事件行为 |
| `src/components/RepositoryManagement/RepositoryAddDialog.tsx` | 修改 | 增加来源与目录选择交互 |
| `src/components/RepositoryManagement/RepositoryCard.tsx` | 修改 | 展示仓库来源和本地路径 |
| `src/components/RepositoryManagement/RepositoryDetailDrawer.tsx` | 修改 | 展示来源信息与刷新结果 |
| `src/index.css` | 修改 | 增加来源切换、徽标和路径样式 |

不生成 `api.md`：本需求只修改 Tauri IPC 与本地 TypeScript 契约，没有新增或修改 HTTP/Web API。

## How

### 任务拆分

| 任务名称 | 详细描述 | 关联设计章节 | 计划工作量（人天） |
| --- | --- | --- | --- |
| 【仓库迁移】(后端) 增加仓库来源数据 | 1. 增加 `v15` 迁移<br>2. 兼容已有远程仓库<br>3. 建立本地路径唯一约束 | 数据模型变更 | 0.5 |
| 【Git 状态】(后端) 增加本地仓库安全检查 | 1. 读取分支、上游和远程地址<br>2. 检测全部工作区变更<br>3. 提供当前上游快进拉取 | 类型与接口定义、刷新一致性 | 1 |
| 【本地纳管】(后端) 实现本地仓库添加 | 1. 校验目录与重复路径<br>2. 保存本地仓库记录<br>3. 首次扫描 Skill | 架构决策、错误处理策略 | 1 |
| 【安全刷新】(后端) 重构刷新和索引替换 | 1. 实现三类刷新分流<br>2. 扫描成功后事务替换索引<br>3. 隔离本地与远程修复删除行为 | 刷新一致性、关键决策 | 1.5 |
| 【IPC 契约】(全栈) 同步仓库接口类型 | 1. 更新 Rust 与 TypeScript 类型<br>2. 传递刷新动作<br>3. 保持现有命令兼容 | 类型与接口定义 | 0.5 |
| 【仓库界面】(前端) 增加本地仓库交互 | 1. 增加来源和目录选择<br>2. 展示来源与路径<br>3. 展示跳过同步原因 | 前端组件设计 | 1 |
| 【自动化测试】(全栈) 覆盖安全与兼容场景 | 1. 覆盖路径校验和去重<br>2. 覆盖脏工作区、无上游及安全拉取<br>3. 回归远程仓库 | 风险与权衡 | 1.5 |
| 【联调】联调与功能测试 | 1. 验证添加、刷新、导入和删除<br>2. 验证本地变更零丢失<br>3. 验证跨平台路径 | 全部章节 | 0.5 |
| **合计** |  |  | **7.5** |

**任务依赖：**

```text
- 【仓库迁移】
- 【Git 状态】
- 【本地纳管】 ← depends: 【仓库迁移】、【Git 状态】
- 【安全刷新】 ← depends: 【仓库迁移】、【Git 状态】
- 【IPC 契约】 ← depends: 【仓库迁移】
- 【仓库界面】 ← depends: 【IPC 契约】
- 【自动化测试】 ← depends: 【本地纳管】、【安全刷新】、【仓库界面】
- 【联调】 ← depends: 全部实施任务
```

## Verify

设计自检：

- [x] 所有 spec 与 Delta Spec 功能需求都有对应技术方案
- [x] 所有技术决策都有理由
- [x] Tauri IPC 入参、出参和异常策略完整
- [x] 数据模型、迁移和兼容策略明确
- [x] 已确认不涉及 HTTP/Web API，因此无需 `api.md`
- [x] 任务拆分覆盖全部设计内容
- [x] 任务总量与需求规模匹配
- [x] 无方法体或 SQL 实现代码，只有签名和结构
- [x] 已检查风险、发布与回滚策略

## Impact

- 前端仓库管理：新增来源切换、目录选择、来源标识和刷新提示。
- 前端状态与 IPC：仓库请求、实体和刷新事件类型发生兼容扩展。
- Rust 仓库服务：新增本地路径分支，并重构 Skill 索引替换顺序。
- Git 工具：新增只读状态检查与不切换分支的快进拉取能力。
- 数据库变更：新增 `repos.repo_type`、`normalized_local_path` 和唯一索引。
- 自动化测试：新增文件系统、Git 状态、SQLite 迁移和前端状态测试。
- 外部依赖变更：无。

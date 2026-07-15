# 工程结构说明

本文档用于帮助开发助手理解当前工作区结构。内容只覆盖根目录及向下前三层目录，不深入业务源码。

## 范围

- 工作区根目录：`M:\workspace\git\Skiller`
- 覆盖深度：根目录及向下前三层目录
- 文档目的：说明源码、工程配置、文档、生成内容和 Git 仓库边界
- CodeGraph 可用性判断：只在具体 Git 仓库目录内判断，不在其父级工作区中统一判断

## 项目概览

Skiller 是跨平台 Skill 管理工具。前端使用 React、TypeScript 和 Vite，桌面端使用 Tauri 2 与 Rust。

## 顶层结构

```text
Skiller/
├── .github/              # GitHub Actions 工作流
├── .superpowers/         # 本地辅助流程材料
├── docs/                 # 方案、规格、计划和报告
├── graphify-out/         # 图谱或可视化输出，不作为主源码入口
├── public/               # 前端静态资源
├── README.assets/        # README 引用资源
├── src/                  # React/TypeScript 前端源码
├── src-tauri/            # Tauri/Rust 桌面端源码与配置
├── Cargo.toml            # Rust workspace 配置
├── package.json          # 前端依赖与开发脚本
└── README.md             # 项目说明与运行指南
```

## 目录职责

| 路径 | 说明 |
| --- | --- |
| `.github/workflows/` | 持续集成与发布工作流。 |
| `.superpowers/` | 辅助设计或讨论材料，不作为产品源码入口。 |
| `docs/superpowers/` | 项目计划、规格和报告。 |
| `graphify-out/` | 已生成的图谱或可视化结果，不作为主源码入口。 |
| `public/` | Vite 前端静态资源。 |
| `README.assets/` | 项目说明文档使用的图片等资源。 |
| `src/` | React 应用、页面、组件、状态、API 封装、类型与测试。 |
| `src-tauri/src/` | Rust 后端命令、数据访问、模型、服务与工具。 |
| `src-tauri/tests/` | Rust 集成测试。 |
| `src-tauri/examples/` | Rust 示例或独立验证程序。 |
| `src-tauri/gen/` | Tauri 生成内容，不作为手工维护的主源码入口。 |
| `src-tauri/icons/` | 桌面端及移动端应用图标。 |
| `src-tauri/test_db/` | 测试数据库相关内容。 |

## 前三层目录

```text
Skiller/
├── .github/
│   └── workflows/
├── .superpowers/
│   └── brainstorm/
├── docs/
│   └── superpowers/
│       ├── plans/
│       ├── reports/
│       └── specs/
├── graphify-out/
├── public/
├── README.assets/
├── src/
│   ├── api/
│   ├── components/
│   ├── contexts/
│   ├── data/
│   ├── hooks/
│   ├── i18n/
│   ├── pages/
│   ├── stores/
│   ├── test/
│   ├── types/
│   └── utils/
└── src-tauri/
    ├── capabilities/
    ├── examples/
    ├── gen/
    ├── icons/
    ├── src/
    │   ├── commands/
    │   ├── db/
    │   ├── models/
    │   ├── services/
    │   └── utils/
    ├── test_db/
    └── tests/
```

## 仓库边界

当前工作区根目录本身就是实际 Git 仓库，前三层内未发现其他嵌套 Git 仓库。

| 仓库路径 | 当前固定分支 | CodeGraph | 说明 |
| --- | --- | --- | --- |
| `M:\workspace\git\Skiller` | `main` | 已初始化 | Skiller 单仓库工程。 |

## CodeGraph 使用规则

- 仅在 `M:\workspace\git\Skiller` 这个实际 Git 仓库目录内判断和使用 CodeGraph。
- 当前仓库已存在 `.codegraph/`，索引初始化完成。
- 理解模块、流程和架构时优先使用 `codegraph_explore`。
- 只查符号位置时使用 `codegraph_search`；查看调用与影响时使用对应的 callers、callees 或 impact 工具。
- 不要用文本搜索重复验证 CodeGraph 已返回的符号结果。
- Git 与 CodeGraph 命令均应在具体仓库目录执行。

## 开发助手使用建议

- 开始处理任务前，先读取本文件，再根据任务进入 `src/` 或 `src-tauri/`。
- 前端功能通常从 `src/pages/`、`src/components/`、`src/stores/` 和 `src/api/` 定位。
- 桌面端功能通常从 `src-tauri/src/commands/`、`services/`、`db/` 和 `models/` 定位。
- 不要把 `graphify-out/`、`src-tauri/gen/`、构建目录或依赖目录作为主源码入口。

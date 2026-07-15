# 工程工作入口

处理本工程前，请先阅读：

- `AI_PROJECT_STRUCTURE.md`

该文件描述当前工作区前三层目录结构、Git 仓库边界、当前分支和源码入口。

CodeGraph 可用性只在具体 Git 仓库目录内判断，不在其父级工作区中统一判断。
当前仓库的 CodeGraph 已初始化；代码理解应优先使用 CodeGraph，再按需读取具体文件。

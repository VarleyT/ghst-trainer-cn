# CLAUDE.md

本仓库是 [ghstace/ghst-trainer](https://github.com/ghstace/ghst-trainer) 的定制 Fork。以下 Git 约定为后续开发必须遵守的规则。

## 远程仓库

| 远程 | 地址 | 用途 |
|------|------|------|
| `origin` | 自己的 Fork（https://github.com/VarleyT/ghst-trainer-cn.git） | 日常推送 |
| `upstream` | https://github.com/ghstace/ghst-trainer.git | 只读，获取上游原版代码 |

- 不要重复添加已存在的远程，不要擅自修改 `origin` 地址。
- **未经用户明确授权，不得向 `upstream` 推送任何内容。**（本地已将 upstream 的 push URL 设为 `DISABLED`）

## 分支

| 分支 | 说明 |
|------|------|
| `main` | 主要开发分支，GitHub 默认分支。包含上游代码 + 所有自定义功能。 |
| `upstream-main` | 上游原版镜像，始终与 `upstream/main` 一致，只允许 Fast-forward。**禁止任何自定义修改。** |
| `feature/*` | 可选的独立功能分支（如 `feature/i18n`、`feature/zh-cn`、`feature/custom-hotkeys`），完成后合并回 `main`。 |

规则：

- 所有自定义功能只在 `main` 或 `feature/*` 上开发。
- `upstream-main` 仅作上游镜像，**禁止将 `main`（或任何自定义分支）合并进 `upstream-main`**。
- 合并上游更新一律使用 merge，不使用 rebase。
- 禁止 `push --force`、`reset --hard`、`branch -D` 等可能丢失提交或标签的操作，除非用户明确授权。

## 同步上游

收到"同步上游""更新原版代码"等指令时，执行：

```bash
bash scripts/sync-upstream.sh
```

脚本等价于以下流程，并附带安全检查（工作区干净、远程/分支存在、origin 上是否有其他设备未同步的提交、上游历史是否被重写、标签冲突）：

```bash
git fetch upstream --tags

git switch upstream-main
git merge --ff-only upstream/main
git push origin upstream-main
git push origin --tags

git switch main
git merge upstream-main
git push origin main
```

正常完成后停留在 `main`。脚本任何一步失败都会停止并说明原因，不会自动强推或覆盖。

### 冲突处理

脚本在 `main` 合并冲突时会停止并列出冲突文件。处理原则：

1. 用 `git log -p --merge -- <文件>`、`git diff main...upstream-main -- <文件>` 弄清上游改了什么、为什么改。
2. 分析上游修改与本地自定义功能（i18n、中文支持、热键等）的关系，手动整合双方逻辑。
3. **不能简单地用 `--ours` / `--theirs` 或整文件复制让任意一方覆盖另一方。**
4. 解决后构建验证（`cargo build`），再 `git add` + `git commit`，最后 `git push origin main`。

如果脚本报告上游历史被重写或标签冲突，停止操作并向用户报告，不要自行强制处理。

## 代码修改原则

- 尽量不违背上游框架：沿用上游的模块结构、命名、数据流和配置方式，不做大范围重构或重排。
- 以"补丁"方式在上游代码中加入改动：优先新增文件/函数、加挂钩点，对上游原文件只做最小、集中的改动，便于以后合并上游更新时减少冲突。
- 上游已有的功能或实现方式，优先复用或扩展，不另起一套。

## 提交规范

- **任何 `git commit` 前必须先向用户展示改动摘要和提交信息，经用户确认后才能提交。** 推送同理。
- 提交信息使用 Conventional Commits 格式，描述用中文：`<type>(<scope>): <中文描述>`
  - 例：`feat(display): 新增中文菜单显示`、`fix(hotkey): 修复自定义热键冲突`、`chore(git): 添加上游同步脚本`
  - type：`feat` `fix` `refactor` `docs` `test` `chore` `perf` `ci`
  - 如需正文，同样用中文。

## 版本标签

- 上游标签（`v0.5.2` 等）原样同步，不得修改或删除。
- 自定义版本发布使用独立前缀，避免与上游冲突，例如：`cn-v0.5.2.1`（基于上游 v0.5.2 的第 1 个定制版）。

## GitHub Actions

| 工作流 | 来源 | 触发 | 作用 |
|--------|------|------|------|
| `.github/workflows/build.yml` | 上游 | push `main`、`v*` 标签、PR、手动 | test + clippy(`-D warnings`) + 构建 DLL artifact；`v*` 标签发布 Release |
| `.github/workflows/release-cn.yml` | 本 Fork | `cn-v*` 标签、手动 | 同样的构建检查，`cn-v*` 标签发布定制版 Release |

- `build.yml` 只打了一处补丁：`release` 作业加 `!github.event.repository.fork` 条件，避免同步上游 `v*` 标签时在 Fork 上发布原版 Release。同步上游若此处冲突，保留该条件并合入上游其他改动。
- `release-cn.yml` 的构建步骤复制自 `build.yml`；上游修改 `build.yml` 构建步骤（工具链、打包文件等）时，需同步更新 `release-cn.yml`。
- 定制代码必须通过 `cargo test` 和 `cargo clippy --workspace --all-targets -- -D warnings`，否则 CI 失败。
- Fork 默认禁用 Actions，需要在 GitHub 仓库 Actions 页面手动启用。

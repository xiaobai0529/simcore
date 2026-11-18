# 贡献与协作指南 (Contributing Guide)

欢迎参与 **SimCore** 的研发、教学实验扩展与缺陷修复。为保持代码库整洁与测试可复现性，请在提交代码前遵循以下工程规范。

---

## 1. 核心工程原则

1. **零外部第三方依赖**：10 个 workspace crate 仅允许使用 Rust 标准库（`std`）与工作区内其他 crate 的路径依赖，禁止向 `Cargo.toml` 引入外部 crates.io 包，以确保在无外网的教学机房与 openEuler 环境下 `--offline` 一次构建通过。
2. **安全 Rust 约束**：所有 crate 入口（`lib.rs` / `main.rs`）统一启用 `#![forbid(unsafe_code)]`，禁止引入 `unsafe` 代码块。
3. **无外网静态资源**：`web/` 与 `presentation/` 下的前端资源不得引用外部 CDN、字体或远端脚本。
4. **文档与代码同步**：新增或修改公开 API、CLI 子命令、Web REST 端点或教学实验时，须同步更新 [README.md](README.md) 与 [docs/design.md](docs/design.md)。

---

## 2. 本地分支与提交规范

建议采用 **Feature Branch + Pull/Merge Request** 协作方式：

```bash
# 从 main 拉出特性分支
git checkout -b feat/sv48-tlb-opt

# 提交信息采用 Conventional Commits 规范
git commit -m "feat(core): add Sv48 4-level page table walker"
```

常用前缀：`feat`、`fix`、`perf`、`docs`、`test`、`refactor`、`chore`。提交信息保持简明，聚焦变更动机与范围；切勿提交个人隐私信息、编译产物或临时缓存。

---

## 3. 提交前自检清单

在发起合并请求前，请确保以下命令全部通过（零警告）：

```bash
# 1. 静态合规、零外部依赖与 Markdown/Mermaid 门禁检查
python3 -B scripts/verify_contest_ready.py --fast --strict-mermaid-br

# 2. 全仓编译、单测与 Rustdoc 零警告检查
RUSTFLAGS="-D warnings" cargo test --workspace
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps

# 3. 11 阶实验与差分模糊测试闭环验证
cargo run --release -p simcore-cli -- lab --verify-all --difftest
cargo run --release -p simcore-cli -- fuzz --cases 25 --steps 300
```

> **Windows (`x86_64-pc-windows-gnu`) 说明**：项目根目录 `.cargo/config.toml` 已为 GNU 工具链配置 `link-self-contained=yes`，直接执行 `cargo test --workspace` 即可；Linux / openEuler 环境无需额外配置。

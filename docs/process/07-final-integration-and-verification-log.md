# 开发记录七：SimOS 微内核联调、差分模糊测试与全仓代码走读修复

- **所属项目**：SimCore — 面向操作系统教学与全栈微架构剖析的 RISC-V 多核全系统模拟器
- **参赛队伍**：复旦大学 `SimCore`（`T2026102469913154`）
- **文档许可**：CC-BY-SA 4.0（详见根目录 `LICENSE-DOCS`）

---

## 1. SimOS v1.0 综合微内核与随机化差分模糊验证

在十一阶独立教学实验全部跑通的基础上，我们进一步补充了两个面向集成测试与系统验证的子模块：

1. **独立综合微内核与系统负载（`simos/`）**：
   - `simos/kernel/simos_v1.S` 将物理内存保护（PMP）、Goldfish RTC 墙钟读取、Sv39 三级页表映射、`Sstc` 监管态定时器比较与用户态系统调用（`SYS_WRITE`/`SYS_GETPID`/`SYS_GETTIME`/`SYS_EXIT`）整合进同一个可引导内核镜像；
   - 配套编写了三个由 `SysC -O3` 编译运行的裸机系统剖析程序（`matrix_roofline.sc` 分块矩阵乘、`rva23_crypto_hash.sc` 位操作哈希校验、`buddy_alloc_sim.sc` 物理页帧分配模拟）以及 `SimFS` 512B 扇区镜像打包校验脚本 `mkfs_simfs.py`。
2. **随机指令流差分模糊测试（`crates/simcore-fuzz`）**：
   - 单元测试与固定教学实验往往难以覆盖全部寄存器别名组合与边界立即数。`simcore-fuzz` 基于确定性伪随机种子生成包含 RV64I/M/A、16 位 RVC 压缩指令及 42 条 `B + Zicond` 扩展指令的合法程序片段，将开启 `SoftTLB + 宏指令融合` 的快路径实例与关闭所有缓存的参考解释器置于逐指令锁步比对下运行。
   - 默认及实机压力测试（`simcore fuzz --cases 200 --steps 1000`）与 11 阶教学实验、`SimOS v1.0` 及三个系统应用合计完成了 **`690,239` 次指令级 `DiffTest` 状态比对**（含融合超循环 `run_steps` 与 Scratch DRAM 端到端校验），未出现寄存器或 CSR 失配。

---

## 2. 全仓交叉代码走读与协议细节修复

在封版前对十个 Rust Crate、前端脚本与实验文档的逐文件走读中，我们定位并修复了以下几处规范边界与交互细节问题：

| 涉及模块 | 发现的边界问题 | 修复方式与回归验证 |
| :--- | :--- | :--- |
| `simcore-hw` (`pmp.rs`, `rtc.rs`) | 1) 未置锁定位（`L=0`）的 PMP 条目在 M 态发生跨区间边界访存时未按特权规范 §3.7.1 报错；<br>2) 分两次 32 位写 `RTC_ALARM_HIGH/LOW` 期间可能产生短暂撕裂比较值 | 1) 将跨边界包含性检查改为无条件判断 `if !fully_contained { return false; }`；<br>2) 写 `ALARM_HIGH` 时仅更新暂存高字，待写 `ALARM_LOW` 时原子提交 64 位阈值 |
| `simcore-core` (`exec.rs`, `mmu.rs`) | 1) `csrrs`/`csrrc` 操作 `mip`/`sip` 时若基于合成中断值回写，会把外部 PLIC `SEIP` 误锁存进软件位 `mip_sw`；<br>2) `Sv48` 下快表与 `sfence.vma` 需使用 36 位完整 VPN 掩码以区分恒等区与 `0xFFFF_8000_...` 高半核 | 1) `rd` 返回合成 `effective_mip`，但写回掩码仅作用于 `mip_sw`；<br>2) 按当前 `satp` 模式提取完整 27/36 位 VPN，并在写 VirtIO MMIO 触发 DMA 时同步失效译码缓存 |
| `simcore-pipeline` (`ooo.rs`) | 4 发射乱序核 `LSQ` 在年长 Store 与年轻 Load 之间夹有原子指令（AMO/LR/SC）或未解析地址 Store 时仍可能触发存储转发 | 反向扫描 `LSQ` 遇到同地址/未知地址原子操作或未知地址 Store 时立即中止转发，等待前序访存完成 |
| `simcore-compiler` (`codegen.rs`, `ir.rs`) | 1) 非 ASCII（如中文 UTF-8）字符串字面量按 Unicode 标量值输出四位十六进制转义导致汇编端按两字节截断；<br>2) 大小超过 8 字节但仅 4 字节对齐的结构体赋值发出了 8 字节 `ld`/`sd` | 1) 对 `> U+00FF` 字符按 `encode_utf8` 逐字节输出 `\xHH`；<br>2) 结构体块拷贝位宽同时受剩余长度、结构体对齐度与偏移同余约束 |
| `simcore-cli` & `web/` | 1) HTTP 服务处理 `HEAD` 请求时仍发送响应正文；<br>2) GDB RSP 在第 0 步收到逆向 `$bs`/`$bc` 时返回普通 `S05` 而非日志起点标识；<br>3) TUI 首次进入循环前未先刷新提示符；<br>4) Web 多核视图单步 POST 请求未携带当前选中 Hart 编号 | 1) `HEAD` 保留 `Content-Length` 但省略响应体；<br>2) 步数为 0 时返回标准 `T05replaylog:begin;`；<br>3) 循环外与每轮末尾显式 `flush()` 输出提示符；<br>4) 状态类 POST 统一附带 `?hart=` 查询参数并补齐前端 `Sv48` 四级视图 |

---

## 3. 质量门禁终检与 openEuler/Linux 实测结果

全工作空间通过以下构建、容器与静态质量门禁：
- `cargo clippy --workspace --all-targets -- -D warnings`、`RUSTFLAGS="-D warnings" cargo test --workspace` 与 `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`（Ubuntu 24.04 x86_64 `rustc 1.100.1`）：十个 Crate 共 **`369` 项测试（363 项单元/集成测试 + 6 项文档测试）全部通过**，编译与文档生成零警告；
- `openeuler/openeuler:24.03-lts` 多阶段 Docker 容器离线构建与实测（原生 `rustc 1.82.0` / `cargo 1.82.0` `--release --offline`）：全部 `369` 项工作空间测试通过，`simcore lab --verify-all --difftest`（`11/11` 实验，`90,346` 周期 / `91,522` 指令 / `91,570` 次锁步提交 `0` 偏差）及 `simcore fuzz --cases 200 --steps 1000`（`194,462` 条退休指令 `0` 偏差）全部通过；
- `python3 -B scripts/verify_contest_ready.py`：8 项全量质量门禁（交付文件与双协议完整性、零第三方外部依赖与 `#![forbid(unsafe_code)]`、Git 追踪列表零隐私文件、Markdown 相对链接与 Mermaid 纯语法检查、`web/app.js` 语法检查、测试与文档零警告及 11 阶 `DiffTest`）全部通过。

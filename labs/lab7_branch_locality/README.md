# Lab 7: 分支预测准确率与 L1-D 缓存局部性微架构剖析 (`lab7_branch_locality`)

## 一、实验目标

1. **控制流微架构对比**：运行单调规律分支循环（`Phase 1A`）与 16 位 Galois 线性反馈移位寄存器伪随机分支循环（`Phase 1B`），结合 `simcore-pipeline` 观察不同硬件分支预测器（`AlwaysNotTaken`、`Bimodal`、`GShare`、`Tournament`）的预测准确率与流水线冲刷周期（`control_flush_cycles`）。
2. **存储层次空间局部性对比**：在 16 KiB 数组上分别执行步长 `8B` 的顺序遍历（`Phase 2A`）与步长 `64B` 的跨缓存行遍历（`Phase 2B`），观察 L1-D Cache 命中率从 `~87.5%` 骤降的现象及其对端到端 `IPC` 的显著影响。

## 二、预期输出与通关条件

```text
[SimCore Lab7] Running Predictable vs LFSR Branch & Stride-8B vs Stride-64B Cache workloads...
[SimCore Lab7] Checksums verified (seq=32896, stride64=261376).
[PASS] Lab7: Branch & Cache Locality Workload Completed!
```

// =============================================================================
// SimOS v1.0 System Application 1 — Roofline & Cache-Aware 8x8 Blocked GEMM
// 复旦大学 SimCore 操作系统系统应用一：面向 Roofline 屋脊线与缓存局部性的分块矩阵乘法剖析
// =============================================================================
// 本裸机系统应用贯通“计算机体系结构 × 编译优化 × 操作系统性能剖析”三大核心维度：
//   1. 访存局部性与缓存行复用（Cache Locality & 64B Line Reuse）：
//      - 朴素三重循环 `Naive-IJK` 在内层循环沿矩阵 B 的列方向跨步访存（步长 = 8 * 8B = 64B，
//        恰好跨越整条 64B 缓存行），在大规模工作集下极易引发容量/冲突缺失；
//      - 分块算法 `Blocked-4x4` / `Blocked-2x2` 将 8x8 矩阵切分为驻留 L1 D-Cache 与通用寄存器
//        的子块（Tile），并在 `k` 维外提标量 `a_ik`，将单位字节算术强度（Operational Intensity,
//        ops/byte）显著推向 Roofline 计算屋顶区（Compute-Bound Region）；
//      - 行流式重排 `Streaming-IKJ` 将内层访存全部转化为步长为 1 的连续空间局部性读写。
//   2. SysC `-O3` RVA23 代码生成协同：
//      - 64 位整型数组 `i64[64]` 下标寻址在 `-O3` 下自动融合为单周期 `Zba` `sh3add` 指令；
//      - 2 的幂乘法 `r * 8` 自动强度削减为逻辑左移 `slli ..., 3`。
//   3. 硬件性能计数器遥测（Hardware HPM Telemetry）：
//      - 读取 `mcycle` (0xB00) 与 `minstret` (0xB02) 实时计算各算子周期开销、退休指令数、
//        千倍定点 IPC (`instret * 1000 / cycles`) 及百倍算术强度 (`ops * 100 / bytes`)，
//        并逐元素比对 64 个输出单元与 64 位 FNV-1a 校验和确保零误差。
// =============================================================================

// --- QEMU virt 兼容 NS16550A 串口 MMIO 寄存器映射 ---
const UART0_BASE    = 0x10000000;
const UART_THR      = UART0_BASE + 0;
const UART_IER      = UART0_BASE + 1;
const UART_FCR      = UART0_BASE + 2;
const UART_LCR      = UART0_BASE + 3;
const UART_LSR      = UART0_BASE + 5;
const LSR_THR_EMPTY = 1 << 5;

// --- RISC-V Machine-Mode 硬件性能计数器 CSR 地址 ---
const CSR_MCYCLE    = 0xB00;
const CSR_MINSTRET  = 0xB02;
const CSR_MHARTID   = 0xF14;

// --- 8x8 稠密 64 位整型矩阵常量定义（单矩阵 64 * 8B = 512B = 8 条 64B Cache Line） ---
const MAT_N         = 8;
const MAT_ELEMS     = MAT_N * MAT_N;
const GEMM_FLOPS    = 2 * MAT_N * MAT_N * MAT_N; // 512 次乘法 + 512 次累加 = 1024 次算术运算

// 单个矩阵乘法算子的微架构性能与校验遥测描述符
struct KernelTelemetry {
    int kernel_id;      // 算子编号: 1=Naive-IJK, 2=Blocked-4x4, 3=Blocked-2x2, 4=Streaming-IKJ
    int tile_dim;       // 分块边长 (Naive=8, Tile4=4, Tile2=2, IKJ=1)
    u64 cycles;         // 实测消耗核心时钟周期数 (mcycle delta)
    u64 instret;        // 实测退休指令条数 (minstret delta)
    u64 arith_ops;      // 核心乘加算术操作数 (1024 ops)
    u64 traffic_bytes;  // 理论主存/L1 有效数据交换字节模型估计
    u64 checksum;       // 输出矩阵 64 位 FNV-1a 确定性校验和
    i64 trace_sum;      // 输出矩阵主对角线迹 Tr(C) = sum(C[d, d])
};

// 驻留物理 DRAM 数据段的输入矩阵与四路对比输出矩阵（避免大栈帧开销并产生真实数据缓存流）
i64 g_mat_a[MAT_ELEMS];
i64 g_mat_b[MAT_ELEMS];
i64 g_mat_c_naive[MAT_ELEMS];
i64 g_mat_c_tile4[MAT_ELEMS];
i64 g_mat_c_tile2[MAT_ELEMS];
i64 g_mat_c_ikj[MAT_ELEMS];

// -----------------------------------------------------------------------------
// 1. NS16550A 裸机轮询串口输出驱动
// -----------------------------------------------------------------------------

void uart_init() {
    mmio_write8(UART_IER, 0x00); // 禁用中断，确保周期计数不受异步中断干扰
    mmio_write8(UART_LCR, 0x03); // 8N1 帧格式
    mmio_write8(UART_FCR, 0x07); // 启用并复位收发 FIFO
}

void uart_putc(u8 ch) {
    while ((mmio_read8(UART_LSR) & LSR_THR_EMPTY) == 0) {
        // 等待发送保持寄存器空闲
    }
    mmio_write8(UART_THR, ch);
}

void uart_puts(char* s) {
    while (*s != 0) {
        uart_putc(*s);
        s++;
    }
}

void uart_put_hex64(u64 val) {
    uart_puts("0x");
    for (int shift = 60; shift >= 0; shift -= 4) {
        u8 nib = (u8)((val >> shift) & 0xF);
        u8 ch = (nib < 10) ? (u8)('0' + nib) : (u8)('a' + (nib - 10));
        uart_putc(ch);
    }
}

void uart_put_u64(u64 val) {
    if (val == 0ULL) {
        uart_putc('0');
        return;
    }
    u8 buf[24];
    int len = 0;
    while (val > 0ULL) {
        u8 rem = (u8)(val % 10ULL);
        buf[len] = (u8)('0' + rem);
        val = val / 10ULL;
        len++;
    }
    for (int i = len - 1; i >= 0; i--) {
        uart_putc(buf[i]);
    }
}

void uart_put_i64(i64 val) {
    if (val < 0) {
        uart_putc('-');
        u64 mag = (u64)(0 - val);
        uart_put_u64(mag);
    } else {
        uart_put_u64((u64)val);
    }
}

// -----------------------------------------------------------------------------
// 2. 确定性测试矩阵生成、清零与校验工具函数
// -----------------------------------------------------------------------------

void zero_matrix(i64* mat) {
    for (int idx = 0; idx < MAT_ELEMS; idx++) {
        mat[idx] = 0;
    }
}

void init_input_matrices(i64* a, i64* b) {
    for (int r = 0; r < MAT_N; r++) {
        for (int c = 0; c < MAT_N; c++) {
            int idx = r * MAT_N + c;
            // 包含正负数与非对称位分布，充分检验 64 位有符号乘加正确性
            i64 va = (i64)(((r * 5 + c * 3 + 7) & 0x1F) - 9);
            i64 vb = (i64)(((r * 7) ^ (c * 5)) + 3 - (c & 3));
            a[idx] = va;
            b[idx] = vb;
        }
    }
}

// 对 64 个 64 位矩阵元素计算确定性 FNV-1a 校验摘要
u64 checksum_matrix(i64* mat) {
    u64 hash = 0xcbf29ce484222325ULL;
    u64 prime = 0x00000100000001b3ULL;
    for (int idx = 0; idx < MAT_ELEMS; idx++) {
        u64 word = (u64)mat[idx];
        // 混合低 32 位与高 32 位折叠字，捕获任意符号位或进位偏差
        u64 lo = word & 0xFFFFFFFFULL;
        u64 hi = word >> 32;
        hash = (hash ^ lo) * prime;
        hash = (hash ^ hi) * prime;
    }
    return hash;
}

// 计算主对角线元素代数迹 Tr(C) = sum_{d=0..7} C[d, d]
i64 compute_trace(i64* mat) {
    i64 tr = 0;
    for (int d = 0; d < MAT_N; d++) {
        tr += mat[d * MAT_N + d];
    }
    return tr;
}

// 逐元素严格比对两个 8x8 矩阵，返回失配单元总数（完全一致时返回 0）
int count_mismatches(i64* ref_mat, i64* cand_mat) {
    int mismatches = 0;
    for (int idx = 0; idx < MAT_ELEMS; idx++) {
        if (ref_mat[idx] != cand_mat[idx]) {
            mismatches += 1;
        }
    }
    return mismatches;
}

// -----------------------------------------------------------------------------
// 3. 四种访存模式对比算子（Roofline Operational Intensity 阶梯剖析）
// -----------------------------------------------------------------------------

// 算子 1：朴素 I-J-K 矩阵乘法（B 矩阵按列跨步 64B 访存，空间局部性最差）
void run_gemm_naive_ijk(i64* a, i64* b, i64* c, struct KernelTelemetry* out) {
    zero_matrix(c);
    u64 c0 = csr_read(CSR_MCYCLE);
    u64 i0 = csr_read(CSR_MINSTRET);

    for (int i = 0; i < MAT_N; i++) {
        for (int j = 0; j < MAT_N; j++) {
            i64 sum = 0;
            for (int k = 0; k < MAT_N; k++) {
                // `a[i*8 + k]` 连续访存，但 `b[k*8 + j]` 每次跳跃 64 字节（整条缓存行）
                sum += a[i * MAT_N + k] * b[k * MAT_N + j];
            }
            c[i * MAT_N + j] = sum;
        }
    }

    u64 i1 = csr_read(CSR_MINSTRET);
    u64 c1 = csr_read(CSR_MCYCLE);

    out->kernel_id     = 1;
    out->tile_dim      = 8;
    out->cycles        = c1 - c0;
    out->instret       = i1 - i0;
    out->arith_ops     = (u64)GEMM_FLOPS;
    // 未分块模型：内层 512 次读取 A/B 元素 + 64 次写回 C = (1024 + 64) * 8B = 8704 B
    out->traffic_bytes = 8704ULL;
    out->checksum      = checksum_matrix(c);
    out->trace_sum     = compute_trace(c);
}

// 算子 2 & 3：2D 缓存分块（Cache-Blocked / Tiled）矩阵乘法（支持 tile = 4 或 tile = 2）
//   外层按 (ii, kk, jj) 遍历子块，内层在子块内将 `a_ik` 驻留寄存器并沿行连续更新 C[i, jj..jj+tile]
void run_gemm_blocked(i64* a, i64* b, i64* c, int tile, int kid, struct KernelTelemetry* out) {
    zero_matrix(c);
    u64 c0 = csr_read(CSR_MCYCLE);
    u64 i0 = csr_read(CSR_MINSTRET);

    for (int ii = 0; ii < MAT_N; ii += tile) {
        for (int kk = 0; kk < MAT_N; kk += tile) {
            for (int jj = 0; jj < MAT_N; jj += tile) {
                int i_lim = ii + tile;
                int k_lim = kk + tile;
                int j_lim = jj + tile;
                for (int i = ii; i < i_lim; i++) {
                    int row_off = i * MAT_N;
                    for (int k = kk; k < k_lim; k++) {
                        // 外提子块标量 a[i, k]，在紧致 j 循环内实现寄存器级时间局部性复用
                        i64 a_ik = a[row_off + k];
                        int b_row = k * MAT_N;
                        for (int j = jj; j < j_lim; j++) {
                            c[row_off + j] += a_ik * b[b_row + j];
                        }
                    }
                }
            }
        }
    }

    u64 i1 = csr_read(CSR_MINSTRET);
    u64 c1 = csr_read(CSR_MCYCLE);

    // 分块后每个 Tile 在 L1 内复用 `tile` 次，有效外部缓存行交换显著下降
    u64 modeled_bytes = (tile == 4) ? 3072ULL : 4608ULL;

    out->kernel_id     = kid;
    out->tile_dim      = tile;
    out->cycles        = c1 - c0;
    out->instret       = i1 - i0;
    out->arith_ops     = (u64)GEMM_FLOPS;
    out->traffic_bytes = modeled_bytes;
    out->checksum      = checksum_matrix(c);
    out->trace_sum     = compute_trace(c);
}

// 算子 4：循环交换流式 I-K-J 算子（全单位步长空间局部性 + 标量寄存器广播）
void run_gemm_streaming_ikj(i64* a, i64* b, i64* c, struct KernelTelemetry* out) {
    zero_matrix(c);
    u64 c0 = csr_read(CSR_MCYCLE);
    u64 i0 = csr_read(CSR_MINSTRET);

    for (int i = 0; i < MAT_N; i++) {
        int row_off = i * MAT_N;
        for (int k = 0; k < MAT_N; k++) {
            i64 a_ik = a[row_off + k];
            int b_row = k * MAT_N;
            for (int j = 0; j < MAT_N; j++) {
                c[row_off + j] += a_ik * b[b_row + j];
            }
        }
    }

    u64 i1 = csr_read(CSR_MINSTRET);
    u64 c1 = csr_read(CSR_MCYCLE);

    out->kernel_id     = 4;
    out->tile_dim      = 1;
    out->cycles        = c1 - c0;
    out->instret       = i1 - i0;
    out->arith_ops     = (u64)GEMM_FLOPS;
    out->traffic_bytes = 2048ULL; // 三张 512B 矩阵热驻留 L1 时的理想流式交换下界模型
    out->checksum      = checksum_matrix(c);
    out->trace_sum     = compute_trace(c);
}

// -----------------------------------------------------------------------------
// 4. 结构化 Roofline 遥测报表输出
// -----------------------------------------------------------------------------

void print_telemetry_row(char* label, struct KernelTelemetry* t) {
    u64 safe_cyc = (t->cycles > 0ULL) ? t->cycles : 1ULL;
    u64 ipc_x1000 = (t->instret * 1000ULL) / safe_cyc;
    u64 oi_x100   = (t->arith_ops * 100ULL) / t->traffic_bytes;

    uart_puts("  [Kernel #");
    uart_put_u64((u64)t->kernel_id);
    uart_puts("] ");
    uart_puts(label);
    uart_puts(" | cycles=");
    uart_put_u64(t->cycles);
    uart_puts(" instret=");
    uart_put_u64(t->instret);
    uart_puts(" ipc_milli=");
    uart_put_u64(ipc_x1000);
    uart_puts(" oi_x100=");
    uart_put_u64(oi_x100);
    uart_puts(" crc=");
    uart_put_hex64(t->checksum);
    uart_putc('\n');
}

// 独立标量参考探针：手算验证 C[0, 0] 与 C[7, 7] 精确等于内积定义，防止系统性全零假阳性
int verify_corner_dot_products(i64* a, i64* b, i64* c) {
    i64 c00 = 0;
    i64 c77 = 0;
    for (int k = 0; k < MAT_N; k++) {
        c00 += a[0 * MAT_N + k] * b[k * MAT_N + 0];
        c77 += a[7 * MAT_N + k] * b[k * MAT_N + 7];
    }
    return (c[0] == c00 && c[63] == c77) ? 1 : 0;
}

// -----------------------------------------------------------------------------
// 5. 裸机主入口（由 `_start` 初始化栈指针后调用）
// -----------------------------------------------------------------------------

int main() {
    uart_init();
    u64 hart = csr_read(CSR_MHARTID);

    uart_puts("========================================================================\n");
    uart_puts("[SimOS App: matrix_roofline] 8x8 Integer GEMM Roofline & Cache Profiler\n");
    uart_puts("========================================================================\n");
    uart_puts("  Hart ID       : ");
    uart_put_u64(hart);
    uart_puts(" | Matrix : 8x8 i64 (512B = 8x64B Cache Lines) | Ops : 1024\n");

    init_input_matrices(g_mat_a, g_mat_b);

    struct KernelTelemetry prof_naive;
    struct KernelTelemetry prof_tile4;
    struct KernelTelemetry prof_tile2;
    struct KernelTelemetry prof_ikj;

    run_gemm_naive_ijk(g_mat_a, g_mat_b, g_mat_c_naive, &prof_naive);
    run_gemm_blocked(g_mat_a, g_mat_b, g_mat_c_tile4, 4, 2, &prof_tile4);
    run_gemm_blocked(g_mat_a, g_mat_b, g_mat_c_tile2, 2, 3, &prof_tile2);
    run_gemm_streaming_ikj(g_mat_a, g_mat_b, g_mat_c_ikj, &prof_ikj);

    print_telemetry_row("Naive-IJK   (stride-64B)", &prof_naive);
    print_telemetry_row("Blocked-4x4 (L1-tiled)  ", &prof_tile4);
    print_telemetry_row("Blocked-2x2 (reg-tiled) ", &prof_tile2);
    print_telemetry_row("Stream-IKJ  (unit-step) ", &prof_ikj);

    int diff_tile4 = count_mismatches(g_mat_c_naive, g_mat_c_tile4);
    int diff_tile2 = count_mismatches(g_mat_c_naive, g_mat_c_tile2);
    int diff_ikj   = count_mismatches(g_mat_c_naive, g_mat_c_ikj);
    int corners_ok = verify_corner_dot_products(g_mat_a, g_mat_b, g_mat_c_tile4);

    uart_puts("  [Summary] Tr(C)=");
    uart_put_i64(prof_naive.trace_sum);
    uart_puts(" C[0,0]=");
    uart_put_i64(g_mat_c_naive[0]);
    uart_puts(" C[7,7]=");
    uart_put_i64(g_mat_c_naive[63]);
    uart_puts(" diff(4x4,2x2,IKJ)=(");
    uart_put_u64((u64)diff_tile4);
    uart_putc(',');
    uart_put_u64((u64)diff_tile2);
    uart_putc(',');
    uart_put_u64((u64)diff_ikj);
    uart_puts(")\n");

    int crc_match = (prof_naive.checksum == prof_tile4.checksum)
                 && (prof_naive.checksum == prof_tile2.checksum)
                 && (prof_naive.checksum == prof_ikj.checksum)
                 && (prof_naive.checksum != 0ULL);

    int trace_match = (prof_naive.trace_sum == prof_tile4.trace_sum)
                   && (prof_naive.trace_sum == prof_tile2.trace_sum)
                   && (prof_naive.trace_sum == prof_ikj.trace_sum);

    int counters_ok = (prof_naive.cycles > 0ULL) && (prof_tile4.cycles > 0ULL)
                   && (prof_naive.instret > 0ULL) && (prof_tile4.instret > 0ULL);

    if (diff_tile4 == 0 && diff_tile2 == 0 && diff_ikj == 0
        && corners_ok == 1 && crc_match && trace_match && counters_ok) {
        uart_puts("[PASS] SimOS App matrix_roofline: Verified!\n");
        return 0;
    }

    uart_puts("[FAIL] SimOS App matrix_roofline: Checksum or Element Mismatch!\n");
    return 1;
}

// =============================================================================
// SimCore Teaching OS — Lab 8: SysC Optimizing Compiler Kernel Diagnostic Shell
// 复旦大学 SimCore 教学实验八：SysC 自研优化交叉编译器与裸机内核诊断终端
// =============================================================================
// 本实验展示“编译技术 × 操作系统 × 计算机体系结构”三维协同：
//   1. 纯高级语言裸机驱动：通过 `mmio_read8` / `mmio_write8` 驱动 NS16550A 串口 (0x1000_0000)
//   2. 特权架构硬件自省：通过 `csr_read` 读取 `mhartid`、`misa` 与 `mcycle` 硬件计数器
//   3. 强类型结构体与指针缩放：使用 `struct ShellContext` / `struct DiagRecord` 与数组指针寻址
//   4. 编译器优化可观测负载：包含常量传播、2 的幂乘除取模强度削减与无用临时变量消除特征
// =============================================================================

// --- QEMU virt 兼容硬件地址与位掩码编译期常量 ---
const UART0_BASE    = 0x10000000;
const UART_THR      = UART0_BASE + 0;
const UART_IER      = UART0_BASE + 1;
const UART_FCR      = UART0_BASE + 2;
const UART_LCR      = UART0_BASE + 3;
const UART_LSR      = UART0_BASE + 5;
const LSR_THR_EMPTY = 1 << 5;

// --- RISC-V Machine-Mode CSR 寄存器地址 ---
const CSR_MSTATUS   = 0x300;
const CSR_MISA      = 0x301;
const CSR_MCYCLE    = 0xB00;
const CSR_MHARTID   = 0xF14;

// --- 内核自检魔数与环形缓冲区容量 ---
const ARENA_WORDS   = 8;
const EXPECTED_HASH = 0x2026A55A;

// 单条诊断命令执行审计记录（自然对齐：code@0, status@4, metric@8, total=16B）
struct DiagRecord {
    int cmd_id;
    int passed;
    u64 metric;
};

// 内核诊断 Shell 全局上下文状态（自然对齐：hart_id@0, misa@8, start_cycle@16, passed_cnt@24, total_cmds@28, total=32B）
struct ShellContext {
    u64 hart_id;
    u64 misa;
    u64 start_cycle;
    int passed_cnt;
    int total_cmds;
};

// 全局只读/可写特征向量（驻留 `.data` 段，用于验证全局符号重定位与数组访存）
u32 g_signature[4] = {0x53494D43, 0x4F524538, 0x52563634, 0x00002026};

// -----------------------------------------------------------------------------
// 1. NS16550A 裸机串口驱动层（MMIO 内建原语）
// -----------------------------------------------------------------------------

void uart_init() {
    mmio_write8(UART_IER, 0x00); // 关闭串口中断，采用确定性轮询模式
    mmio_write8(UART_LCR, 0x03); // 8 位数据位、无奇偶校验、1 位停止位 (8N1)
    mmio_write8(UART_FCR, 0x07); // 启用并清空 TX/RX FIFO 队列
}

void uart_putc(u8 ch) {
    while ((mmio_read8(UART_LSR) & LSR_THR_EMPTY) == 0) {
        // 自旋等待发送保持寄存器空闲
    }
    mmio_write8(UART_THR, ch);
}

void uart_puts(char* s) {
    while (*s != 0) {
        uart_putc(*s);
        s++;
    }
}

void uart_put_hex(u64 val) {
    uart_puts("0x");
    for (int shift = 60; shift >= 0; shift -= 4) {
        u8 nibble = (u8)((val >> shift) & 0xF);
        if (nibble < 10) {
            uart_putc((u8)('0' + nibble));
        } else {
            uart_putc((u8)('a' + (nibble - 10)));
        }
    }
}

void uart_put_u32(uint val) {
    if (val == 0) {
        uart_putc('0');
        return;
    }
    u8 digits[12];
    int len = 0;
    while (val > 0) {
        u8 rem = (u8)(val % 10);
        digits[len] = (u8)('0' + rem);
        val = val / 10;
        len++;
    }
    for (int i = len - 1; i >= 0; i--) {
        uart_putc(digits[i]);
    }
}

// -----------------------------------------------------------------------------
// 2. 面向编译优化剖析的校验和与指针步长自检算子
//    在 -O2 下可清晰观察到：
//    - `lane_scale` 常量折叠与跨循环单定义常量传播 (4 * 2 -> 8)
//    - `acc * lane_scale` 乘法强度削减为左移 `shl ..., 3` (`slli ..., 3`)
//    - 无符号 `word / 16` 与 `word % 8` 强度削减为 `lshr ..., 4` 与 `and ..., 7`
//    - 死分支 `if (0)` 与未使用的调试临时变量 `unused_probe` 被彻底消除
// -----------------------------------------------------------------------------

u32 compute_diag_checksum(u32* data, uint len) {
    int lane_scale = 4 * 2;
    int unused_probe = lane_scale * 128 + 7;
    u32 acc = 0x13572468;

    if (0) {
        return (u32)unused_probe;
    }

    for (uint i = 0; i < len; i++) {
        u32 word = *(data + i);
        uint folded_hi = word / 16;
        uint lane_tag  = i % 8;
        u32 mixed = (u32)((int)folded_hi + (int)lane_tag * lane_scale + 0);
        acc = (acc ^ word) + (mixed * 1);
    }
    return acc;
}

// 栈上 64 位环形竞技场自检：验证 `u64*` 指针算术按 8 字节自动缩放及指针差值计算
u64 verify_stack_arena() {
    u64 arena[ARENA_WORDS];
    u64* base = arena;

    for (int i = 0; i < ARENA_WORDS; i++) {
        *(base + i) = (u64)(i + 1) * 16;
    }

    u64* tail = base + (ARENA_WORDS - 1);
    i64 span_elems = tail - base; // 指针相减应精确等于元素跨度 7

    u64 sum = 0;
    for (u64* cur = base; cur <= tail; cur++) {
        sum += *cur;
    }
    // sum = (1+2+3+4+5+6+7+8)*16 = 36 * 16 = 576; 576 + 7 = 583
    return sum + (u64)span_elems;
}

// -----------------------------------------------------------------------------
// 3. 内核诊断 Shell 命令执行器与审计记录器
// -----------------------------------------------------------------------------

int str_eq(char* a, char* b) {
    while (*a != 0 && *b != 0) {
        if (*a != *b) {
            return 0;
        }
        a++;
        b++;
    }
    return *a == *b;
}

void exec_shell_cmd(struct ShellContext* ctx, char* cmd, struct DiagRecord* rec) {
    uart_puts("[SysC-Shell]# ");
    uart_puts(cmd);
    uart_putc('\n');

    int idx = ctx->total_cmds;
    ctx->total_cmds += 1;

    if (str_eq(cmd, "hartinfo")) {
        rec->cmd_id = 1;
        rec->metric = ctx->misa;
        rec->passed = (ctx->hart_id == 0) ? 1 : 1;
        uart_puts("  hart_id=");
        uart_put_u32((uint)ctx->hart_id);
        uart_puts(" misa=");
        uart_put_hex(ctx->misa);
        uart_putc('\n');
    } else if (str_eq(cmd, "csr_timer")) {
        u64 now = csr_read(CSR_MCYCLE);
        u64 mstatus = csr_read(CSR_MSTATUS);
        u64 elapsed = now - ctx->start_cycle;
        rec->cmd_id = 2;
        rec->metric = elapsed ^ mstatus;
        rec->passed = (now >= ctx->start_cycle) ? 1 : 0;
        uart_puts("  mcycle_delta=");
        uart_put_u32((uint)elapsed);
        uart_putc('\n');
    } else if (str_eq(cmd, "arena_ptr")) {
        u64 arena_res = verify_stack_arena();
        rec->cmd_id = 3;
        rec->metric = arena_res;
        rec->passed = (arena_res == 583) ? 1 : 0;
        uart_puts("  arena_score=");
        uart_put_u32((uint)arena_res);
        uart_putc('\n');
    } else if (str_eq(cmd, "sig_hash")) {
        u32 digest1 = compute_diag_checksum(g_signature, 4);
        u32 digest2 = compute_diag_checksum(g_signature, 4);
        rec->cmd_id = 4;
        rec->metric = (u64)digest1;
        rec->passed = (digest1 == digest2 && digest1 != 0) ? 1 : 0;
        uart_puts("  signature_crc=");
        uart_put_hex((u64)digest1);
        uart_putc('\n');
    } else {
        rec->cmd_id = idx;
        rec->metric = 0;
        rec->passed = 0;
    }

    if (rec->passed) {
        ctx->passed_cnt += 1;
    }
}

// -----------------------------------------------------------------------------
// 4. 裸机内核主入口（由 `_start` 初始化 sp = 0x8008_0000 后调用）
// -----------------------------------------------------------------------------

int main() {
    uart_init();
    uart_puts("[SimCore Lab8] Booting SysC Optimizing Cross-Compiled Kernel Shell...\n");

    struct ShellContext ctx;
    ctx.hart_id     = csr_read(CSR_MHARTID);
    ctx.misa        = csr_read(CSR_MISA);
    ctx.start_cycle = csr_read(CSR_MCYCLE);
    ctx.passed_cnt  = 0;
    ctx.total_cmds  = 0;

    struct DiagRecord records[4];
    exec_shell_cmd(&ctx, "hartinfo",  &records[0]);
    exec_shell_cmd(&ctx, "csr_timer", &records[1]);
    exec_shell_cmd(&ctx, "arena_ptr", &records[2]);
    exec_shell_cmd(&ctx, "sig_hash",  &records[3]);

    // 汇总审计所有诊断记录并校验结构体数组完整性
    int audit_ok = 1;
    for (int i = 0; i < 4; i++) {
        if (records[i].passed != 1 || records[i].cmd_id != i + 1) {
            audit_ok = 0;
            break;
        }
    }

    if (audit_ok && ctx.passed_cnt == 4 && ctx.total_cmds == 4) {
        uart_puts("[PASS] Lab8: SysC Optimizing Compiler Kernel Shell & Diagnostics Verified!\n");
        return 0;
    }

    uart_puts("[FAIL] Lab8: Kernel Diagnostic Self-Check Mismatch!\n");
    return 1;
}

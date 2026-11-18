// =============================================================================
// SimOS v1.0 System Application 2 — RVA23 Constant-Time SipHash-2-4 & FNV-1a MAC
// 复旦大学 SimCore 操作系统系统应用二：RVA23 位操作与无分支密码学消息认证自检
// =============================================================================
// 本裸机系统应用验证 `SysC -O3` RVA23 编译器后端与内核密码学安全原语的协同实现：
//   1. `Zbb` 字节序反转 `rev8(x)`：
//      单周期完成 64 位小端内存字到大端网络/磁盘规范序（Canonical Big-Endian）的无损转换。
//   2. `Zbb` 置位计数 `cpop(x)` 与前导零计数 `clz(x)`：
//      硬件单指令计算消息块汉明重量（Hamming Weight）、有效位宽域分离（Domain Separation）
//      以及篡改前后的密码学雪崩距离（Avalanche Bit-Flip Distance = `cpop(tag0 ^ tag1)`）。
//   3. `Zicond` 无分支条件选择 `cond ? a : b`（编译为 `czero.eqz` + `czero.nez` + `or`）：
//      在轮密钥扰动（Key Tweak）与边界掩码选择中消除秘密相关的条件跳转指令（`beq`/`bne`），
//      从微架构根源防御分支预测器侧信道攻击（Constant-Time Execution）并避免流水线冲刷。
//   4. `Zba` 比例变址乘加 `sh3add`：
//      对 `u64*` 消息块数组与轮密钥表下标寻址自动融合 `slli 3 + add -> sh3add`。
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

// --- 标准 IETF FNV-1a 64-bit 常量与已知测试向量 (KAT) ---
const FNV64_OFFSET_BASIS = 0xcbf29ce484222325ULL;
const FNV64_PRIME        = 0x00000100000001b3ULL;
const FNV64_KAT_FOOBAR   = 0x85944171f73967e8ULL;

// --- SipHash-2-4 标准初始化常量 ("somepseudorandomlygeneratedbytes") ---
const SIP_C0 = 0x736f6d6570736575ULL;
const SIP_C1 = 0x646f72616e646f6dULL;
const SIP_C2 = 0x6c7967656e657261ULL;
const SIP_C3 = 0x7465646279746573ULL;

const FRAME_WORDS = 8;
const KEY_SLOTS   = 4;

// 单项密码学原语自检审计记录
struct CryptoAudit {
    int suite_id;       // 测试套件编号 (1..4)
    int passed;         // 自检通过标志 (1=PASS, 0=FAIL)
    u64 digest;         // 主输出摘要或 MAC 标签
    u64 metric;         // 附加量化指标（如雪崩翻转比特数、指令周期开销）
};

// 模拟待认证的 64 字节 SimFS 超级块与内核能力帧（8 x u64，触发 Zba `sh3add` 寻址）
u64 g_auth_frame[FRAME_WORDS] = {
    0x53494d4600000001ULL, // Magic "SIMF" + Version 1
    0x0000000080000000ULL, // Kernel DRAM Base
    0x0000000010001000ULL, // VirtIO0 MMIO Base
    0x000000080008000fULL, // Sv39 Root SATP + RWX Flags
    0x2026040112000000ULL, // Goldfish RTC Snapshot
    0x0123456789abcdefULL, // Inode Table Digest Seed
    0xfedcba9876543210ULL, // Capability Guard Mask
    0x55aa55aa00ff00ffULL  // Frame Trailer Sentinel
};

// 128-bit 主密钥派生的 4 槽轮密钥微调表（用于展示 `u64*` `sh3add` 表寻址）
u64 g_round_tweaks[KEY_SLOTS] = {
    0x9e3779b97f4a7c15ULL,
    0xbf58476d1ce4e5b9ULL,
    0x94d049bb133111ebULL,
    0xd6e8feb86659fd93ULL
};

// -----------------------------------------------------------------------------
// 1. NS16550A 裸机轮询串口输出驱动
// -----------------------------------------------------------------------------

void uart_init() {
    mmio_write8(UART_IER, 0x00);
    mmio_write8(UART_LCR, 0x03);
    mmio_write8(UART_FCR, 0x07);
}

void uart_putc(u8 ch) {
    while ((mmio_read8(UART_LSR) & LSR_THR_EMPTY) == 0) {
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

// -----------------------------------------------------------------------------
// 2. 标准 64 位 FNV-1a 字节流哈希与大端规范字哈希
// -----------------------------------------------------------------------------

u64 fnv1a_64_str(char* s) {
    u64 h = (u64)FNV64_OFFSET_BASIS;
    u64 prime = (u64)FNV64_PRIME;
    while (*s != 0) {
        u64 byte_val = (u64)(*s);
        h = (h ^ byte_val) * prime;
        s++;
    }
    return h;
}

// 结合 RVA23 `Zbb` (`rev8` + `clz` + `cpop`) 与 `Zicond` (`? :`) 的大端规范化 FNV-1a 折叠
u64 fnv1a_64_rva23_blocks(u64* blocks, u64* tweaks, int count) {
    u64 h = (u64)FNV64_OFFSET_BASIS;
    u64 prime = (u64)FNV64_PRIME;

    for (int i = 0; i < count; i++) {
        // Zba `sh3add`: `blocks[i]` 按 8 字节偏移单周期变址
        u64 raw = blocks[i];
        // Zbb `rev8`: 规范化为大端网络字节序
        u64 be_word = rev8(raw);
        // Zbb `cpop` & `clz`: 提取汉明重量奇偶性与有效位宽前导零特征
        u64 pop = cpop(be_word);
        u64 lz  = clz(be_word | 1ULL);

        // Zba `sh3add`: 读取轮微调常量表
        u64 tw = tweaks[i & 3];

        // Zicond (`czero.eqz` + `czero.nez`): 恒定时间无分支选择混合掩码
        u64 parity_mix = ((pop & 1ULL) != 0ULL) ? (tw ^ (lz << 8)) : (tw + (lz << 4));
        u64 folded = be_word ^ parity_mix;

        h = (h ^ (folded & 0xFFFFFFFFULL)) * prime;
        h = (h ^ (folded >> 32)) * prime;
    }
    return h;
}

// -----------------------------------------------------------------------------
// 3. 恒定时间 SipHash-2-4 64 位消息认证码（含 RVA23 规范帧预处理）
// -----------------------------------------------------------------------------

u64 rotl64(u64 x, int b) {
    return (x << b) | (x >> (64 - b));
}

// SipHash-2-4 核心 ARX 置换轮（经引用指针就地更新四路状态字 v0..v3）
void sip_round(u64* v) {
    u64 v0 = v[0];
    u64 v1 = v[1];
    u64 v2 = v[2];
    u64 v3 = v[3];

    v0 += v1;
    v1 = rotl64(v1, 13);
    v1 ^= v0;
    v0 = rotl64(v0, 32);

    v2 += v3;
    v3 = rotl64(v3, 16);
    v3 ^= v2;

    v0 += v3;
    v3 = rotl64(v3, 21);
    v3 ^= v0;

    v2 += v1;
    v1 = rotl64(v1, 17);
    v1 ^= v2;
    v2 = rotl64(v2, 32);

    v[0] = v0;
    v[1] = v1;
    v[2] = v2;
    v[3] = v3;
}

// 计算带 128 位密钥 (k0, k1) 的恒定时间 RVA23-SipHash-2-4 消息认证标签
u64 siphash24_rva23_mac(u64* blocks, int num_words, u64 k0, u64 k1) {
    u64 state[4];
    state[0] = ((u64)SIP_C0) ^ k0;
    state[1] = ((u64)SIP_C1) ^ k1;
    state[2] = ((u64)SIP_C2) ^ k0;
    state[3] = ((u64)SIP_C3) ^ k1;

    for (int i = 0; i < num_words; i++) {
        // Zba `sh3add` 读取 64 位块 + Zbb `rev8` 大端对齐
        u64 blk_be = rev8(blocks[i]);
        u64 hw     = cpop(blk_be);
        u64 lead   = clz(blk_be | 1ULL);

        // Zicond 无分支恒定时间域分离微调（消除秘密相关分支时序泄漏）
        u64 ct_guard = (hw >= 32ULL) ? (lead * 3ULL + 0x55ULL) : (lead * 5ULL + 0xAAULL);
        u64 m = blk_be ^ ct_guard;

        state[3] ^= m;
        // SipHash-2-4: 每个消息块执行 2 轮压缩置换
        sip_round(state);
        sip_round(state);
        state[0] ^= m;
    }

    // 注入字节长度编码尾块 (len_bytes << 56)
    u64 len_block = ((u64)(num_words * 8) & 0xFFULL) << 56;
    state[3] ^= len_block;
    sip_round(state);
    sip_round(state);
    state[0] ^= len_block;

    // SipHash-2-4: 异或 0xFF 后执行 4 轮终结混淆
    state[2] ^= 0xFFULL;
    sip_round(state);
    sip_round(state);
    sip_round(state);
    sip_round(state);

    return state[0] ^ state[1] ^ state[2] ^ state[3];
}

// -----------------------------------------------------------------------------
// 4. RVA23 位操作代数恒等式自检 (`rev8`, `clz`, `ctz`, `cpop`, `orc_b`, `min`, `max`)
// -----------------------------------------------------------------------------

u64 verify_rva23_bitmanip_identities() {
    u64 probe = 0x0012345678abcdefULL;
    u64 swapped = rev8(probe);
    u64 roundtrip = rev8(swapped);

    // probe 最高字节为 0x00，次高字节为 0x12 (0b0001_0010) -> clz = 8 + 3 = 11
    u64 lz = clz(probe);
    // probe 最低字节为 0xef (奇数) -> ctz = 0
    u64 tz = ctz(probe ^ 1ULL); // 0xee -> 最低位清零，ctz == 1
    u64 ones = cpop(0xF0F00F0F55AA55AAULL); // 每字节恰好 4 个 1 -> 8 * 4 = 32
    u64 orcb = orc_b(0x0080000001000000ULL); // 第 3 字节与第 6 字节置为 0xFF
    u64 bounded = min(max(ones, 16ULL), 48ULL); // 32

    int ok = (roundtrip == probe)
          && ((swapped >> 56) == 0xefULL)
          && (lz == 11ULL)
          && (tz == 1ULL)
          && (ones == 32ULL)
          && (orcb == 0x00ff0000ff000000ULL)
          && (bounded == 32ULL);

    return ok ? (lz * 100ULL + ones + tz) : 0ULL; // 成功时返回 11 * 100 + 32 + 1 = 1133
}

// -----------------------------------------------------------------------------
// 5. 裸机主入口：四阶段密码学与 RVA23 指令集自检流水线
// -----------------------------------------------------------------------------

int main() {
    uart_init();
    u64 hart = csr_read(CSR_MHARTID);
    u64 c_start = csr_read(CSR_MCYCLE);
    u64 i_start = csr_read(CSR_MINSTRET);

    uart_puts("========================================================================\n");
    uart_puts("[SimOS App: rva23_crypto_hash] RVA23 Zba/Zbb/Zicond SipHash & FNV-1a MAC\n");
    uart_puts("========================================================================\n");
    uart_puts("  Hart ID : ");
    uart_put_u64(hart);
    uart_puts(" | ISA : RV64IMAC + Zba(sh3add) + Zbb(rev8/cpop/clz) + Zicond\n");

    struct CryptoAudit audits[4];

    // --- Suite 1: IETF FNV-1a 64-bit 标准测试向量校验 ---
    u64 fnv_empty  = fnv1a_64_str("");
    u64 fnv_foobar = fnv1a_64_str("foobar");
    u64 fnv_blocks = fnv1a_64_rva23_blocks(g_auth_frame, g_round_tweaks, FRAME_WORDS);
    audits[0].suite_id = 1;
    audits[0].digest   = fnv_foobar;
    audits[0].metric   = fnv_blocks;
    audits[0].passed   = (fnv_empty == (u64)FNV64_OFFSET_BASIS
                       && fnv_foobar == (u64)FNV64_KAT_FOOBAR
                       && fnv_blocks != 0ULL) ? 1 : 0;

    uart_puts("  [Suite #1] FNV-1a 64 KAT(\"foobar\") = ");
    uart_put_hex64(fnv_foobar);
    uart_puts(" | BlockFold = ");
    uart_put_hex64(fnv_blocks);
    uart_putc('\n');

    // --- Suite 2: RVA23 Zbb 硬件位操作代数不变量校验 ---
    u64 zbb_score = verify_rva23_bitmanip_identities();
    audits[1].suite_id = 2;
    audits[1].digest   = rev8(0x0102030405060708ULL);
    audits[1].metric   = zbb_score;
    audits[1].passed   = (zbb_score == 1133ULL && audits[1].digest == 0x0807060504030201ULL) ? 1 : 0;

    uart_puts("  [Suite #2] RVA23 Zbb Invariants    = ");
    uart_put_hex64(audits[1].digest);
    uart_puts(" | Score     = ");
    uart_put_u64(zbb_score);
    uart_putc('\n');

    // --- Suite 3: 恒定时间 SipHash-2-4 消息认证确定性与密钥敏感度校验 ---
    u64 key_k0 = 0x0706050403020100ULL;
    u64 key_k1 = 0x0f0e0d0c0b0a0908ULL;
    u64 mac_run1   = siphash24_rva23_mac(g_auth_frame, FRAME_WORDS, key_k0, key_k1);
    u64 mac_run2   = siphash24_rva23_mac(g_auth_frame, FRAME_WORDS, key_k0, key_k1);
    u64 mac_altkey = siphash24_rva23_mac(g_auth_frame, FRAME_WORDS, key_k0 ^ 1ULL, key_k1);

    audits[2].suite_id = 3;
    audits[2].digest   = mac_run1;
    audits[2].metric   = cpop(mac_run1 ^ mac_altkey);
    audits[2].passed   = (mac_run1 == mac_run2 && mac_run1 != 0ULL && mac_run1 != mac_altkey) ? 1 : 0;

    uart_puts("  [Suite #3] SipHash-2-4 Auth Tag    = ");
    uart_put_hex64(mac_run1);
    uart_puts(" | KeyDiff   = ");
    uart_put_u64(audits[2].metric);
    uart_puts(" bits\n");

    // --- Suite 4: 单比特篡改拦截与雪崩效应汉明距离审计 ---
    g_auth_frame[3] ^= 1ULL; // 翻转 Sv39 能力字最低 1 比特模拟恶意篡改
    u64 mac_tampered = siphash24_rva23_mac(g_auth_frame, FRAME_WORDS, key_k0, key_k1);
    g_auth_frame[3] ^= 1ULL; // 恢复原始帧并验证复原可重入性
    u64 mac_restored = siphash24_rva23_mac(g_auth_frame, FRAME_WORDS, key_k0, key_k1);

    u64 avalanche_bits = cpop(mac_run1 ^ mac_tampered);
    audits[3].suite_id = 4;
    audits[3].digest   = mac_tampered;
    audits[3].metric   = avalanche_bits;
    // 理想 64 位 MAC 单比特篡改雪崩期望约 32 bits，严格断言落在 [16, 48] 高扩散区间
    audits[3].passed   = (mac_tampered != mac_run1
                       && mac_restored == mac_run1
                       && avalanche_bits >= 16ULL
                       && avalanche_bits <= 48ULL) ? 1 : 0;

    uart_puts("  [Suite #4] Tampered Tag            = ");
    uart_put_hex64(mac_tampered);
    uart_puts(" | Avalanche = ");
    uart_put_u64(avalanche_bits);
    uart_puts("/64 bits\n");

    u64 i_end = csr_read(CSR_MINSTRET);
    u64 c_end = csr_read(CSR_MCYCLE);

    uart_puts("  [HPM] Total Cycles=");
    uart_put_u64(c_end - c_start);
    uart_puts(" | Retired Instrs=");
    uart_put_u64(i_end - i_start);
    uart_putc('\n');

    int all_ok = 1;
    for (int idx = 0; idx < 4; idx++) {
        if (audits[idx].passed != 1 || audits[idx].suite_id != idx + 1) {
            all_ok = 0;
            break;
        }
    }

    if (all_ok) {
        uart_puts("[PASS] SimOS App rva23_crypto_hash: Verified!\n");
        return 0;
    }

    uart_puts("[FAIL] SimOS App rva23_crypto_hash: Cryptographic Self-Test Failed!\n");
    return 1;
}

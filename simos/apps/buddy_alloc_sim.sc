// =============================================================================
// SimOS v1.0 System Application 3 — Physical Page Bitmap & Buddy Frame Allocator
// 复旦大学 SimCore 操作系统系统应用三：64 页物理内存伙伴系统（Buddy + Bitmap + CoW 元数据审计）
// =============================================================================
// 本裸机系统应用在真实物理 DRAM 竞技场 (0x8010_0000 .. 0x8014_0000, 共 64 x 4KiB = 256KiB)
// 上实现面向教学实验的物理内存管理器（Physical Memory Manager, PMM），包含三项核心机制：
//   1. 64 位硬件位图加速（64-Bit Allocation Bitmap + RVA23 `cpop`/`ctz`/`clz`）：
//      单字 `u64 alloc_bitmap` 精确映射 64 个物理页帧（PFN 0..63），通过单周期 `cpop` 审计已用页数，
//      通过 `ctz(~bitmap)` 单指令定位最低空闲物理帧。
//   2. 多阶异或伙伴分裂与合并（Order 0..6 XOR Buddy System）：
//      维护 Order 0 (4KiB) 至 Order 6 (256KiB) 共 7 条双向空闲链表；分配时按需向下对半分裂，
//      释放时利用伙伴地址代数性质 `buddy_pfn = pfn ^ (1 << order)` 自底向上递归合并外部碎片。
//   3. 页帧结构化元数据与写时复制引用计数（`struct FrameMeta` & CoW Refcount）：
//      每个物理帧维护状态机、阶数、双向链表索引、子系统归属标签及 `refcount`，并在真实物理页首地址
//      写入/校验/擦除 64 位金丝雀签名（Canary Word），逐项核验越界、泄漏与未合并伙伴块边界。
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

// --- 物理页帧池几何参数（64 帧 x 4096B = 256KiB，驻留 0x8010_0000 真实 DRAM） ---
const PHYS_ARENA_BASE = 0x80100000ULL;
const PAGE_SHIFT      = 12;
const PAGE_SIZE       = 4096ULL;
const NUM_FRAMES      = 64;
const MAX_ORDER       = 6;
const NUM_ORDERS      = 7;

// --- 物理页帧描述符状态机编码 ---
const FRAME_FREE_TAIL  = 0; // 隶属于高阶空闲块的非首尾随帧
const FRAME_FREE_HEAD  = 1; // 挂入 Order k 空闲双向链表的伙伴块首帧
const FRAME_ALLOC_HEAD = 2; // 已分配块的领头页帧（记录分配阶数与引用计数）
const FRAME_ALLOC_TAIL = 3; // 已分配复合页（Compound Page）的尾随页帧

// --- 内核子系统内存归属审计标签 (Owner Tags) ---
const TAG_SV39_PGTBL   = 0x5356_3339_5054_424cULL; // "SV39PTBL"
const TAG_KSTACK       = 0x4b52_4e4c_5354_434bULL; // "KRNLSTCK"
const TAG_VIRTIO_DMA   = 0x5652_5449_4f44_4d41ULL; // "VRTIODMA"
const TAG_PGCACHE      = 0x5041_4745_4341_4348ULL; // "PAGECACH"
const TAG_USER_COW     = 0x5553_4552_5f43_4f57ULL; // "USER_COW"
const TAG_HUGE_ARENA   = 0x4855_4745_5041_4745ULL; // "HUGEPAGE"

// 单个 4KiB 物理页帧的结构化元数据描述符（类比 Linux `struct page` / rCore `FrameTracker`）
struct FrameMeta {
    u32 pfn;            // 物理页帧编号 (0..63)
    u8  state;          // 状态: FREE_TAIL / FREE_HEAD / ALLOC_HEAD / ALLOC_TAIL
    u8  order;          // 块阶数 (0..6，仅对 HEAD 帧有效)
    u16 refcount;       // 映射引用计数 (0=空闲, 1=独占, >=2=CoW 写时复制共享)
    i32 prev_free;      // 同阶空闲链表前驱 PFN (-1 表示链表头)
    i32 next_free;      // 同阶空闲链表后继 PFN (-1 表示链表尾)
    u64 owner_tag;      // 申请方内核子系统 64 位标识签名
};

// 物理内存域（Zone）伙伴分配器全局控制块
struct BuddyZone {
    u64 arena_base;             // 托管物理内存池基地址 (0x8010_0000)
    u64 alloc_bitmap;           // 64 位分配位图 (bit i == 1 <=> PFN i 已分配)
    i32 free_head[NUM_ORDERS];  // Order 0..6 空闲伙伴链表头节点 PFN
    u32 free_count[NUM_ORDERS]; // Order 0..6 当前空闲伙伴块计数
    u64 alloc_calls;            // 累计成功分配次数
    u64 free_calls;             // 累计实际释放回收次数
    u64 split_count;            // 高阶块向下对半分裂总次数
    u64 merge_count;            // 空闲伙伴块异或合并总次数
};

// 驻留内核 `.bss` 段的 64 帧元数据表与分配器控制实例
struct FrameMeta g_frames[NUM_FRAMES];
struct BuddyZone g_zone;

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

void uart_put_i32(int val) {
    if (val < 0) {
        uart_putc('-');
        uart_put_u64((u64)(0 - val));
    } else {
        uart_put_u64((u64)val);
    }
}

// -----------------------------------------------------------------------------
// 2. 位掩码、真实物理页金丝雀读写与双向空闲链表原语
// -----------------------------------------------------------------------------

// 生成覆盖 `[pfn, pfn + (1 << order))` 的 64 位位图掩码（安全处理 Order 6 全 64 位情形）
u64 block_bitmap_mask(int pfn, int order) {
    if (order >= MAX_ORDER) {
        return ~0ULL;
    }
    int span = 1 << order;
    u64 low_ones = (1ULL << span) - 1ULL;
    return low_ones << pfn;
}

// 计算指定 PFN 对应的真实 4KiB 物理页起始指针并生成唯一金丝雀校验字
u64* frame_phys_ptr(struct BuddyZone* z, int pfn) {
    u64 addr = z->arena_base + ((u64)pfn << PAGE_SHIFT);
    return (u64*)addr;
}

u64 expected_canary(u64 tag, int pfn) {
    return tag ^ (0xCAfe202600000000ULL + ((u64)pfn * 0x9e3779b9ULL));
}

// 将空闲伙伴块 `pfn` 插入 `order` 阶双向空闲链表头部
void free_list_push(struct BuddyZone* z, int order, int pfn) {
    int old_head = z->free_head[order];
    g_frames[pfn].state     = (u8)FRAME_FREE_HEAD;
    g_frames[pfn].order     = (u8)order;
    g_frames[pfn].refcount  = 0;
    g_frames[pfn].owner_tag = 0ULL;
    g_frames[pfn].prev_free = -1;
    g_frames[pfn].next_free = old_head;

    if (old_head >= 0) {
        g_frames[old_head].prev_free = pfn;
    }
    z->free_head[order] = pfn;
    z->free_count[order] += 1;
}

// 从 `order` 阶双向空闲链表中精确摘除指定块 `pfn`
void free_list_remove(struct BuddyZone* z, int order, int pfn) {
    int prev = g_frames[pfn].prev_free;
    int next = g_frames[pfn].next_free;

    if (prev >= 0) {
        g_frames[prev].next_free = next;
    } else {
        z->free_head[order] = next;
    }

    if (next >= 0) {
        g_frames[next].prev_free = prev;
    }

    g_frames[pfn].prev_free = -1;
    g_frames[pfn].next_free = -1;
    g_frames[pfn].state     = (u8)FRAME_FREE_TAIL;
    g_frames[pfn].order     = 0;
    z->free_count[order] -= 1;
}

// -----------------------------------------------------------------------------
// 3. 伙伴系统初始化、分配（含级联分裂）、CoW 共享与释放（含递归异或合并）
// -----------------------------------------------------------------------------

void buddy_init(struct BuddyZone* z, u64 base_addr) {
    z->arena_base  = base_addr;
    z->alloc_bitmap = 0ULL;
    z->alloc_calls = 0ULL;
    z->free_calls  = 0ULL;
    z->split_count = 0ULL;
    z->merge_count = 0ULL;

    for (int ord = 0; ord < NUM_ORDERS; ord++) {
        z->free_head[ord]  = -1;
        z->free_count[ord] = 0;
    }

    for (int i = 0; i < NUM_FRAMES; i++) {
        g_frames[i].pfn       = (u32)i;
        g_frames[i].state     = (u8)FRAME_FREE_TAIL;
        g_frames[i].order     = 0;
        g_frames[i].refcount  = 0;
        g_frames[i].prev_free = -1;
        g_frames[i].next_free = -1;
        g_frames[i].owner_tag = 0ULL;

        // 清零每个物理页帧首部金丝雀槽
        u64* p = frame_phys_ptr(z, i);
        *p = 0ULL;
    }

    // 初始状态：全部 64 个物理帧构成单个完整的 Order-6 (256KiB) 伙伴块
    free_list_push(z, MAX_ORDER, 0);
}

// 分配 `2^req_order` 个连续物理页帧，成功返回起始 PFN (0..63)，内存不足返回 -1
int buddy_alloc(struct BuddyZone* z, int req_order, u64 owner_tag) {
    if (req_order < 0 || req_order > MAX_ORDER) {
        return -1;
    }

    // 向上扫描最小可用阶数 cur >= req_order
    int found_order = -1;
    for (int ord = req_order; ord <= MAX_ORDER; ord++) {
        if (z->free_head[ord] >= 0) {
            found_order = ord;
            break;
        }
    }
    if (found_order < 0) {
        return -1; // OOM: 当前不存在满足连续对齐要求的空闲伙伴块
    }

    int pfn = z->free_head[found_order];
    free_list_remove(z, found_order, pfn);

    // 自顶向下级联对半分裂：将右半伙伴挂回低一阶空闲链表，保留左半继续切分
    int cur = found_order;
    while (cur > req_order) {
        cur -= 1;
        int right_half = pfn + (1 << cur);
        free_list_push(z, cur, right_half);
        z->split_count += 1ULL;
    }

    // 更新 64 位分配位图与块内所有页帧元数据，并向真实 DRAM 写入防篡改金丝雀字
    u64 mask = block_bitmap_mask(pfn, req_order);
    z->alloc_bitmap |= mask;

    int span = 1 << req_order;
    for (int offset = 0; offset < span; offset++) {
        int cur_pfn = pfn + offset;
        g_frames[cur_pfn].state     = (offset == 0) ? (u8)FRAME_ALLOC_HEAD : (u8)FRAME_ALLOC_TAIL;
        g_frames[cur_pfn].order     = (offset == 0) ? (u8)req_order : (u8)0;
        g_frames[cur_pfn].refcount  = 1;
        g_frames[cur_pfn].owner_tag = owner_tag;

        u64* page_ptr = frame_phys_ptr(z, cur_pfn);
        *page_ptr = expected_canary(owner_tag, cur_pfn);
    }

    z->alloc_calls += 1ULL;
    return pfn;
}

// 模拟 Sv39 fork() 写时复制页帧共享：对已分配复合块全体页帧原子递增引用计数
int buddy_share_cow(int head_pfn) {
    if (head_pfn < 0 || head_pfn >= NUM_FRAMES) {
        return -1;
    }
    if (g_frames[head_pfn].state != (u8)FRAME_ALLOC_HEAD) {
        return -1;
    }
    int span = 1 << (int)g_frames[head_pfn].order;
    for (int i = 0; i < span; i++) {
        g_frames[head_pfn + i].refcount += 1;
    }
    return (int)g_frames[head_pfn].refcount;
}

// 释放起始于 `head_pfn` 的物理块：
//   - 若 `refcount > 1`（CoW 共享态），仅递减引用计数并返回 0（物理帧继续存活）；
//   - 若 `refcount == 1`，擦除物理页金丝雀、清除位图并执行异或伙伴递归合并，返回 1。
int buddy_free(struct BuddyZone* z, int head_pfn) {
    if (head_pfn < 0 || head_pfn >= NUM_FRAMES) {
        return -1;
    }
    if (g_frames[head_pfn].state != (u8)FRAME_ALLOC_HEAD || g_frames[head_pfn].refcount == 0) {
        return -1;
    }

    int ord  = (int)g_frames[head_pfn].order;
    int span = 1 << ord;

    if (g_frames[head_pfn].refcount > 1) {
        for (int i = 0; i < span; i++) {
            g_frames[head_pfn + i].refcount -= 1;
        }
        return 0;
    }

    // 真正回收物理页：擦除 DRAM 金丝雀字并清理位图与元数据
    u64 mask = block_bitmap_mask(head_pfn, ord);
    z->alloc_bitmap &= ~mask;

    for (int i = 0; i < span; i++) {
        int f = head_pfn + i;
        u64* page_ptr = frame_phys_ptr(z, f);
        *page_ptr = 0ULL;
        g_frames[f].state     = (u8)FRAME_FREE_TAIL;
        g_frames[f].order     = 0;
        g_frames[f].refcount  = 0;
        g_frames[f].owner_tag = 0ULL;
    }

    // 自底向上迭代异或合并：`buddy = cur_pfn ^ (1 << cur)`
    int cur_pfn = head_pfn;
    int cur_ord = ord;
    while (cur_ord < MAX_ORDER) {
        int buddy = cur_pfn ^ (1 << cur_ord);
        u64 buddy_mask = block_bitmap_mask(buddy, cur_ord);
        int buddy_is_free_match = (g_frames[buddy].state == (u8)FRAME_FREE_HEAD)
                               && ((int)g_frames[buddy].order == cur_ord)
                               && ((z->alloc_bitmap & buddy_mask) == 0ULL);
        if (!buddy_is_free_match) {
            break;
        }

        free_list_remove(z, cur_ord, buddy);
        // RVA23 Zbb `min`: 合并后的高一阶父块起始 PFN 取两者较小值
        cur_pfn = min(cur_pfn, buddy);
        cur_ord += 1;
        z->merge_count += 1ULL;
    }

    free_list_push(z, cur_ord, cur_pfn);
    z->free_calls += 1ULL;
    return 1;
}

// -----------------------------------------------------------------------------
// 4. 五重强不变量审计器（Conservation + Bitmap + Alignment + No-Orphan + Canary）
// -----------------------------------------------------------------------------

int buddy_audit_invariants(struct BuddyZone* z) {
    // 1) RVA23 `cpop` 单指令统计位图中已分配总帧数
    u64 used_frames = cpop(z->alloc_bitmap);

    // 2) 遍历全部 7 条空闲链表，校验块对齐、双向指针一致性与无未合并伙伴对
    u64 free_frames_sum = 0ULL;
    for (int ord = 0; ord <= MAX_ORDER; ord++) {
        u32 walked = 0;
        int prev_expected = -1;
        int cur = z->free_head[ord];
        int align_mask = (1 << ord) - 1;

        while (cur >= 0) {
            if (cur >= NUM_FRAMES || (cur & align_mask) != 0) {
                return 0; // 非法越界或伙伴自然对齐违例
            }
            if (g_frames[cur].state != (u8)FRAME_FREE_HEAD || (int)g_frames[cur].order != ord) {
                return 0;
            }
            if (g_frames[cur].prev_free != prev_expected) {
                return 0; // 双向链表前驱指针失配
            }
            // 检查同阶伙伴是否也处于空闲态（若是则表明合并步骤遗漏）
            if (ord < MAX_ORDER) {
                int buddy = cur ^ (1 << ord);
                if (g_frames[buddy].state == (u8)FRAME_FREE_HEAD
                    && (int)g_frames[buddy].order == ord) {
                    return 0;
                }
            }
            walked += 1;
            if (walked > (u32)NUM_FRAMES) {
                return 0; // 防环死锁保护
            }
            prev_expected = cur;
            cur = g_frames[cur].next_free;
        }

        if (walked != z->free_count[ord]) {
            return 0;
        }
        free_frames_sum += (u64)walked * (1ULL << ord);
    }

    // 3) 物理页帧总数严格守恒：used + free == 64
    if (used_frames + free_frames_sum != (u64)NUM_FRAMES) {
        return 0;
    }

    // 4) 逐帧核验位图比特、结构体状态机与真实 DRAM 金丝雀内容
    for (int pfn = 0; pfn < NUM_FRAMES; pfn++) {
        int bit_set = (int)((z->alloc_bitmap >> pfn) & 1ULL);
        u8 st = g_frames[pfn].state;
        u64* page_ptr = frame_phys_ptr(z, pfn);

        if (bit_set == 1) {
            if (st != (u8)FRAME_ALLOC_HEAD && st != (u8)FRAME_ALLOC_TAIL) {
                return 0;
            }
            if (g_frames[pfn].refcount == 0) {
                return 0;
            }
            if (*page_ptr != expected_canary(g_frames[pfn].owner_tag, pfn)) {
                return 0; // 物理内存金丝雀校验失配
            }
        } else {
            if (st != (u8)FRAME_FREE_HEAD && st != (u8)FRAME_FREE_TAIL) {
                return 0;
            }
            if (g_frames[pfn].refcount != 0 || *page_ptr != 0ULL) {
                return 0; // 释放后残留引用计数或未擦除金丝雀
            }
        }
    }

    return 1;
}

void print_zone_snapshot(char* phase, struct BuddyZone* z) {
    u64 used = cpop(z->alloc_bitmap);
    u64 lowest_free = (z->alloc_bitmap == ~0ULL) ? 64ULL : ctz(~z->alloc_bitmap);

    uart_puts("  [");
    uart_puts(phase);
    uart_puts("] bitmap=");
    uart_put_hex64(z->alloc_bitmap);
    uart_puts(" used=");
    uart_put_u64(used);
    uart_puts("/64 next_free_pfn=");
    uart_put_u64(lowest_free);
    uart_puts(" orders=[");
    for (int ord = 0; ord <= MAX_ORDER; ord++) {
        if (ord > 0) {
            uart_putc(',');
        }
        uart_put_u64((u64)z->free_count[ord]);
    }
    uart_puts("]\n");
}

// -----------------------------------------------------------------------------
// 5. 裸机主入口：五阶段物理内存压力演练与闭环审计
// -----------------------------------------------------------------------------

int main() {
    uart_init();
    u64 hart = csr_read(CSR_MHARTID);
    u64 c0 = csr_read(CSR_MCYCLE);
    u64 i0 = csr_read(CSR_MINSTRET);

    uart_puts("========================================================================\n");
    uart_puts("[SimOS App: buddy_alloc_sim] 64-Frame Bitmap/Buddy PMM & CoW Auditor\n");
    uart_puts("========================================================================\n");
    uart_puts("  Hart ID : ");
    uart_put_u64(hart);
    uart_puts(" | Arena : 0x80100000..0x80140000 (64x4KiB = 256KiB, Orders 0..6)\n");

    buddy_init(&g_zone, (u64)PHYS_ARENA_BASE);
    int ok_init = buddy_audit_invariants(&g_zone);
    print_zone_snapshot("Phase 0: Init    ", &g_zone);

    // --- Phase 1: 多阶异构分配（触发 Order 6 -> 0 级联分裂与伙伴对齐放置） ---
    int pfn_pt   = buddy_alloc(&g_zone, 0, (u64)TAG_SV39_PGTBL); // 1 frame  -> PFN 0
    int pfn_kstk = buddy_alloc(&g_zone, 2, (u64)TAG_KSTACK);     // 4 frames -> PFN 4..7
    int pfn_dma  = buddy_alloc(&g_zone, 1, (u64)TAG_VIRTIO_DMA); // 2 frames -> PFN 2..3
    int pfn_pgc  = buddy_alloc(&g_zone, 3, (u64)TAG_PGCACHE);    // 8 frames -> PFN 8..15
    int pfn_cow  = buddy_alloc(&g_zone, 2, (u64)TAG_USER_COW);   // 4 frames -> PFN 16..19
    int ok_p1 = buddy_audit_invariants(&g_zone)
             && (pfn_pt == 0 && pfn_dma == 2 && pfn_kstk == 4 && pfn_pgc == 8 && pfn_cow == 16)
             && (cpop(g_zone.alloc_bitmap) == 19ULL);
    print_zone_snapshot("Phase 1: Subsys  ", &g_zone);

    // --- Phase 2: Sv39 写时复制 (CoW) 引用计数共享与延迟回收验证 ---
    int new_ref = buddy_share_cow(pfn_cow);          // refcount: 1 -> 2
    int free_while_shared = buddy_free(&g_zone, pfn_cow); // 应仅递减至 1 并返回 0，不释放物理页
    int ok_p2 = buddy_audit_invariants(&g_zone)
             && (new_ref == 2)
             && (free_while_shared == 0)
             && (cpop(g_zone.alloc_bitmap) == 19ULL);

    // --- Phase 3: 大页分配 (Order 5 = 32 帧) 与优雅 OOM 边界拦截 ---
    int pfn_huge = buddy_alloc(&g_zone, 5, (u64)TAG_HUGE_ARENA); // 32 frames -> PFN 32..63
    int pfn_oom  = buddy_alloc(&g_zone, 5, (u64)TAG_HUGE_ARENA); // 剩余仅 13 帧，预期返回 -1
    int ok_p3 = buddy_audit_invariants(&g_zone)
             && (pfn_huge == 32)
             && (pfn_oom == -1)
             && (cpop(g_zone.alloc_bitmap) == 51ULL);
    print_zone_snapshot("Phase 3: Peak51  ", &g_zone);

    // --- Phase 4: 乱序释放全部物理块，验证自底向上 XOR 伙伴递归合并回完整 Order-6 ---
    int f1 = buddy_free(&g_zone, pfn_dma);
    int f2 = buddy_free(&g_zone, pfn_kstk);
    int f3 = buddy_free(&g_zone, pfn_huge);
    int f4 = buddy_free(&g_zone, pfn_pt);
    int f5 = buddy_free(&g_zone, pfn_pgc);
    int f6 = buddy_free(&g_zone, pfn_cow); // CoW 最后一份引用归零，触发全局合并回 Order 6
    int ok_p4 = buddy_audit_invariants(&g_zone)
             && (f1 == 1 && f2 == 1 && f3 == 1 && f4 == 1 && f5 == 1 && f6 == 1)
             && (g_zone.alloc_bitmap == 0ULL)
             && (g_zone.free_count[MAX_ORDER] == 1)
             && (g_zone.free_head[MAX_ORDER] == 0)
             && (g_zone.split_count == g_zone.merge_count);
    print_zone_snapshot("Phase 4: Coalesce", &g_zone);

    // --- Phase 5: 全竞技场整块 Order-6 (64 帧 = 256KiB) 满载分配与终态归零 ---
    int pfn_full = buddy_alloc(&g_zone, MAX_ORDER, (u64)TAG_HUGE_ARENA);
    int ok_full  = buddy_audit_invariants(&g_zone)
                && (pfn_full == 0)
                && (g_zone.alloc_bitmap == ~0ULL);
    int f_full   = buddy_free(&g_zone, pfn_full);
    int ok_final = buddy_audit_invariants(&g_zone)
                && (f_full == 1)
                && (g_zone.alloc_bitmap == 0ULL)
                && (g_zone.free_count[MAX_ORDER] == 1);

    u64 i1 = csr_read(CSR_MINSTRET);
    u64 c1 = csr_read(CSR_MCYCLE);

    uart_puts("  [Audit] allocs=");
    uart_put_u64(g_zone.alloc_calls);
    uart_puts(" frees=");
    uart_put_u64(g_zone.free_calls);
    uart_puts(" splits=");
    uart_put_u64(g_zone.split_count);
    uart_puts(" merges=");
    uart_put_u64(g_zone.merge_count);
    uart_puts(" cycles=");
    uart_put_u64(c1 - c0);
    uart_puts(" instret=");
    uart_put_u64(i1 - i0);
    uart_putc('\n');

    if (ok_init && ok_p1 && ok_p2 && ok_p3 && ok_p4 && ok_full && ok_final) {
        uart_puts("[PASS] SimOS App buddy_alloc_sim: Verified!\n");
        return 0;
    }

    uart_puts("[FAIL] SimOS App buddy_alloc_sim: Buddy Invariant Audit Failed!\n");
    return 1;
}

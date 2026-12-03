//! `simcore-asm` — SimCore 双遍 RV64IMAC + RVA23 汇编器、ELF64 工具链与内置教学微内核实验库
//!
//! 本 Crate 为 **SimCore** 全系统教学模拟器提供完整的零外部依赖汇编与可执行文件基础设施：
//! 1. [`assembler`]：支持 RV64IMAC + Zba/Zbb/Zbs/Zicond + Zicsr/Zifencei/Sstc/Privileged 指令集、丰富伪指令（含任意 64 位 `li`、
//!    `la`、`call`、`tail`）、多节内存布局（`.text`/`.rodata`/`.data`/`.bss`）与 `%hi`/`%lo`/`%pcrel_hi`/`%pcrel_lo`
//!    重定位的双遍汇编器。
//! 2. [`elf`]：支持 `PT_LOAD` 程序头与 `.symtab`/`.strtab` 符号表生成的标准 RV64 ELF64 构建器 [`build_elf64`]
//!    以及兼容外部 GCC/Clang/Rust 产物的 ELF64 加载器 [`parse_elf64`]。
//! 3. [`labs`]：内嵌 `labs/lab1..lab7` 与 `labs/lab9..lab11` 十阶递进式操作系统与微架构汇编实验源码及评测规范 [`builtin_asm_labs`]。

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod assembler;
pub mod elf;
pub mod labs;

pub use assembler::{
    assemble, assemble_at, expand_li, AsmError, AssembledProgram, Assembler, DEFAULT_BASE_ADDR,
};
pub use elf::{
    build_elf64, parse_elf64, AsmSymbol, ElfError, LoadSegment, LoadedElf, EF_RISCV_RVC,
    ELFCLASS64, ELFDATA2LSB, ELF_MAGIC, EM_RISCV, ET_DYN, ET_EXEC, EV_CURRENT,
    MAX_FLAT_BINARY_BYTES, PF_R, PF_W, PF_X, PT_LOAD,
};
pub use labs::{builtin_asm_labs, find_builtin_lab, LabSpec};

#[cfg(test)]
mod tests {
    use super::*;
    use simcore_isa::{decode, disassemble, CSR_MSTATUS, CSR_SATP, Instr};

    fn decode_text_instrs(prog: &AssembledProgram) -> Vec<Instr> {
        let bytes = prog.text_bytes();
        let mut out = Vec::new();
        let mut off = 0usize;
        while off < bytes.len() {
            let dec = decode(&bytes[off..]).expect("valid instruction in .text");
            out.push(dec.op);
            off += dec.len as usize;
        }
        out
    }

    fn eval_li_seq(seq: &[Instr], target_rd: u8) -> u64 {
        let mut regs = [0u64; 32];
        for op in seq {
            match *op {
                Instr::Lui { rd, imm } => {
                    if rd != 0 {
                        regs[rd as usize] = imm as u64;
                    }
                }
                Instr::Addi { rd, rs1, imm } => {
                    if rd != 0 {
                        regs[rd as usize] = regs[rs1 as usize].wrapping_add(imm as u64);
                    }
                }
                Instr::Addiw { rd, rs1, imm } => {
                    if rd != 0 {
                        let sum32 = (regs[rs1 as usize] as u32).wrapping_add(imm as u32);
                        regs[rd as usize] = (sum32 as i32) as i64 as u64;
                    }
                }
                Instr::Slli { rd, rs1, shamt } => {
                    if rd != 0 {
                        regs[rd as usize] = regs[rs1 as usize] << shamt;
                    }
                }
                other => panic!("unexpected instruction in expand_li: {other:?}"),
            }
            regs[0] = 0;
        }
        regs[target_rd as usize]
    }

    #[test]
    fn test_lui_and_auipc_preshifted_convention() {
        let src = r#"
            .text
        _start:
            lui   a0, 0x10000
            lui   a1, 0x80000
            auipc a2, 0x00001
            auipc a3, -1
        "#;
        let prog = assemble(src).unwrap();
        let ops = decode_text_instrs(&prog);
        assert_eq!(
            ops,
            vec![
                Instr::Lui {
                    rd: 10,
                    imm: 0x1000_0000
                },
                Instr::Lui {
                    rd: 11,
                    imm: -0x8000_0000
                },
                Instr::Auipc {
                    rd: 12,
                    imm: 0x0000_1000
                },
                Instr::Auipc { rd: 13, imm: -4096 },
            ]
        );
    }

    #[test]
    fn test_rv64i_alu_and_word_ops() {
        let src = r#"
            .text
            addi  a0, zero, -2048
            slti  a1, a0, 2047
            sltiu a2, a0, 10
            xori  a3, a1, 0xff
            ori   a4, a2, 0x123
            andi  a5, a3, 0x0f0
            slli  a6, a0, 63
            srli  a7, a6, 31
            srai  t0, a6, 15
            addiw t1, a0, -1
            slliw t2, t1, 31
            srliw t3, t2, 16
            sraiw t4, t2, 8
            add   s0, a0, a1
            sub   s1, a0, a1
            sll   s2, a0, a2
            slt   s3, a0, a1
            sltu  s4, a0, a1
            xor   s5, a0, a1
            srl   s6, a0, a2
            sra   s7, a0, a2
            or    s8, a0, a1
            and   s9, a0, a1
            addw  s10, a0, a1
            subw  s11, a0, a1
            sllw  t5, a0, a2
            srlw  t6, a0, a2
            sraw  ra, a0, a2
        "#;
        let prog = assemble(src).unwrap();
        let ops = decode_text_instrs(&prog);
        assert_eq!(ops.len(), 28);
        assert_eq!(
            ops[0],
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: -2048
            }
        );
        assert_eq!(
            ops[6],
            Instr::Slli {
                rd: 16,
                rs1: 10,
                shamt: 63
            }
        );
        assert_eq!(
            ops[27],
            Instr::Sraw {
                rd: 1,
                rs1: 10,
                rs2: 12
            }
        );
    }

    #[test]
    fn test_rv64m_mul_div_rem_ops() {
        let src = r#"
            .text
            mul    a0, a1, a2
            mulh   a0, a1, a2
            mulhsu a0, a1, a2
            mulhu  a0, a1, a2
            div    a0, a1, a2
            divu   a0, a1, a2
            rem    a0, a1, a2
            remu   a0, a1, a2
            mulw   a0, a1, a2
            divw   a0, a1, a2
            divuw  a0, a1, a2
            remw   a0, a1, a2
            remuw  a0, a1, a2
        "#;
        let prog = assemble(src).unwrap();
        let ops = decode_text_instrs(&prog);
        assert_eq!(ops.len(), 13);
        assert_eq!(
            ops[0],
            Instr::Mul {
                rd: 10,
                rs1: 11,
                rs2: 12
            }
        );
        assert_eq!(
            ops[12],
            Instr::Remuw {
                rd: 10,
                rs1: 11,
                rs2: 12
            }
        );
    }

    #[test]
    fn test_rv64a_atomics_and_ordering_suffixes() {
        let src = r#"
            .text
            lr.w          t0, (a0)
            sc.w.rl       t1, t2, 0(a0)
            lr.d.aq       t0, (a1)
            sc.d.aqrl     t1, t2, (a1)
            amoswap.w.aq  t3, t4, (s0)
            amoadd.w      t3, t4, (s0)
            amoxor.w      t3, t4, (s0)
            amoand.w      t3, t4, (s0)
            amoor.w       t3, t4, (s0)
            amomin.w      t3, t4, (s0)
            amomax.w      t3, t4, (s0)
            amominu.w     t3, t4, (s0)
            amomaxu.w     t3, t4, (s0)
            amoswap.d.rl  t3, t4, (s1)
            amoadd.d.aqrl t3, t4, (s1)
            amoxor.d      t3, t4, (s1)
            amoand.d      t3, t4, (s1)
            amoor.d       t3, t4, (s1)
            amomin.d      t3, t4, (s1)
            amomax.d      t3, t4, (s1)
            amominu.d     t3, t4, (s1)
            amomaxu.d     t3, t4, (s1)
        "#;
        let prog = assemble(src).unwrap();
        let ops = decode_text_instrs(&prog);
        assert_eq!(ops.len(), 22);
        assert_eq!(
            ops[0],
            Instr::LrW {
                rd: 5,
                rs1: 10,
                aq: false,
                rl: false
            }
        );
        assert_eq!(
            ops[1],
            Instr::ScW {
                rd: 6,
                rs1: 10,
                rs2: 7,
                aq: false,
                rl: true
            }
        );
        assert_eq!(
            ops[3],
            Instr::ScD {
                rd: 6,
                rs1: 11,
                rs2: 7,
                aq: true,
                rl: true
            }
        );
        assert_eq!(
            ops[14],
            Instr::AmoaddD {
                rd: 28,
                rs1: 9,
                rs2: 29,
                aq: true,
                rl: true
            }
        );
    }

    #[test]
    fn test_zicsr_and_privileged_instructions() {
        let src = r#"
            .text
            csrrw  t0, mstatus, t1
            csrrs  t0, 0x300, t1
            csrrc  t0, satp, t1
            csrrwi t0, sstatus, 31
            csrrsi t0, sie, 2
            csrrci t0, sip, 2
            csrr   a0, satp
            csrw   mstatus, a1
            csrs   mie, a2
            csrc   mip, a3
            csrwi  sscratch, 0
            csrsi  sstatus, 2
            csrci  sstatus, 2
            rdcycle   a4
            rdtime    a5
            rdinstret a6
            fence
            fence rw, rw
            fence.i
            ecall
            ebreak
            mret
            sret
            wfi
            sfence.vma
            sfence.vma a0
            sfence.vma a0, a1
        "#;
        let prog = assemble(src).unwrap();
        let ops = decode_text_instrs(&prog);
        assert_eq!(ops.len(), 27);
        assert_eq!(
            ops[0],
            Instr::Csrrw {
                rd: 5,
                rs1: 6,
                csr: CSR_MSTATUS
            }
        );
        assert_eq!(
            ops[6],
            Instr::Csrrs {
                rd: 10,
                rs1: 0,
                csr: CSR_SATP
            }
        );
        assert_eq!(ops[21], Instr::Mret);
        assert_eq!(ops[22], Instr::Sret);
        assert_eq!(ops[23], Instr::Wfi);
        assert_eq!(ops[24], Instr::SfenceVma { rs1: 0, rs2: 0 });
        assert_eq!(
            ops[26],
            Instr::SfenceVma {
                rs1: 10,
                rs2: 11
            }
        );
    }

    #[test]
    fn test_rvc_compressed_16bit_mnemonics() {
        let src = r#"
            .text
        _start:
            c.nop
            c.addi     a0, 5
            c.addiw    a0, -3
            c.li       a1, -16
            c.lui      a2, 2
            c.addi16sp sp, -32
            c.addi4spn s0, sp, 16
            c.slli     a0, 4
            c.srli     s0, 2
            c.srai     s1, 3
            c.andi     s0, -4
            c.mv       a3, a4
            c.add      a3, a4
            c.sub      s0, s1
            c.xor      s0, s1
            c.or       s0, s1
            c.and      s0, s1
            c.subw     s0, s1
            c.addw     s0, s1
            c.lw       a0, 8(s0)
            c.sw       a0, 8(s0)
            c.ld       a1, 16(s1)
            c.sd       a1, 16(s1)
            c.lwsp     ra, 12(sp)
            c.swsp     ra, 12(sp)
            c.ldsp     ra, 24(sp)
            c.sdsp     ra, 24(sp)
            c.beqz     s0, .Lend
            c.bnez     s1, .Lend
            c.j        .Lend
            c.jalr     t0
            c.jr       ra
        .Lend:
            c.ebreak
        "#;
        let prog = assemble(src).unwrap();
        let text = prog.text_bytes();
        // 33 compressed instructions * 2 bytes = 66 bytes!
        assert_eq!(text.len(), 33 * 2);
        let mut off = 0usize;
        let mut count = 0usize;
        while off < text.len() {
            let dec = decode(&text[off..]).unwrap();
            assert!(dec.is_compressed());
            assert_eq!(dec.len, 2);
            off += 2;
            count += 1;
        }
        assert_eq!(count, 33);
    }

    #[test]
    fn test_li_64bit_expansion_exhaustive_simulation() {
        let cases: &[u64] = &[
            0,
            1,
            2047,
            2048,
            4095,
            4096,
            0x0000_0000_7FFF_F7FF,
            0x0000_0000_7FFF_F800,
            0x0000_0000_7FFF_FFFF,
            0x0000_0000_8000_0000,
            0x0000_0000_8000_0001,
            0x0000_0000_8008_0000,
            0x0000_0000_FFFF_FFFF,
            0x0000_0001_0000_0000,
            0x0000_0001_0000_0800,
            0x8000_0000_0000_0000,
            0x8000_0000_0008_0002,
            0xFFFF_FFC0_0000_0000,
            0xFFFF_FFC0_8000_0000,
            0xFFFF_FFC0_8000_1234,
            0x1234_5678_9ABC_DEF0,
            0xDEAD_BEEF_CAFE_BABE,
            0x7FFF_FFFF_FFFF_FFFF,
            0xFFFF_FFFF_8000_0000,
            0xFFFF_FFFF_7FFF_FFFF,
            0xFFFF_FFFF_FFFF_F800,
            0xFFFF_FFFF_FFFF_F7FF,
            0xFFFF_FFFF_FFFF_FFFF,
        ];

        for &expected in cases {
            let seq = expand_li(10, expected as i64);
            assert!(
                seq.len() <= 8,
                "expand_li for {expected:#x} used {} instrs",
                seq.len()
            );
            let actual = eval_li_seq(&seq, 10);
            assert_eq!(
                actual, expected,
                "expand_li mismatch for {expected:#018x}: got {actual:#018x}, seq={seq:?}"
            );

            // Also verify full source assembly + decode roundtrip!
            let asm_src = format!(".text\nli a0, 0x{expected:x}\n");
            let prog = assemble(&asm_src).unwrap();
            let decoded_seq = decode_text_instrs(&prog);
            assert_eq!(eval_li_seq(&decoded_seq, 10), expected);
        }
    }

    #[test]
    fn test_integer_and_branch_pseudos() {
        let src = r#"
            .text
        _start:
            nop
            mv      a0, a1
            not     a2, a3
            neg     a4, a5
            negw    a6, a7
            sext.w  s0, s1
            seqz    s2, s3
            snez    s4, s5
            sltz    s6, s7
            sgtz    s8, s9
            beqz    a0, .Ltarget
            bnez    a0, .Ltarget
            blez    a0, .Ltarget
            bgez    a0, .Ltarget
            bltz    a0, .Ltarget
            bgtz    a0, .Ltarget
            bgt     a0, a1, .Ltarget
            ble     a0, a1, .Ltarget
            bgtu    a0, a1, .Ltarget
            bleu    a0, a1, .Ltarget
        .Ltarget:
            ret
        "#;
        let prog = assemble(src).unwrap();
        let ops = decode_text_instrs(&prog);
        assert_eq!(ops.len(), 21);
        assert_eq!(ops[0], Instr::Addi { rd: 0, rs1: 0, imm: 0 });
        assert_eq!(ops[5], Instr::Addiw { rd: 8, rs1: 9, imm: 0 });
        assert_eq!(
            ops[20],
            Instr::Jalr {
                rd: 0,
                rs1: 1,
                offset: 0
            }
        );
    }

    #[test]
    fn test_jump_call_tail_and_la_pseudos() {
        let src = r#"
            .text
        _start:
            la      a0, far_var
            call    helper_fn
            j       after_helper
        helper_fn:
            ld      a1, far_var
            sd      a1, far_bss, t0
            ret
        after_helper:
            tail    final_fn
        final_fn:
            jr      ra
            .data
            .space  2056
        far_var:
            .quad   0x1122334455667788
            .bss
        far_bss:
            .space  8
        "#;
        let prog = assemble(src).unwrap();
        let far_var_addr = prog.symbol_addr("far_var").unwrap();
        let ops = decode_text_instrs(&prog);
        // Verify `la a0, far_var` at PC = 0x8000_0000 reconstructs exact `far_var_addr`!
        let Instr::Auipc { rd: 10, imm: hi } = ops[0] else {
            panic!("expected auipc");
        };
        let Instr::Addi {
            rd: 10,
            rs1: 10,
            imm: lo,
        } = ops[1]
        else {
            panic!("expected addi");
        };
        let computed = DEFAULT_BASE_ADDR
            .wrapping_add(hi as u64)
            .wrapping_add(lo as u64);
        assert_eq!(computed, far_var_addr);
    }

    #[test]
    fn test_relocations_hi_lo_and_pcrel() {
        let src = r#"
            .equ MMIO_ADDR, 0x10001820
            .text
        _start:
            lui     t0, %hi(MMIO_ADDR)
            addi    t0, t0, %lo(MMIO_ADDR)
        1:
            auipc   t1, %pcrel_hi(target_sym)
            ld      t2, %pcrel_lo(1b)(t1)
        .Lpcrel_lbl:
            auipc   t3, %pcrel_hi(target_sym)
            addi    t3, t3, %pcrel_lo(.Lpcrel_lbl)
            ebreak
            .data
            .space  2100
        target_sym:
            .quad   42
        "#;
        let prog = assemble(src).unwrap();
        let target_addr = prog.symbol_addr("target_sym").unwrap();
        let ops = decode_text_instrs(&prog);

        // Verify %hi + %lo on 0x1000_1820 (note bit 11 is 1 -> lo12 is negative!)
        let Instr::Lui { imm: hi_m, .. } = ops[0] else {
            panic!();
        };
        let Instr::Addi { imm: lo_m, .. } = ops[1] else {
            panic!();
        };
        assert_eq!((hi_m + lo_m) as u64, 0x1000_1820);

        // Verify %pcrel_hi + %pcrel_lo(1b) at PC = 0x8000_0008
        let pc_1b = DEFAULT_BASE_ADDR + 8;
        let Instr::Auipc { imm: pchi, .. } = ops[2] else {
            panic!();
        };
        let Instr::Ld { offset: pclo, .. } = ops[3] else {
            panic!();
        };
        assert_eq!(
            pc_1b.wrapping_add(pchi as u64).wrapping_add(pclo as u64),
            target_addr
        );
    }

    #[test]
    fn test_directional_numeric_labels_and_dot_expressions() {
        let src = r#"
            .equ BUF_LEN, (buf_end - buf_start)
            .text
        _start:
            j       1f
        1:
            addi    a0, a0, 1
            j       2f
        1:
            li      a0, BUF_LEN
            bnez    a0, 1b
        2:
            j       .
            .rodata
        buf_start:
            .ascii  "SimCore"
            .byte   0x21
        buf_end:
        "#;
        let prog = assemble(src).unwrap();
        let ops = decode_text_instrs(&prog);
        // First `j 1f` at 0x8000_0000 jumps to first `1:` at 0x8000_0004 -> offset = 4
        assert_eq!(ops[0], Instr::Jal { rd: 0, offset: 4 });
        // Last `j .` jumps to itself -> offset = 0
        assert_eq!(*ops.last().unwrap(), Instr::Jal { rd: 0, offset: 0 });
    }

    #[test]
    fn test_sections_4kb_page_alignment_and_bss() {
        let src = r#"
            .text
        _start:
            nop
            ebreak
            .rodata
        banner:
            .asciz "Hello\n\t\x41"
            .data
        counter:
            .word 0x12345678, -1
            .half 0xCAFE
            .byte 'Z'
            .bss
            .balign 4096
        page_table_root:
            .space 4096
        "#;
        let prog = assemble(src).unwrap();
        let pt_addr = prog.symbol_addr("page_table_root").unwrap();
        assert_eq!(
            pt_addr & 0xFFF,
            0,
            "4KB .bss page table must be 4096-byte aligned, got {pt_addr:#x}"
        );
        assert_eq!(prog.segments.len(), 4);
        // .bss has empty file data and 4096 memsz
        let bss_seg = &prog.segments[3];
        assert!(bss_seg.data.is_empty());
        assert_eq!(bss_seg.memsz, 4096);
    }

    #[test]
    fn test_forward_constant_diff_in_li_and_org() {
        let src = r#"
            .text
        _start:
            li   a0, (payload_end - payload_start)
            .org 0x40
        at_hex_40:
            ebreak
            .rodata
        payload_start:
            .quad 1, 2, 3
        payload_end:
        "#;
        let prog = assemble(src).unwrap();
        assert_eq!(prog.symbol_addr("at_hex_40"), Some(DEFAULT_BASE_ADDR + 0x40));
        let ops = decode_text_instrs(&prog);
        assert_eq!(eval_li_seq(&ops[..8], 10), 24);
    }

    #[test]
    fn test_custom_base_address_and_disasm_roundtrip() {
        let base = 0x0001_0000u64;
        let src = r#"
            .text
        _start:
            addi sp, sp, -16
            sd   ra, 8(sp)
            jal  ra, sub_fn
            ld   ra, 8(sp)
            addi sp, sp, 16
            ret
        sub_fn:
            li   a0, 77
            ret
        "#;
        let prog = assemble_at(src, base).unwrap();
        assert_eq!(prog.entry, base);
        assert_eq!(prog.source_map.first().unwrap().0, base);

        // Disassemble and re-assemble at same base address!
        let mut disasm_lines = vec![".text".to_string()];
        let text = prog.text_bytes();
        let mut off = 0usize;
        while off < text.len() {
            let pc = base + off as u64;
            let dec = decode(&text[off..]).unwrap();
            disasm_lines.push(disassemble(pc, &dec));
            off += dec.len as usize;
        }
        let reassembled = assemble_at(&disasm_lines.join("\n"), base).unwrap();
        assert_eq!(reassembled.text_bytes(), text);
    }

    #[test]
    fn test_sysc_compiler_style_output() {
        let sysc_asm = r#"
            /* Generated by SysC Compiler (O2) */
            .section .text
            .globl _start
        _start:
            li   sp, 0x80080000
            call main
            ebreak

            .globl sum_array
        sum_array:
            addi sp, sp, -32
            sd   ra, 24(sp)
            sd   s0, 16(sp)
            addi s0, sp, 32
            li   t0, 0
            li   t1, 0
        .LBB0_1:
            bge  t1, a1, .LBB0_3
            slli t2, t1, 3
            add  t3, a0, t2
            ld   t4, 0(t3)
            add  t0, t0, t4
            addi t1, t1, 1
            j    .LBB0_1
        .LBB0_3:
            mv   a0, t0
            ld   s0, 16(sp)
            ld   ra, 24(sp)
            addi sp, sp, 32
            ret

            .globl main
        main:
            addi sp, sp, -16
            sd   ra, 8(sp)
            la   a0, sample_arr
            li   a1, 4
            call sum_array
            ld   ra, 8(sp)
            addi sp, sp, 16
            ret

            .section .data
            .align 3
        sample_arr:
            .quad 10, 20, 30, 40
        "#;
        let prog = assemble(sysc_asm).unwrap();
        assert_eq!(prog.entry, DEFAULT_BASE_ADDR);
        // `.LBB0_1` local labels are excluded from exported function symbol spans
        assert!(prog.symbol_addr(".LBB0_1").is_none());
        let sum_sym = prog.symbols.iter().find(|s| s.name == "sum_array").unwrap();
        assert!(sum_sym.size >= 40);
    }

    #[test]
    fn test_elf64_build_and_parse_roundtrip() {
        let src = r#"
            .text
            .globl _start
        _start:
            la   a0, msg
            call helper
            ebreak
        helper:
            lbu  a0, 0(a0)
            ret
            .rodata
        msg:
            .asciz "ELF64"
            .data
        global_val:
            .quad 0xCAFEBABE
            .bss
            .balign 4096
        zero_page:
            .space 4096
        "#;
        let prog = assemble(src).unwrap();
        assert_eq!(&prog.elf_bytes[0..4], &ELF_MAGIC);

        let loaded = parse_elf64(&prog.elf_bytes).unwrap();
        assert_eq!(loaded.entry, prog.entry);
        assert_eq!(loaded.segments, prog.segments);
        assert_eq!(loaded.symbols, prog.symbols);
        assert_eq!(
            loaded.symbol_addr("helper"),
            prog.symbol_addr("helper")
        );
        assert_eq!(
            loaded.flat_binary(DEFAULT_BASE_ADDR),
            prog.flat_binary(DEFAULT_BASE_ADDR)
        );
    }

    #[test]
    fn test_elf64_et_dyn_and_corrupt_binary_errors() {
        assert_eq!(
            parse_elf64(&[0x7F, b'E', b'L']),
            Err(ElfError::Truncated("ELF64 header"))
        );

        let prog = assemble(".text\n_start:\nebreak\n").unwrap();
        let mut dyn_elf = prog.elf_bytes.clone();
        // Patch e_type to ET_DYN (3) as emitted by rustc/clang `-pie`
        dyn_elf[16..18].copy_from_slice(&ET_DYN.to_le_bytes());
        let parsed_dyn = parse_elf64(&dyn_elf).unwrap();
        assert_eq!(parsed_dyn.entry, DEFAULT_BASE_ADDR);

        // Corrupt magic
        let mut bad = prog.elf_bytes.clone();
        bad[0] = 0x00;
        assert_eq!(parse_elf64(&bad), Err(ElfError::InvalidMagic));

        // Corrupt class (32-bit = 1)
        let mut bad_class = prog.elf_bytes.clone();
        bad_class[4] = 1;
        assert_eq!(parse_elf64(&bad_class), Err(ElfError::UnsupportedClass(1)));

        // Corrupt endianness (big-endian = 2)
        let mut bad_end = prog.elf_bytes.clone();
        bad_end[5] = 2;
        assert_eq!(parse_elf64(&bad_end), Err(ElfError::UnsupportedEndian(2)));

        // Corrupt machine (x86_64 = 62)
        let mut bad_mach = prog.elf_bytes.clone();
        bad_mach[18..20].copy_from_slice(&62u16.to_le_bytes());
        assert_eq!(
            parse_elf64(&bad_mach),
            Err(ElfError::UnsupportedMachine(62))
        );
    }

    #[test]
    fn test_diagnostic_errors_report_accurate_line_and_col() {
        let err = assemble(".text\n_start:\n    bogus_op a0, a1\n").unwrap_err();
        assert_eq!(err.line, 3);
        assert_eq!(err.col, 5);
        assert!(err.message.contains("bogus_op"));

        let err_reg = assemble(".text\n  addi x99, zero, 1\n").unwrap_err();
        assert_eq!(err_reg.line, 2);
        assert!(err_reg.message.contains("register"));

        let err_imm = assemble(".text\n  addi a0, a0, 4096\n").unwrap_err();
        assert_eq!(err_imm.line, 2);
        assert!(err_imm.message.contains("12-bit"));

        let err_dup = assemble(".text\ndup:\n  nop\ndup:\n  nop\n").unwrap_err();
        assert_eq!(err_dup.line, 4);
        assert!(err_dup.message.contains("duplicate label"));

        let err_undef = assemble(".text\n  j missing_target\n").unwrap_err();
        assert_eq!(err_undef.line, 2);
        assert!(err_undef.message.contains("missing_target"));

        let err_bss = assemble(".bss\n  addi a0, a0, 1\n").unwrap_err();
        assert_eq!(err_bss.line, 2);
        assert!(err_bss.message.contains(".bss"));
    }

    fn verify_lab(id: &str) {
        let spec = find_builtin_lab(id).unwrap_or_else(|| panic!("missing built-in lab {id}"));
        let prog = spec
            .assemble()
            .unwrap_or_else(|e| panic!("failed to assemble {}: {e}", spec.id));
        assert_eq!(prog.entry, DEFAULT_BASE_ADDR);
        assert!(!prog.segments.is_empty());
        assert!(!prog.symbols.is_empty());
        assert_eq!(prog.symbol_addr("_start"), Some(DEFAULT_BASE_ADDR));

        // Verify ELF64 roundtrip
        let elf = parse_elf64(&prog.elf_bytes)
            .unwrap_or_else(|e| panic!("ELF64 parse failed for {}: {e}", spec.id));
        assert_eq!(elf.entry, DEFAULT_BASE_ADDR);
        assert_eq!(elf.segments, prog.segments);
        assert_eq!(elf.symbols, prog.symbols);

        // Decode every instruction in .text to verify 100% legal RV64IMAC encoding
        let ops = decode_text_instrs(&prog);
        assert!(
            ops.len() >= 15,
            "lab {} .text unexpectedly short: {} instrs",
            spec.id,
            ops.len()
        );

        // Verify expected `[PASS] LabN: ...` substring is present in flat binary image
        let flat = prog.flat_binary(DEFAULT_BASE_ADDR);
        let needle = spec.expected_uart.as_bytes();
        assert!(
            flat.windows(needle.len()).any(|w| w == needle),
            "lab {} image missing expected UART pass banner '{}'",
            spec.id,
            spec.expected_uart
        );
    }

    #[test]
    fn test_builtin_asm_labs_catalog() {
        let labs = builtin_asm_labs();
        assert_eq!(labs.len(), 10);
        let nums: Vec<u8> = labs.iter().map(|l| l.number).collect();
        assert_eq!(nums, vec![1, 2, 3, 4, 5, 6, 7, 9, 10, 11]);
        assert_eq!(find_builtin_lab("lab1").unwrap().id, "lab1_hello_uart");
        assert_eq!(
            find_builtin_lab("lab10").unwrap().id,
            "lab10_cow_demand_paging"
        );
        assert_eq!(
            find_builtin_lab("lab11").unwrap().id,
            "lab11_sv48_virtio_rng"
        );
        assert_eq!(find_builtin_lab("lab6").unwrap().required_harts, 2);
    }

    #[test]
    fn test_zbs_single_bit_all_8_instructions_and_roundtrip() {
        let src = r#"
            .text
        _start:
            bclr  a0, a1, a2
            bext  a0, a1, a2
            binv  a0, a1, a2
            bset  a0, a1, a2
            bclri s0, s1, 0
            bexti s0, s1, 31
            binvi s0, s1, 47
            bseti s0, s1, 63
        "#;
        let prog = assemble(src).unwrap();
        let ops = decode_text_instrs(&prog);
        assert_eq!(
            ops,
            vec![
                Instr::Bclr { rd: 10, rs1: 11, rs2: 12 },
                Instr::Bext { rd: 10, rs1: 11, rs2: 12 },
                Instr::Binv { rd: 10, rs1: 11, rs2: 12 },
                Instr::Bset { rd: 10, rs1: 11, rs2: 12 },
                Instr::Bclri { rd: 8, rs1: 9, shamt: 0 },
                Instr::Bexti { rd: 8, rs1: 9, shamt: 31 },
                Instr::Binvi { rd: 8, rs1: 9, shamt: 47 },
                Instr::Bseti { rd: 8, rs1: 9, shamt: 63 },
            ]
        );

        // Verify shamt >= 64 rejection
        assert!(assemble(".text\n  bseti a0, a1, 64\n").is_err());

        // Verify disassemble -> assemble roundtrip
        let mut disasm_lines = vec![".text".to_string()];
        let text = prog.text_bytes();
        for chunk in text.chunks_exact(4) {
            let dec = decode(chunk).unwrap();
            disasm_lines.push(disassemble(DEFAULT_BASE_ADDR, &dec));
        }
        let reassembled = assemble(&disasm_lines.join("\n")).unwrap();
        assert_eq!(reassembled.text_bytes(), text);
    }

    #[test]
    fn test_lab11_sv48_virtio_rng_assembles_and_validates() {
        verify_lab("lab11_sv48_virtio_rng");
        let prog = find_builtin_lab("lab11_sv48_virtio_rng")
            .unwrap()
            .assemble()
            .unwrap();
        let l3 = prog.symbol_addr("pt_l3_root").unwrap();
        assert_eq!(l3 & 0xFFF, 0, "Lab 11 pt_l3_root must be 4KiB page aligned");
    }

    #[test]
    fn test_flat_binary_high_va_sv39_and_sv48_bounded_safety() {
        let elf = LoadedElf {
            entry: 0xFFFF_8000_8000_0000,
            segments: vec![
                LoadSegment {
                    vaddr: 0xFFFF_FFC0_8000_0000,
                    paddr: 0,
                    memsz: 4,
                    data: vec![0x13, 0x00, 0x00, 0x00],
                    flags: PF_R | PF_X,
                },
                LoadSegment {
                    vaddr: 0xFFFF_8000_8000_0010,
                    paddr: 0,
                    memsz: 4,
                    data: vec![0x73, 0x00, 0x10, 0x00],
                    flags: PF_R | PF_X,
                },
                // Out-of-window unmapped segment must never trigger multi-EiB allocation
                LoadSegment {
                    vaddr: 0xFFFF_FFFF_F000_0000,
                    paddr: 0,
                    memsz: 4096,
                    data: vec![0xAA; 16],
                    flags: PF_R,
                },
            ],
            symbols: Vec::new(),
        };
        let flat = elf.flat_binary(DEFAULT_BASE_ADDR);
        assert_eq!(flat.len(), 0x14);
        assert_eq!(&flat[0..4], &[0x13, 0x00, 0x00, 0x00]);
        assert_eq!(&flat[0x10..0x14], &[0x73, 0x00, 0x10, 0x00]);
    }

    #[test]
    fn test_rva23_zba_zbb_zicond_and_sstc_all_34_instructions() {
        let src = r#"
            .text
        _start:
            # Zba (8 instructions)
            add.uw    a0, a1, a2
            sh1add    a0, a1, a2
            sh1add.uw a0, a1, a2
            sh2add    a0, a1, a2
            sh2add.uw a0, a1, a2
            sh3add    a0, a1, a2
            sh3add.uw a0, a1, a2
            slli.uw   a0, a1, 15

            # Zbb (24 instructions)
            andn      s0, s1, s2
            orn       s0, s1, s2
            xnor      s0, s1, s2
            max       s0, s1, s2
            maxu      s0, s1, s2
            min       s0, s1, s2
            minu      s0, s1, s2
            rol       s0, s1, s2
            rolw      s0, s1, s2
            ror       s0, s1, s2
            rorw      s0, s1, s2
            rori      s0, s1, 47
            roriw     s0, s1, 19
            clz       t0, t1
            clzw      t0, t1
            ctz       t0, t1
            ctzw      t0, t1
            cpop      t0, t1
            cpopw     t0, t1
            sext.b    t0, t1
            sext.h    t0, t1
            zext.h    t0, t1
            orc.b     t0, t1
            rev8      t0, t1

            # Zicond (2 instructions)
            czero.eqz a3, a4, a5
            czero.nez a3, a4, a5

            # Sstc CSRs (stimecmp = 0x14d, menvcfg = 0x30a) + zext.w pseudo
            csrw      stimecmp, a0
            csrr      a1, stimecmp
            csrs      menvcfg, a2
            zext.w    a6, a7
        "#;
        let prog = assemble(src).unwrap();
        let ops = decode_text_instrs(&prog);
        assert_eq!(ops.len(), 38);
        assert_eq!(ops[0], Instr::AddUw { rd: 10, rs1: 11, rs2: 12 });
        assert_eq!(ops[3], Instr::Sh2add { rd: 10, rs1: 11, rs2: 12 });
        assert_eq!(ops[7], Instr::SlliUw { rd: 10, rs1: 11, shamt: 15 });
        assert_eq!(ops[8], Instr::Andn { rd: 8, rs1: 9, rs2: 18 });
        assert_eq!(ops[19], Instr::Rori { rd: 8, rs1: 9, shamt: 47 });
        assert_eq!(ops[20], Instr::Roriw { rd: 8, rs1: 9, shamt: 19 });
        assert_eq!(ops[29], Instr::ZextH { rd: 5, rs1: 6 });
        assert_eq!(ops[30], Instr::OrcB { rd: 5, rs1: 6 });
        assert_eq!(ops[31], Instr::Rev8 { rd: 5, rs1: 6 });
        assert_eq!(ops[32], Instr::CzeroEqz { rd: 13, rs1: 14, rs2: 15 });
        assert_eq!(ops[33], Instr::CzeroNez { rd: 13, rs1: 14, rs2: 15 });
        assert_eq!(ops[34], Instr::Csrrw { rd: 0, rs1: 10, csr: 0x14D });
        assert_eq!(ops[35], Instr::Csrrs { rd: 11, rs1: 0, csr: 0x14D });
        assert_eq!(ops[36], Instr::Csrrs { rd: 0, rs1: 12, csr: 0x30A });
        assert_eq!(ops[37], Instr::AddUw { rd: 16, rs1: 17, rs2: 0 });

        // Verify disassemble -> assemble roundtrip for all 38 instructions!
        let mut disasm_lines = vec![".text".to_string()];
        let text = prog.text_bytes();
        for chunk in text.chunks_exact(4) {
            let dec = decode(chunk).unwrap();
            disasm_lines.push(disassemble(DEFAULT_BASE_ADDR, &dec));
        }
        let reassembled = assemble(&disasm_lines.join("\n")).unwrap();
        assert_eq!(reassembled.text_bytes(), text);
    }

    #[test]
    fn test_lab9_rva23_sstc_assembles_and_validates() {
        verify_lab("lab9_rva23_sstc");
    }

    #[test]
    fn test_lab10_cow_demand_paging_assembles_and_validates() {
        verify_lab("lab10_cow_demand_paging");
        let prog = find_builtin_lab("lab10_cow_demand_paging")
            .unwrap()
            .assemble()
            .unwrap();
        let u_code = prog.symbol_addr("user_code_page").unwrap();
        assert_eq!(
            u_code & 0xFFF,
            0,
            "Lab 10 user_code_page must be 4096-byte page aligned, got {u_code:#x}"
        );
    }

    #[test]
    fn test_lab1_hello_uart_assembles_and_validates() {
        verify_lab("lab1_hello_uart");
    }

    #[test]
    fn test_lab2_trap_timer_assembles_and_validates() {
        verify_lab("lab2_trap_timer");
    }

    #[test]
    fn test_lab3_sv39_paging_assembles_and_validates() {
        verify_lab("lab3_sv39_paging");
    }

    #[test]
    fn test_lab4_preempt_sched_assembles_and_validates() {
        verify_lab("lab4_preempt_sched");
    }

    #[test]
    fn test_lab5_virtio_blk_assembles_and_validates() {
        verify_lab("lab5_virtio_blk");
    }

    #[test]
    fn test_lab6_smp_spinlock_assembles_and_validates() {
        verify_lab("lab6_smp_spinlock");
    }

    #[test]
    fn test_lab7_branch_locality_assembles_and_validates() {
        verify_lab("lab7_branch_locality");
    }

    #[test]
    fn test_loads_stores_and_expr_mem_offsets() {
        let src = r#"
            .equ CTX_BASE, 16
            .text
        _start:
            lb  a0, (sp)
            lh  a1, -4(sp)
            lw  a2, (8 * 2)(sp)
            ld  a3, (CTX_BASE + 24)(s0)
            lbu a4, 1(t0)
            lhu a5, 2(t0)
            lwu a6, 4(t0)
            sb  a0, (sp)
            sh  a1, -2(sp)
            sw  a2, (4 * 3)(sp)
            sd  a3, (CTX_BASE + 32)(s0)
        "#;
        let prog = assemble(src).unwrap();
        let ops = decode_text_instrs(&prog);
        assert_eq!(ops.len(), 11);
        assert_eq!(ops[0], Instr::Lb { rd: 10, rs1: 2, offset: 0 });
        assert_eq!(ops[3], Instr::Ld { rd: 13, rs1: 8, offset: 40 });
        assert_eq!(ops[10], Instr::Sd { rs1: 8, rs2: 13, offset: 48 });
    }

    #[test]
    fn test_comments_semicolons_and_quoted_delimiters() {
        let src = r#"
            /* Multi-line header comment
               spanning several lines */
            .text
        _start: li a0, 1; li a1, 2; add a0, a0, a1 // C++ style comment
            la a2, tricky_str # hash comment
            ebreak
            .rodata
        tricky_str:
            .asciz "semi;hash#slash//inside/*quotes*/!"
        "#;
        let prog = assemble(src).unwrap();
        let ops = decode_text_instrs(&prog);
        assert_eq!(ops.len(), 6);
        let ro = prog.segments.iter().find(|s| !s.is_exec()).unwrap();
        assert_eq!(
            &ro.data,
            b"semi;hash#slash//inside/*quotes*/!\0"
        );
    }

    #[test]
    fn test_lab_metadata_files_exist_and_align() {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let root_dir = manifest_dir.parent().unwrap().parent().unwrap();
        for lab in builtin_asm_labs() {
            let lab_dir = root_dir.join("labs").join(lab.id);
            let toml_text = std::fs::read_to_string(lab_dir.join("lab.toml"))
                .unwrap_or_else(|e| panic!("missing lab.toml for {}: {e}", lab.id));
            let readme_text = std::fs::read_to_string(lab_dir.join("README.md"))
                .unwrap_or_else(|e| panic!("missing README.md for {}: {e}", lab.id));
            assert!(toml_text.contains(lab.id));
            assert!(toml_text.contains(lab.expected_uart));
            assert!(readme_text.contains(lab.expected_uart));
        }
    }

    #[test]
    fn test_all_labs_export_nonzero_function_symbol_sizes() {
        for lab in builtin_asm_labs() {
            let prog = lab.assemble().unwrap();
            let elf = parse_elf64(&prog.elf_bytes).unwrap();
            let start_sym = elf
                .symbols
                .iter()
                .find(|s| s.name == "_start")
                .expect("_start symbol in ELF .symtab");
            assert!(
                start_sym.size > 0,
                "lab {} _start symbol size should be > 0 for FlameGraph lookup",
                lab.id
            );
        }
    }

    #[test]
    fn test_numeric_label_zero_backward_and_forward() {
        let src = r#"
            .text
        _start:
            li   t0, 0b1010
            li   t1, 0x1f
            j    0f
        0:
            addi a0, a0, -1
            bnez a0, 0b
            j    0f
            nop
        0:
            bnez t0, 0b
            ret
        "#;
        let prog = assemble(src).unwrap();
        let ops = decode_text_instrs(&prog);
        assert_eq!(ops[0], Instr::Addi { rd: 5, rs1: 0, imm: 10 });
        assert_eq!(ops[1], Instr::Addi { rd: 6, rs1: 0, imm: 31 });
        // `j 0f` at +8 jumps forward to first `0:` at +12 -> offset = +4
        assert_eq!(ops[2], Instr::Jal { rd: 0, offset: 4 });
        // `bnez a0, 0b` at +16 jumps backward to first `0:` at +12 -> offset = -4
        assert_eq!(ops[4], Instr::Bne { rs1: 10, rs2: 0, offset: -4 });
        // `j 0f` at +20 jumps forward to second `0:` at +28 -> offset = +8
        assert_eq!(ops[5], Instr::Jal { rd: 0, offset: 8 });
        // `bnez t0, 0b` at +28 refers to the immediately preceding `0:` at +28 -> offset = 0
        assert_eq!(ops[7], Instr::Bne { rs1: 5, rs2: 0, offset: 0 });
    }

    #[test]
    fn test_elf64_rejects_truncated_shnum_and_corrupt_segment_ranges() {
        let prog = assemble(".text\n_start:\n    nop\n").unwrap();

        // 1. Minimal 64-byte header claiming e_shnum = 0xFFFF must fail before allocating
        let mut trunc_sh = prog.elf_bytes[..64].to_vec();
        trunc_sh[56..58].copy_from_slice(&0u16.to_le_bytes()); // e_phnum = 0
        trunc_sh[60..62].copy_from_slice(&0xFFFFu16.to_le_bytes()); // e_shnum = 65535
        assert_eq!(
            parse_elf64(&trunc_sh),
            Err(ElfError::Truncated("section header table"))
        );

        // 2. Truncated program header table
        let mut trunc_ph = prog.elf_bytes[..64].to_vec();
        trunc_ph[56..58].copy_from_slice(&4u16.to_le_bytes());
        assert_eq!(
            parse_elf64(&trunc_ph),
            Err(ElfError::Truncated("program header table"))
        );

        // 3. PT_LOAD with p_filesz > p_memsz
        let mut bad_memsz = prog.elf_bytes.clone();
        // phdr[0] starts at offset 64; p_filesz at +32, p_memsz at +40
        bad_memsz[64 + 32..64 + 40].copy_from_slice(&128u64.to_le_bytes());
        bad_memsz[64 + 40..64 + 48].copy_from_slice(&16u64.to_le_bytes());
        assert!(matches!(
            parse_elf64(&bad_memsz),
            Err(ElfError::CorruptSegment(_))
        ));

        // 4. Corrupt .symtab sh_link pointing outside section header table
        let mut bad_link = prog.elf_bytes.clone();
        let e_shoff = u64::from_le_bytes(bad_link[40..48].try_into().unwrap()) as usize;
        let e_shnum = u16::from_le_bytes(bad_link[60..62].try_into().unwrap()) as usize;
        for i in 0..e_shnum {
            let sh = e_shoff + i * 64;
            let sh_type = u32::from_le_bytes(bad_link[sh + 4..sh + 8].try_into().unwrap());
            if sh_type == 2 {
                // Corrupt sh_link (+40) to 99
                bad_link[sh + 40..sh + 44].copy_from_slice(&99u32.to_le_bytes());
            }
        }
        assert!(matches!(
            parse_elf64(&bad_link),
            Err(ElfError::CorruptSection(_))
        ));
    }

    #[test]
    fn test_assembler_bounds_large_balign_org_and_invalid_reloc_prefix() {
        let err_balign = assemble(".text\n  .balign 0x10000000\n").unwrap_err();
        assert!(err_balign.message.contains("64MiB"));

        let err_align = assemble(".text\n  .align 0x10000000\n").unwrap_err();
        assert!(err_align.message.contains("64MiB"));

        let err_org = assemble(".text\n  .org 0x10000000\n").unwrap_err();
        assert!(err_org.message.contains("64MiB"));

        let err_reloc = assemble(".text\n  lui a0, %high(0x10000)\n").unwrap_err();
        assert!(err_reloc.message.contains("unknown relocation modifier"));
    }

    #[test]
    fn test_lexer_utf8_comments_and_strings_multibyte() {
        let src = r#"
            # 多字节 UTF-8 行注释：系统启动 (𝄞)
            /* 块注释包含中文与符号 αβγ */
            .text
        _start:
            la a0, greeting # 行尾注释
            ebreak
            .rodata
        greeting:
            .asciz "你好 SimCore \"RV64\"!"
        "#;
        let prog = assemble(src).unwrap();
        let ro = prog.segments.iter().find(|s| !s.is_exec()).unwrap();
        assert_eq!(&ro.data, "你好 SimCore \"RV64\"!\0".as_bytes());
    }
}

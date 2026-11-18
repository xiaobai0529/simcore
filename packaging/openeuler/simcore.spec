%global debug_package %{nil}

Name:           simcore
Version:        0.1.0
Release:        1%{?dist}
Summary:        RVA23 Multi-Core RISC-V OS Teaching Simulator, Compiler, and Profiler for openEuler
Summary(zh_CN): 面向 openEuler 的操作系统教学与全栈微架构剖析 RVA23 多核全系统模拟器

License:        (MulanPSL-2.0 OR Apache-2.0) AND CC-BY-SA-4.0
URL:            https://gitlab.eduxiji.net/T2026102469913154/project3331747-425893
Source0:        %{name}-%{version}.tar.gz

# 支持 openEuler 主力架构 x86_64、Kunpeng aarch64 与 riscv64 原生构建
ExclusiveArch:  x86_64 aarch64 riscv64

# 零第三方 Rust crate 依赖，完全兼容 openEuler EulerMaker / OBS 离线沙箱构建规范
BuildRequires:  rust >= 1.70
BuildRequires:  cargo
BuildRequires:  gcc
BuildRequires:  binutils

Recommends:     perf
Recommends:     gdb

%description
SimCore is a zero-dependency, pure Safe Rust multi-hart SMP RISC-V (RV64IMAC +
B=Zba/Zbb/Zbs + Zicond + Sstc + 16-entry PMP + SimSBI + Sv39/Sv48 MMU)
full-system simulator, SysC -O0..-O3 optimizing C-subset cross-compiler,
two-pass assembler, ELF64 toolchain, 4-wide out-of-order superscalar & SMP MESI
profiler, Seznec TAGE & Chen-Baer RPT analyzer, Berkeley Roofline & FlameGraph
SVG generator, XiangShan-style DiffTest engine, eBPF-like SimProbe VM, 4KiB
dirty-page Time-Travel reverse debugger, headless ANSI TUI cockpit, GDB RSP
stub, and offline Web Studio designed on and for openEuler.

%description -l zh_CN
SimCore 是由复旦大学 SimCore 团队（T2026102469913154）面向 openEuler 开源生态
自主研发的零外部依赖纯安全 Rust 多核 RISC-V（RV64IMAC + B=Zba/Zbb/Zbs + Zicond
+ Sstc + 16 项硬件 PMP + SimSBI + Sv39/Sv48 多级页表）全系统模拟器与全栈剖析平台。
内置耦合 SoftTLB 与宏操作融合超循环（368+ MIPS）、SysC -O0..-O3 优化交叉编译器、
双遍汇编与 ELF64 工具链、QEMU-virt 外设总线（CLINT、PLIC、16550A UART、VirtIO-Blk、
VirtIO-RNG、Goldfish RTC、FDT 生成器）、4 发射乱序超标量核与多核 MESI 仿真器、
Seznec TAGE 与 Chen-Baer RPT 预取器、Berkeley Roofline 与火焰图 SVG 导出器、
DiffTest 锁步验证引擎、SimProbe 动态探针、4KB 稀疏脏页时间旅行逆向调试器、
SSH 终端 TUI 驾驶舱、Web Studio、十一阶递进式实验套件与 SimOS v1.0 微内核。

%prep
%autosetup -n %{name}-%{version}

%build
# 纯标准库实现，直接启用 --offline 在无网络隔离的 RPM buildroot 中完成编译
RUSTFLAGS="%{?build_rustflags}" cargo build --workspace --release --offline --bin simcore

%check
# 构建阶段自动执行全工作空间测试与十一阶实验逐指令 DiffTest 锁步回归校验
cargo test --workspace --release --offline
./target/release/simcore lab --verify-all --difftest

%install
install -D -m 0755 target/release/simcore %{buildroot}%{_bindir}/simcore

# 安装 Web 可视化工作台、十一阶操作系统教学实验与 SimOS 至 /usr/share/simcore
install -d -m 0755 %{buildroot}%{_datadir}/simcore/web
cp -a web/. %{buildroot}%{_datadir}/simcore/web/

install -d -m 0755 %{buildroot}%{_datadir}/simcore/labs
cp -a labs/. %{buildroot}%{_datadir}/simcore/labs/

if [ -d simos ]; then
    install -d -m 0755 %{buildroot}%{_datadir}/simcore/simos
    cp -a simos/. %{buildroot}%{_datadir}/simcore/simos/
fi

# 安装完整架构设计文档、实验指导手册与总体大纲
install -d -m 0755 %{buildroot}%{_docdir}/simcore
install -m 0644 OUTLINE.md %{buildroot}%{_docdir}/simcore/OUTLINE.md
install -m 0644 README.md %{buildroot}%{_docdir}/simcore/README.md
cp -a docs %{buildroot}%{_docdir}/simcore/docs

%files
%license LICENSE LICENSE-DOCS
%doc %{_docdir}/simcore/
%{_bindir}/simcore
%{_datadir}/simcore/

%changelog
* Wed Nov 18 2026 SimCore Team <t2026102469913154@eduxiji.net> - 0.1.0-1
- Package SimCore v0.1.0 for openEuler 24.03 LTS (x86_64, aarch64, riscv64)
- Include RVA23 (Zba/Zbb/Zbs/Zicond/Sstc) + Sv39/Sv48 SMP engine, 4-wide OoO profiler, SysC compiler, TUI/Web workbenches, 11-stage OS/Arch labs, and SimOS v1.0

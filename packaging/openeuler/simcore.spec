%global debug_package %{nil}

Name:           simcore
Version:        0.1.0
Release:        1%{?dist}
Summary:        RISC-V Full-System OS Teaching Simulator and System Profiler for openEuler
Summary(zh_CN): 面向 openEuler 的操作系统教学与系统剖析 RISC-V 全系统模拟器

License:        MulanPSL-2.0 AND CC-BY-SA-4.0
URL:            https://gitlab.eduxiji.net/T2026102469913154/project3331747-425893
Source0:        %{name}-%{version}.tar.gz

# 支持 openEuler 主力架构 x86_64 与 Kunpeng aarch64 原生构建
ExclusiveArch:  x86_64 aarch64 riscv64

# 零第三方 Rust crate 依赖，完全兼容 openEuler EulerMaker / OBS 离线沙箱构建规范
BuildRequires:  rust >= 1.70
BuildRequires:  cargo
BuildRequires:  gcc
BuildRequires:  binutils

Recommends:     perf
Recommends:     gdb

%description
SimCore is a zero-dependency, pure-Rust multi-hart SMP RISC-V (RV64IMAC + Zicsr
+ Zifencei + Privileged M/S/U + SimSBI + Sv39 MMU) full-system simulator,
SysC optimizing C-subset cross-compiler, two-pass assembler, ELF64 loader,
5-stage/dual-issue cycle-accurate pipeline & MESI cache coherency analyzer,
time-travel reverse debugger, SVG FlameGraph/Perfetto profiler, GDB RSP stub,
and browser-based visual workbench designed on and for openEuler.

%description -l zh_CN
SimCore 是由复旦大学 SimCore 团队（T2026102469913154）面向 openEuler 开源生态
自主研发的零外部依赖多核 RISC-V（RV64IMAC + M/S/U 特权级 + SimSBI + Sv39 虚拟内存）
全系统模拟器与全栈系统剖析平台。内置 SysC 系统级优化交叉编译器、双遍汇编器、
ELF64 加载器、QEMU-virt 兼容外设总线（CLINT、PLIC、16550A UART、VirtIO-MMIO 块设备、
FDT 设备树生成器）、五级/双发射超标量流水线与多核 MESI 缓存一致性仿真器、
4KB 脏页增量时间旅行逆向调试器、原生 SVG 火焰图与 Perfetto 时序导出器、硬件故障
注入引擎、GDB RSP 远程调试桩、Web 可视化驾驶舱及八阶贯通式教学实验套件。

%prep
%autosetup -n %{name}-%{version}

%build
# 纯标准库实现，直接启用 --offline 在无网络隔离的 RPM buildroot 中完成编译
RUSTFLAGS="%{?build_rustflags}" cargo build --workspace --release --offline --bin simcore

%check
# 构建阶段自动执行 ISA、硬件外设、汇编器、MMU 与全系统内核实验回归测试
cargo test --workspace --release --offline

%install
install -D -m 0755 target/release/simcore %{buildroot}%{_bindir}/simcore

# 安装 Web 可视化工作台静态资源与五阶操作系统教学微内核实验至 /usr/share/simcore
install -d -m 0755 %{buildroot}%{_datadir}/simcore/web
cp -a web/. %{buildroot}%{_datadir}/simcore/web/

install -d -m 0755 %{buildroot}%{_datadir}/simcore/labs
cp -a labs/. %{buildroot}%{_datadir}/simcore/labs/

# 安装文档材料
install -d -m 0755 %{buildroot}%{_docdir}/simcore
install -m 0644 OUTLINE.md %{buildroot}%{_docdir}/simcore/OUTLINE.md
if [ -f README.md ]; then
    install -m 0644 README.md %{buildroot}%{_docdir}/simcore/README.md
fi

%files
%license LICENSE LICENSE-DOCS
%doc %{_docdir}/simcore/
%{_bindir}/simcore
%{_datadir}/simcore/

%changelog
* Wed Nov 18 2026 SimCore Team <t2026102469913154@eduxiji.net> - 0.1.0-1
- Initial openEuler 24.03 LTS RPM packaging for SimCore v0.1.0
- Include RV64IMAC+Sv39 core engine, QEMU-virt MMIO devices, Web workbench, and 5-stage OS teaching labs

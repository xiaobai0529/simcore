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
SimCore is a zero-dependency, pure-Rust RISC-V (RV64IMAC + Zicsr + Zifencei +
Privileged M/S/U + Sv39 MMU) full-system simulator, two-pass assembler, ELF64
loader, GDB RSP stub, hardware cache/TLB profiler, and browser-based visual
teaching workbench designed on and for openEuler.

%description -l zh_CN
SimCore 是由复旦大学 SimCore 团队（T2026102469913154）面向 openEuler 开源生态
自主研发的零外部依赖 RISC-V（RV64IMAC + M/S/U 特权级 + Sv39 虚拟内存）全系统
模拟器与系统剖析工具。内置双遍汇编器、ELF64 加载器、QEMU-virt 兼容外设总线
（CLINT、PLIC、16550A UART、VirtIO-MMIO 块设备、FDT 设备树生成器）、基本块
译码缓存（Basic-Block Decode Cache）、多级 Cache/TLB 性能剖析器、GDB RSP
远程调试桩、Web 可视化教学工作台以及五阶递进式操作系统微内核实验套件。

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

#!/usr/bin/env bash
# =============================================================================
# SimCore — openEuler 环境配置、原生构建、RPM 打包与 perf 协同剖析一键脚本
# 适用平台：openEuler 22.03 LTS / 24.03 LTS (x86_64 / Kunpeng aarch64 / riscv64)
# 参赛队伍：复旦大学 SimCore (T2026102469913154)
# =============================================================================
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
VERSION="0.1.0"
PREFIX="${PREFIX:-/usr}"
SHARE_DIR="${PREFIX}/share/simcore"
BIN_DIR="${PREFIX}/bin"

log_info()  { printf "\033[1;34m[SimCore][INFO]\033[0m %s\n" "$*"; }
log_ok()    { printf "\033[1;32m[SimCore][ OK ]\033[0m %s\n" "$*"; }
log_warn()  { printf "\033[1;33m[SimCore][WARN]\033[0m %s\n" "$*"; }
log_err()   { printf "\033[1;31m[SimCore][ERR ]\033[0m %s\n" "$*" >&2; }

detect_os() {
    if [ -f /etc/os-release ]; then
        # shellcheck disable=SC1091
        . /etc/os-release
        log_info "检测到宿主操作系统: ${PRETTY_NAME:-${NAME:-Linux}} ($(uname -m))"
        if [[ "${ID:-}" == "openEuler" ]]; then
            log_ok "已确认运行于 openEuler 原生环境 (VERSION_ID=${VERSION_ID:-unknown})"
        else
            log_warn "当前环境非 openEuler 发行版 (ID=${ID:-unknown})，将以兼容模式继续执行"
        fi
    else
        log_warn "未检测到 /etc/os-release，继续通用 POSIX 构建流程"
    fi
}

install_deps() {
    detect_os
    if command -v dnf >/dev/null 2>&1; then
        log_info "使用 dnf 安装 openEuler 编译、打包与性能剖析工具链..."
        sudo dnf -y install rust cargo gcc make binutils rpm-build rpmdevtools perf
        log_ok "openEuler 依赖工具链安装完成"
    else
        log_warn "未找到 dnf 包管理器，请确认已手动安装 rustc (>=1.70) 与 cargo"
    fi
}

build_and_test() {
    detect_os
    cd "${PROJECT_ROOT}"
    log_info "编译器版本: $(rustc --version) | $(cargo --version)"
    log_info "开始编译 SimCore Release 二进制（零外部 crate 依赖）..."
    cargo build --workspace --release --bin simcore
    log_info "运行全工作空间单元测试与集成验证..."
    cargo test --workspace --release
    log_ok "构建与自动化测试全部通过: ${PROJECT_ROOT}/target/release/simcore"
}

install_system() {
    cd "${PROJECT_ROOT}"
    if [ ! -x "target/release/simcore" ]; then
        build_and_test
    fi
    log_info "安装二进制至 ${BIN_DIR}/simcore，安装教学资源至 ${SHARE_DIR}..."
    install -D -m 0755 target/release/simcore "${BIN_DIR}/simcore"
    install -d -m 0755 "${SHARE_DIR}/web" "${SHARE_DIR}/labs"
    cp -a web/. "${SHARE_DIR}/web/"
    cp -a labs/. "${SHARE_DIR}/labs/"
    if [ -d simos ]; then
        install -d -m 0755 "${SHARE_DIR}/simos"
        cp -a simos/. "${SHARE_DIR}/simos/"
    fi
    log_ok "SimCore 系统安装完成！可执行 'simcore serve --addr 127.0.0.1:8080' 启动工作台"
}

build_rpm() {
    detect_os
    cd "${PROJECT_ROOT}"
    if ! command -v rpmbuild >/dev/null 2>&1; then
        log_err "未找到 rpmbuild，请先运行: $0 deps"
        exit 1
    fi

    RPM_TOPDIR="${PROJECT_ROOT}/target/rpmbuild"
    TARBALL_NAME="simcore-${VERSION}"
    mkdir -p "${RPM_TOPDIR}"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}

    log_info "打包干净源码归档 ${TARBALL_NAME}.tar.gz（仅限 Git 已追踪文件，自动排除隐私文件与构建目录）..."
    git archive --format=tar.gz --prefix="${TARBALL_NAME}/" -o "${RPM_TOPDIR}/SOURCES/${TARBALL_NAME}.tar.gz" HEAD
    cp "${SCRIPT_DIR}/simcore.spec" "${RPM_TOPDIR}/SPECS/simcore.spec"

    log_info "调用 rpmbuild 构建 openEuler 原生 RPM 软件包..."
    rpmbuild --define "_topdir ${RPM_TOPDIR}" -ba "${RPM_TOPDIR}/SPECS/simcore.spec"
    log_ok "RPM 软件包构建完成！产物位于: ${RPM_TOPDIR}/RPMS/"
    find "${RPM_TOPDIR}/RPMS" -name "*.rpm" -print
}

run_perf_profile() {
    detect_os
    cd "${PROJECT_ROOT}"
    if [ ! -x "target/release/simcore" ]; then
        build_and_test
    fi
    if ! command -v perf >/dev/null 2>&1; then
        log_warn "未检测到 Linux perf 工具，回退至内置基准评测模式"
        ./target/release/simcore bench
        return 0
    fi
    log_info "启动 openEuler Linux perf 硬件 PMU 与 SimCore 内部剖析器协同评测..."
    perf stat -e cycles,instructions,cache-references,cache-misses,branches,branch-misses \
        ./target/release/simcore bench
    log_ok "openEuler perf 协同剖析完成"
}

usage() {
    cat <<EOF
用法: $(basename "$0") <command>

可用命令:
  deps        在 openEuler 22.03/24.03 LTS 上通过 dnf 安装构建与剖析依赖
  build       执行零外部依赖编译并运行全部 Rust 单元/集成测试
  install     安装 simcore 可执行文件及 /usr/share/simcore/{web,labs} 资源
  rpm         基于 simcore.spec 构建标准 openEuler RPM 软件包
  perf-bench  结合 openEuler Linux perf 硬件计数器运行模拟器基准剖析
  all         依次执行 build + rpm 完整验证流水线
  help        显示本帮助信息
EOF
}

main() {
    local cmd="${1:-build}"
    case "${cmd}" in
        deps)       install_deps ;;
        build|test) build_and_test ;;
        install)    install_system ;;
        rpm)        build_rpm ;;
        perf-bench) run_perf_profile ;;
        all)
            build_and_test
            if command -v rpmbuild >/dev/null 2>&1; then
                build_rpm
            fi
            ;;
        help|-h|--help) usage ;;
        *)
            log_err "未知子命令: ${cmd}"
            usage
            exit 1
            ;;
    esac
}

main "$@"

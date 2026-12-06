# ==============================================================================
# SimCore — GNU Makefile for Build, Verification, Profiling & openEuler Delivery
# 2026 National College Computer System Capability Challenge (OS Design Track)
# Team: Fudan University SimCore (T2026102469913154)
# License: MulanPSL-2.0 OR Apache-2.0
# ==============================================================================

CARGO      ?= cargo
PYTHON     ?= python3
DOCKER     ?= docker
ADDR       ?= 127.0.0.1:8080
LAB        ?= lab10_cow_demand_paging
BENCH_JSON ?= bench-report.json
BENCH_MD   ?= bench-report.md
IMAGE_TAG  ?= simcore:openeuler-24.03

.DEFAULT_GOAL := release

.PHONY: all build release test doc labs bench serve tui verify verify-fast rpm docker clean help

all: release

## Compile all workspace crates in debug profile
build:
	$(CARGO) build --workspace

## Build optimized release binary (target/release/simcore) with Thin-LTO
release:
	$(CARGO) build --workspace --release --bin simcore

## Run all unit, integration, and doc tests across the workspace (-D warnings)
test:
	RUSTFLAGS="-D warnings" $(CARGO) test --workspace

## Generate zero-warning API documentation across all workspace crates
doc:
	RUSTDOCFLAGS="-D warnings" $(CARGO) doc --workspace --no-deps

## Run all built-in OS/SMP/RVA23/Compiler labs with lockstep DiffTest co-simulation
labs:
	$(CARGO) run --release -p simcore-cli -- lab --verify-all --difftest

## Run quantitative microarchitectural & simulator throughput benchmark suite
bench:
	$(CARGO) run --release -p simcore-cli -- bench --json $(BENCH_JSON) --markdown $(BENCH_MD)

## Launch offline SimCore Studio web workbench (default http://127.0.0.1:8080)
serve:
	$(CARGO) run --release -p simcore-cli -- serve --addr $(ADDR)

## Launch headless openEuler SSH ANSI multi-pane terminal cockpit (simcore tui)
tui:
	$(CARGO) run --release -p simcore-cli -- tui $(LAB)

## Run full contest readiness gate (static hygiene + tests + docs + DiffTest labs)
verify:
	$(PYTHON) scripts/verify_contest_ready.py

## Run fast static-only contest readiness check (< 1s, zero Cargo build required)
verify-fast:
	$(PYTHON) scripts/verify_contest_ready.py --fast

## Build native openEuler 22.03/24.03 LTS RPM package via packaging/openeuler/simcore.spec
rpm:
	bash packaging/openeuler/install_openeuler.sh rpm

## Build multi-stage openEuler 24.03 LTS container image
docker:
	$(DOCKER) build -f packaging/openeuler/Dockerfile.openeuler -t $(IMAGE_TAG) .

## Remove Cargo build artifacts and generated benchmark reports
clean:
	$(CARGO) clean
	rm -f $(BENCH_JSON) $(BENCH_MD)

## Display available Make targets and configurable variables
help:
	@echo "SimCore Build, Verification & openEuler Packaging Automation"
	@echo "----------------------------------------------------------------------------"
	@echo "  make build       Compile workspace in debug mode"
	@echo "  make release     Compile optimized target/release/simcore binary"
	@echo "  make test        Run workspace unit & doc tests (-D warnings)"
	@echo "  make doc         Build workspace Rustdoc (-D warnings, --no-deps)"
	@echo "  make labs        Verify all built-in labs in lockstep DiffTest mode"
	@echo "  make bench       Run release benchmarks -> $(BENCH_JSON), $(BENCH_MD)"
	@echo "  make serve       Start SimCore Studio HTTP server on $(ADDR)"
	@echo "  make tui         Start headless ANSI terminal debugger on $(LAB)"
	@echo "  make verify      Run full contest readiness gate (static + test + labs)"
	@echo "  make verify-fast Run static hygiene, license, safety & Markdown gate"
	@echo "  make rpm         Build openEuler native RPM package"
	@echo "  make docker      Build $(IMAGE_TAG) container image"
	@echo "  make clean       Clean target/ and benchmark output files"
	@echo "----------------------------------------------------------------------------"
	@echo "Variables: CARGO=$(CARGO) PYTHON=$(PYTHON) ADDR=$(ADDR) LAB=$(LAB)"

//! # `simcore-fuzz` — RISCV-DV-Inspired Constrained-Random Differential Fuzzer
//!
//! Generates deterministic constrained-random RV64IMAC + `B` (`Zba` + `Zbb` + `Zbs`) + `Zicond`
//! instruction streams (including 16-bit RVC compressed instructions, bounded forward-only
//! branches, and safe aligned DRAM/AMO memory operations) and verifies the accelerated `DUT`
//! (`enable_decode_cache: true`) in lockstep against the uncached Golden Reference (`enable_decode_cache: false`)
//! via [`simcore_frontier::DiffTestEngine`].

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod generator;
pub mod runner;

pub use generator::{
    generate_fuzz_program, seed_edge_prologue, SplitMix64, FUZZ_SCRATCH_BASE, FUZZ_SCRATCH_END,
    FUZZ_SCRATCH_MID, FUZZ_SCRATCH_RVC_BASE,
};
pub use runner::{run_differential_fuzz, FuzzConfig, FuzzReport};

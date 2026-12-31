# LLRT crypto adapter

This directory contains [LLRT’s crypto module](https://github.com/awslabs/llrt/tree/7b95c82a9b15e7ddfb2778eca4b5a63111e74f51/modules/llrt_crypto)
under Apache-2.0. See LICENSE and NOTICE. The native preview and the full
Linux package use this same adapter for Herdr App 0.1.21.

Cerebro pins the original sibling crates by Git revision and backports
[LLRT’s stable RSA support](https://github.com/awslabs/llrt/pull/1899).
The changes in `Cargo.toml` and `src/provider/rust/mod.rs` select stable
`rsa`, enable its OS randomness and signing features, and use the updated key types and
borrowed DER integers. The RustCrypto library comes from crates.io.

Remove this directory, both Cargo overrides and the Herdr build patch once
the supported Herdr release uses a fixed version without an advisory exception.
Check both dependency trees and run the QuickJS checks with that executable.

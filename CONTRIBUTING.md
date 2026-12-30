# Contributing

Reclamation Labs welcomes focused, reproducible improvements to Match Engine.

## Before proposing a change

Discuss behavior changes against the integration contract and scope. Keep game-specific rules, network transport and persistent services outside the independent core unless a documented interface change is necessary.

Propose one coherent change per pull request. Explain the problem, the affected contract, the tests and any compatibility impact. Include deterministic fixtures or reproduction steps for defects. Do not submit code, assets or data you lack permission to distribute. Disclose relevant third-party sources and applicable obligations. Use synthetic identities and public-safe evidence.

## Contribution rights

By submitting a contribution for inclusion in Match Engine, you agree to license that contribution under the repository's MIT License, unless the maintainers expressly agree to different terms in writing. Submit only material you have the right to provide on those terms; disclose third-party material, applicable licenses and relevant provenance. Contributors retain their copyright unless a separate valid agreement provides otherwise. The project does not obtain an automatic right to relicense another contributor's work on proprietary terms merely by accepting an MIT contribution. Do not include confidential material in an issue or pull request.

## Local validation

Use Rust 1.100.0 with rustfmt and Clippy installed.

    cargo +1.100.0 fmt --all -- --check
    cargo +1.100.0 clippy --offline --all-targets -- -D warnings
    cargo +1.100.0 test --offline --all-targets
    cargo +1.100.0 test --offline --release --all-targets
    cargo +1.100.0 check --offline --all-targets

Preserve existing behavioral contracts. New features should include focused positive and negative tests. Do not claim compatibility, performance or live results without evidence.

Use concise, descriptive commit messages. Keep changes reviewable. Report security issues through the private channel described in SECURITY.md, not a public pull request.

Never include credentials, private records, machine-specific paths, production logs or unreleased third-party source in changes. Maintainers review rights and release scope before accepting distribution.

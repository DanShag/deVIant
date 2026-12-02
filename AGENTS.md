# Working on deVIant

deVIant is a GPL-3.0-or-later fork of VIctory. It runs the Xbox Series X|S title on Windows with game files supplied locally. Keep the license, original attribution and existing project conventions.

## Git and publication

- `origin` is the public deVIant repository. `upstream` is the original VIctory repository. Work on `gtx1070`. The published branch is `origin/main`. Fetch `upstream` before opening a branch for upstream work. Preserve both remotes and use local commits for verified changes.
- Push only when the maintainer explicitly asks. The authorized command is `git push --no-follow-tags origin gtx1070:main`. Keep backup branches, stashes and unpublished references local. Force-push or rewrite published history only with explicit authorization. Preserve the configured author identity and the GitHub noreply address.
- Use an imperative commit subject and record what changed and what was measured in the body. Reference an issue when there is one. Keep the asset-policy pre-commit hook enabled (`cargo xtask install-hooks`).
- Before every commit, inspect the full staged diff, names and contents, including new and binary files. Check for personal data, emails, absolute local paths, Windows user or machine names, private account and save identifiers, secrets, keys, game files, dumps, proprietary assets and raw diagnostic logs. Unstage and correct any such inclusion before committing. Escalate an already-published exposure to the maintainer for a decision.

## Local evidence and handoff

- Treat every tracked file and commit message as public. Use relative source paths, environment variables, generic scene names and summarized measurements. Keep machine-specific paths and identifiers in ignored `.local/`. Put game files, captures, dumps, caches and raw logs outside the repository. See `docs/asset-policy.md` for asset restrictions and its explicit exceptions.
- Keep `HANDOFF.md` and the scoped Basic Memory project current. At session start and after context compaction, consult recent activity, search and the current handoff. Before compaction and at verified milestones, record the goal, code, evidence, failed experiments and next verifiable step. Use the shared memory project for reusable rules only.
- Use the source tree and `docs/architecture.md`. Verify title-build identities, offsets, data layouts, shader hashes and API contracts against a real build or source. Keep build-dependent values in one configuration, with an explicit unset state. Identify measured facts, reports and unknowns. Never invent results or treat compilation as visual verification.
- Check the local `deviant-tools` collection whenever an existing tool could help. Use its telemetry, capture, profiling, or shader inspection workflows where applicable, and record the tool, run settings, and evidence in the handoff. Keep the tool outputs outside the repository.

## Runtime and verification

- Make surgical changes. Preserve D3D12 resource transitions, descriptor ownership through the fence, queue ordering and presentation pacing. State the lifetime or ordering invariant changed by a GPU patch. Use the diagnostic profile for Debug Layer, DRED, captures and GPU timestamps. Use `VICTORY_D3D12_WARP=0` for GTX 1070 acceptance, with default rendering and required passes retained.
- Keep shader translation conservative about wave sizes, EXEC masks, lane proofs and reachability. Add differential coverage and validate DXIL when changing a lowering. Compare the translation census and report refusals. Leave existing loop bounds in place unless the change proves safe termination.
- Preserve the loader's import, TLS, unwind and image-patch contracts. Keep unsupported imports observable according to the selected mode. Preserve atomic saves, DirectStorage semantics, input release on focus loss and the title's offline guard.
- Add a regression test for new behavior. Run `cargo build --locked --profile diag -p victory --features diagnostics`, `cargo check --locked -p victory --no-default-features`, `cargo clippy --workspace --locked --all-targets --all-features -- -D warnings` and `cargo test --workspace --locked`. Test changes in the live title where the result depends on shared resources or GPU work. Use copies of saves and keep originals outside the tree.
- Report changed files, exact build commands and exit codes, checks run, and what was observed on real hardware. If a task remains open, record measured results, the remaining issue and the next check in `HANDOFF.md`.

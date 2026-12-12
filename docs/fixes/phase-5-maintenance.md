# Phase 5: Maintenance Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Remove the remaining duplication and dead code, make clippy clean, and add CI so the fixes from Phases 1–4 stay fixed.

**Architecture:** Collapse the four signed-request helpers in the futures client into one `send_signed` function that takes an HTTP method. Delete signed helpers that nothing calls in the spot and Gate.io clients. Fix all clippy warnings, then enforce `fmt`, clippy and tests in a GitHub Actions workflow.

**Tech Stack:** Rust 2024, reqwest, GitHub Actions.

**Spec:** [00-overview.md](00-overview.md) (F19, dead code, tooling)

## Global Constraints

- Phases 1–4 are merged.
- These are behaviour-preserving refactors. The existing tests must pass unchanged.
- Final gate: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` all pass.
- Commit after every task.

## Review Focus

- **Signed DELETE or PUT after the refactor** (cancel an order, refresh the listen key). The query string and signature must be byte-identical to before. Pinned in Task 1.
- **Clippy "fixes" that change behaviour,** e.g. collapsing an `if` that has side effects, or `map` vs `and_then` on `Option`. The test suite must stay green with no test edits. Task 2.
- **CI on Linux** needs the native dev packages for minifb, rodio and font-kit, otherwise the workflow fails on day one. Task 3.

---

### Task 1: One signed-request helper in the futures client

**Files:**
- Modify: `src/exchanges/binance_usd_futures/client.rs` (`get_signed`, `post_signed`, `put_signed`, `delete_signed`)
- Modify: `src/exchanges/binance_spot/client.rs` and `src/exchanges/gateio_usd_futures/client.rs` (delete the unused signed helpers, `HmacSha512` and `sign_request` if nothing calls them, and the unused key fields if they become unused)

**Interfaces:**
- Produces:
  - `async fn send_signed<T: DeserializeOwned>(&self, method: reqwest::Method, endpoint: &str, params: Vec<(&str, String)>) -> Result<T>`
  - `fn signed_url(&self, endpoint: &str, params: Vec<(&str, String)>) -> Result<String>`, which builds the query with `recvWindow` and `timestamp` appended in that order and the signature last.

  All callers use `send_signed`, and the four old helpers are removed.

- [ ] **Step 1: Write a failing test:** `signed_url_appends_recv_window_timestamp_and_signature`. Assert the URL starts with `https://fapi.binance.com/fapi/v1/order?symbol=BTCUSDT&recvWindow=5000&timestamp=`, and that it ends with `&signature=` followed by 64 hex characters.
- [ ] **Step 2:** Run `cargo test client`. Expected: compile failure.
- [ ] **Step 3:** Implement and replace the call sites.
- [ ] **Step 4:** Run `cargo test` and `cargo build`. Expected: pass.
- [ ] **Step 5:** Commit: `refactor: single signed-request helper; drop unused signing code`

### Task 2: Clippy clean

**Files:**
- Modify: whatever `cargo clippy --all-targets` reports. About 88 warnings at review time: collapsible `if`s, `-> ()`, manual `Option::map`, dead fields, `too_many_arguments` on `Order::new`, and others.

**Interfaces:**
- For `too_many_arguments` on `Order::new`: delete the constructor and use struct literals, which most call sites already do.
- For the `Renderer::render` arguments: add `#[allow(clippy::too_many_arguments)]` on that one function. Restructuring the renderer is out of scope.

- [ ] **Step 1:** Run `cargo clippy --all-targets -- -D warnings`. Expected: it fails with the list of warnings.
- [ ] **Step 2:** Fix the warnings, preferring `cargo clippy --fix` for the mechanical ones, then review that diff.
- [ ] **Step 3:** Run `cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test`. Expected: all pass, with no test file edits.
- [ ] **Step 4:** Commit: `chore: fix all clippy warnings`

### Task 3: CI workflow and docs

**Files:**
- Create: `.github/workflows/ci.yml`
- Modify: `README.md`, `CHANGELOG.md`

**Interfaces:**
- Workflow: runs on `push` to `main` and on `pull_request`, using `ubuntu-latest` and stable Rust (`dtolnay/rust-toolchain@stable` with `clippy` and `rustfmt`) plus `Swatinem/rust-cache@v2`. Before building, it runs `sudo apt-get install -y libasound2-dev libfontconfig1-dev libfreetype6-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev libxkbcommon-dev libwayland-dev`. Steps: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.
- README changes:
  - Under Usage, `C` reads "cancel all open orders and clear price alerts".
  - The stop-loss description says that it cancels open orders and sends a reduce-only flatten order, and that it is skipped while market data is offline.
  - Fees are documented, if Phase 4 didn't already.
- CHANGELOG: one entry that summarises Phases 1–5.

- [ ] **Step 1:** Write the workflow and the doc changes.
- [ ] **Step 2:** Push the branch and open a PR. Expected: the CI job is green. If the build fails on missing native libraries, add the missing `-dev` package and push again.
- [ ] **Step 3:** Commit: `ci: add fmt, clippy and test workflow; update docs`

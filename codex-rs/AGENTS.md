 # Repository Guidelines
 
 ## Project Structure & Module Organization
 
 - **Source Code**: Located in `src/` directories within each crate (e.g., `codex-core/src/`).
 - **Tests**: Found alongside source code in `tests/` or as `#[cfg(test)]` modules.
 - **Assets**: Stored in `assets/` or crate-specific directories like `codex-tui/assets/`.
 
 Crates are prefixed with `codex-` (e.g., `codex-core`, `codex-tui`). Avoid large modules; prefer splitting code into smaller, focused modules under 500 LoC.
 
 ## Build, Test, and Development Commands
 
 - **Format Code**: `just fmt` (auto-runs after changes).
 - **Lint Fixes**: `just fix -p <crate>` (e.g., `just fix -p codex-tui`).
 - **Run Tests**:
   - Crate-specific: `cargo test -p codex-tui`
   - Full suite: `cargo test` or `just test` (if `cargo-nextest` is installed).
 - **Snapshot Updates**: 
   - Generate: `cargo test -p codex-tui`
   - Review: `cargo insta pending-snapshots -p codex-tui`
   - Accept: `cargo insta accept -p codex-tui`
 
 ## Coding Style & Naming Conventions
 
 - **Rust Style**: Follow clippy lints (`just fix`) and collapsible `if` statements.
 - **Formatting**: Inline `format!` args (`format!("{}", var)`).
 - **APIs**: Avoid `bool`/`Option` parameters; prefer enums or named methods.
 - **TUI Styling**: Use `ratatui`’s `Stylize` trait (e.g., `"text".red()`).
 - **Comments**: Use `/*param_name*/` for opaque literals (e.g., `foo(/*enabled*/ true)`).
 
 ## Testing Guidelines
 
 - **Frameworks**: Use `insta` for snapshot tests (especially in `codex-tui`).
 - **Assertions**: Prefer `pretty_assertions::assert_eq!` on full objects.
 - **Integration Helpers**: Use `core_test_support::responses` for SSE mocks.
 
 ## Commit & Pull Request Guidelines
 
 - **Commits**: Concise messages summarizing changes (e.g., `feat(tui): add chat widget`).
 - **PRs**: Link issues, describe changes, and include snapshots for UI updates.

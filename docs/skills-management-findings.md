# How `codex-rs` Manages Skills

This document is a standalone implementation note describing how the `codex-rs` repository manages skills at load time, configuration time, and runtime.

## High-Level Model

In `codex-rs`, a skill is not stored in a database and is not defined by a Rust registry table. A skill is primarily a directory on disk containing:

- a `SKILL.md` file, which holds the skill's instructions and YAML frontmatter
- an optional `agents/openai.yaml` file, which adds structured metadata such as UI information, dependencies, policy, and permissions

The central runtime shape is `SkillMetadata`, defined in `codex-rs/core/src/skills/model.rs`. It contains:

- `name`
- `description`
- `short_description`
- `interface`
- `dependencies`
- `policy`
- `permission_profile`
- `managed_network_override`
- `path_to_skills_md`
- `scope`

The main coordinator is `SkillsManager` in `codex-rs/core/src/skills/manager.rs`. It discovers roots, loads skill files, applies filtering rules, caches results, and builds indexes used later for prompt construction and implicit invocation tracking.

## On-Disk Skill Format

### `SKILL.md`

The loader expects a `SKILL.md` file and parses YAML frontmatter from the top of the file. The frontmatter supports:

- `name`
- `description`
- `metadata.short-description`

The parser lives in `codex-rs/core/src/skills/loader.rs`.

If `name` is missing, the loader falls back to the containing directory name.

If the skill lives under a plugin, the loader rewrites the visible name to `plugin-name:skill-name` using plugin manifest discovery.

### `agents/openai.yaml`

`SKILL.md` is enough to load a basic skill. If present, `agents/openai.yaml` extends the skill with structured metadata.

Supported sections include:

- `interface`
  - `display_name`
  - `short_description`
  - `icon_small`
  - `icon_large`
  - `brand_color`
  - `default_prompt`
- `dependencies`
  - `tools`
- `policy`
  - `allow_implicit_invocation`
  - `products`
- `permissions`
  - `network`
  - `file_system`
  - `macos`

The loader treats this metadata file as optional and fail-open. Invalid metadata does not stop `SKILL.md` from loading.

## Skill Discovery Roots

Skill discovery is root-based. `SkillsManager` asks the loader for all active roots, then recursively scans them for `SKILL.md`.

The root selection logic is in `codex-rs/core/src/skills/loader.rs`, mainly through `skill_roots(...)`.

### Root Sources

The active roots can come from several places:

1. Repo config-layer skills

- For project config layers, the loader adds `<config-folder>/skills`
- These load as `Repo` scope

2. User skills

- The legacy location `<CODEX_HOME>/skills`
- The user-installed location `$HOME/.agents/skills`
- These load as `User` scope

3. Bundled system skills

- Embedded sample skills are shipped in the `codex-skills` crate
- They are copied to `<CODEX_HOME>/skills/.system`
- These load as `System` scope

4. Admin skills

- For system config layers, the loader adds `/etc/codex/skills`
- These load as `Admin` scope

5. Repo-local `.agents/skills`

- The loader also walks from project root to cwd and includes any `.agents/skills` directories it finds
- These also load as `Repo` scope

6. Plugin skill roots

- Plugins contribute their own skill roots
- Active plugin skill roots are merged into the loader input
- These currently enter the skill system as `User` scope roots

## Bundled Skills

Bundled skills are shipped inside `codex-rs/skills/src/assets/samples`.

At startup, `SkillsManager::new_with_restriction_product(...)` installs or removes these system skills depending on whether bundled skills are enabled.

The install logic:

- copies embedded assets into `<CODEX_HOME>/skills/.system`
- computes a fingerprint of the embedded directory
- writes a marker file
- skips reinstalling if the marker still matches

This is implemented in `codex-rs/skills/src/lib.rs`.

This means bundled skills behave like normal on-disk skills after install, but their source of truth is compiled into the binary crate.

## Recursive Scanning and Validation

Once roots are known, `load_skills_from_roots(...)` recursively scans each root for `SKILL.md`.

Important scanner behavior:

- canonicalizes root paths before scanning
- ignores roots that do not exist
- follows symlinked directories for repo, user, and admin scopes
- does not follow symlinks for system skills
- skips hidden entries
- limits traversal depth to `6`
- limits scanned directories per root to `2000`

Every discovered `SKILL.md` is parsed into `SkillMetadata`.

Validation includes:

- required frontmatter structure
- maximum lengths for names and descriptions
- sanitizing single-line text fields
- canonicalizing the `SKILL.md` path when possible

Errors from non-system roots are preserved in `SkillLoadOutcome.errors`.

## Deduplication and Precedence

After scanning, skills are deduplicated by canonical `path_to_skills_md`, not by name.

The final ordering is by scope priority:

1. `Repo`
2. `User`
3. `System`
4. `Admin`

Within a scope, skills are sorted by name and then path.

This ordering matters because the repo uses it as the stable order when matching explicit skill mentions from user input.

## Caching

`SkillsManager` maintains two caches:

1. `cache_by_cwd`
2. `cache_by_config`

The config-keyed cache is used when a full `Config` is already available. It keys entries by:

- effective roots
- skill config rules

This prevents skill state from leaking across sessions that happen to share a working directory but differ in config layers or overrides.

The cwd-keyed cache is used by app-server flows that ask for skills by cwd, optionally with force reload.

There is also explicit cache invalidation:

- `SkillsManager::clear_cache()`

## Configuration and Enable/Disable Rules

The user-facing config types live in `codex-rs/core/src/config/types.rs`.

The skill-specific config is:

```toml
[skills.bundled]
enabled = true

[[skills.config]]
name = "skill-creator"
enabled = false

[[skills.config]]
path = "/absolute/path/to/SKILL.md"
enabled = true
```

### Supported Controls

- `skills.bundled.enabled`
  - toggles bundled system skills
- `skills.config`
  - a list of per-skill rules
  - each rule selects by exactly one of:
    - `name`
    - `path`
  - and sets `enabled = true/false`

### Rule Resolution

The rule builder in `codex-rs/core/src/skills/config_rules.rs`:

- only reads skill rules from user and session-flags config layers
- normalizes path selectors
- preserves later overrides
- resolves name-based rules into disabled paths by matching loaded skills

The result is a `disabled_paths` set attached to `SkillLoadOutcome`.

The loader still loads disabled skills. The disabled set is applied after loading, which lets the rest of the system list both visible metadata and enabled state.

## Product Restriction Filtering

Skills can carry product restrictions through `policy.products`.

After loading, `SkillsManager` applies `filter_skill_load_outcome_for_product(...)` so only skills matching the current restriction product survive in the outcome and in the implicit invocation indexes.

This matters for shared backends that expose the same filesystem skills to different products but want product-specific visibility.

## Prompt-Time Skill Exposure

There are two distinct prompt-time behaviors:

1. skill listing
2. skill injection

### Skill Listing in Developer Instructions

During turn construction, Codex renders a skills section into the developer prompt using `render_skills_section(...)`.

That section includes:

- a list of available skills
- each skill's name, description, and file path
- behavioral instructions telling the model how to use skills

Only skills allowed for implicit invocation are listed there. That is controlled by:

- enabled state
- `policy.allow_implicit_invocation`

This is why all loaded skills are not necessarily shown in the prompt.

### Explicit Skill Injection

When the user explicitly selects or mentions skills, Codex injects the full `SKILL.md` contents into the model input.

The flow is:

1. collect explicit mentions from user input
2. resolve matching skills
3. read each `SKILL.md`
4. wrap it in `SkillInstructions`
5. convert that to `ResponseItem`
6. add it to the turn input

This happens in `codex-rs/core/src/skills/injection.rs`.

If loading the skill file fails, Codex emits a warning event instead of failing the whole turn.

## How Explicit Skill Selection Works

The repo supports both structured and text-based skill selection.

### Structured Selection

`UserInput::Skill { name, path }`

This is path-first. If the path matches an enabled skill, it wins.

### Text Selection

The text parser looks for:

- `$skill-name`
- linked mentions that point at a `SKILL.md`
- `skill://...` references

Resolution rules:

- structured skill inputs are processed first
- plain-name matches are only used when unambiguous
- exact path references are preferred over name fallback
- disabled paths are skipped
- deduplication is path-based
- connector name conflicts are considered, so app mentions do not get misread as skills

This is all implemented in `collect_explicit_skill_mentions(...)`.

## Implicit Skill Invocation Tracking

The repo also tracks implicit skill usage from executed shell commands.

It builds two indexes:

1. `implicit_skills_by_scripts_dir`
2. `implicit_skills_by_doc_path`

Those indexes are built from enabled, implicitly-allowed skills.

When the model runs shell tools, Codex inspects commands to see whether they:

- execute a file under a skill's `scripts/` directory
- read a skill's `SKILL.md` with tools like `cat`, `sed`, `head`, `tail`, `less`, `more`, `bat`, or `awk`

If a match is found, the repo records an implicit skill invocation for telemetry and analytics. It does not inject the skill instructions again at that moment.

This hook is called from both:

- the legacy shell tool handler
- the unified exec handler

## Dependency Handling

Skills can declare dependencies in metadata.

Two important dependency classes are wired into runtime behavior:

### Environment Variable Dependencies

If a selected skill declares dependencies of type `env_var`, Codex:

1. checks session-cached dependency env
2. checks process environment variables
3. prompts the user for missing values
4. stores provided values in memory for the current session only

This behavior is implemented in `codex-rs/core/src/skills/env_var_dependencies.rs`.

### MCP Dependencies

If a selected skill depends on MCP servers, the repo can:

- detect missing MCP servers
- prompt the user to install them
- update global MCP config
- run OAuth login flows for newly installed servers when needed

This behavior is implemented in `codex-rs/core/src/mcp/skill_dependencies.rs`.

## Plugin-Provided Skills

Plugin skills are not a separate skill system. They are loaded through the same loader and share the same `SkillMetadata` model.

The plugin manager:

- gathers active plugin skill roots
- loads skills from them
- filters by product
- applies the same skill enable/disable config rules

The plugin path namespace logic walks ancestors looking for a plugin manifest and uses the plugin manifest name as the visible namespace prefix. That is why plugin skills appear as `plugin-name:skill-name`.

This gives plugin skills a uniform runtime story while still making them distinguishable in UI and prompt text.

## Watchers and Invalidation

The repo has a dedicated `SkillsWatcher` built on top of a generic file watcher.

It registers recursive watches over all current skill roots and emits `SkillsChanged` events when relevant files change. The watcher is throttled to avoid rapid event spam.

This is used as an invalidation signal so clients can refresh skill listings.

## App-Server Surface

The app-server exposes skill management to UI clients over RPC.

### `skills/list`

Returns skills for one or more cwd values, including:

- skill summaries
- enabled state
- parse/load errors

It also supports:

- `forceReload`
- `perCwdExtraUserRoots`

The extra roots must be absolute paths and are treated as additional user-scope roots for that cwd.

### `skills/config/write`

Lets the client enable or disable a skill by:

- absolute `path`
- `name`

After writing config, the server clears both plugin and skills caches.

### `skills/changed`

Used as a watcher-driven invalidation signal. Clients are expected to call `skills/list` again after receiving it.

## Practical Summary

The design is pragmatic and filesystem-first:

- skills are discovered from directories, not registered centrally
- the loader composes multiple scopes into one unified view
- enable/disable is layered on top of loading rather than replacing it
- the model sees both a skills catalog and explicit injected skill bodies
- plugins reuse the same system instead of inventing a new one
- dependency prompts and MCP install flows are tied directly to selected skills

In short, `codex-rs` manages skills as local content packages with optional metadata, merges them from several roots, filters them through config and product rules, exposes them to the model through both listing and injection, and keeps them reactive through cache invalidation and file watching.

## Primary Implementation Files

- `codex-rs/core/src/skills/model.rs`
- `codex-rs/core/src/skills/manager.rs`
- `codex-rs/core/src/skills/loader.rs`
- `codex-rs/core/src/skills/config_rules.rs`
- `codex-rs/core/src/skills/injection.rs`
- `codex-rs/core/src/skills/invocation_utils.rs`
- `codex-rs/core/src/skills/render.rs`
- `codex-rs/core/src/skills/env_var_dependencies.rs`
- `codex-rs/core/src/mcp/skill_dependencies.rs`
- `codex-rs/core/src/skills_watcher.rs`
- `codex-rs/core/src/plugins/manager.rs`
- `codex-rs/skills/src/lib.rs`
- `codex-rs/app-server/src/codex_message_processor.rs`

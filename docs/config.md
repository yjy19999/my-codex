# Configuration

For basic configuration instructions, see [this documentation](https://developers.openai.com/codex/config-basic).

For advanced configuration instructions, see [this documentation](https://developers.openai.com/codex/config-advanced).

For a full configuration reference, see [this documentation](https://developers.openai.com/codex/config-reference).

## Connecting to MCP servers

Codex can connect to MCP servers configured in `~/.codex/config.toml`. See the configuration reference for the latest MCP server options:

- https://developers.openai.com/codex/config-reference

## Custom API endpoints without OpenAI login

If you want Codex to talk to a custom OpenAI-compatible endpoint without using
OpenAI account login, define a custom provider instead of using the built-in
`openai` provider.

Example:

```toml
model_provider = "my-api"

[model_providers.my-api]
name = "My API"
base_url = "https://your-server.example/v1"
env_key = "MY_API_KEY"
wire_api = "responses"
# requires_openai_auth defaults to false
```

Then export `MY_API_KEY` before starting Codex.

If you only set `OPENAI_BASE_URL` while continuing to use `model_provider = "openai"`,
Codex still treats that as the built-in OpenAI provider and still expects OpenAI auth.

Custom providers may also use `wire_api = "chat"` for Chat Completions-compatible
endpoints. That path is supported with a reduced feature set compared to the
Responses API path, so Responses-compatible providers remain the preferred option.

Example Chat Completions provider:

```toml
model_provider = "my-chat-api"

[model_providers.my-chat-api]
name = "My Chat API"
base_url = "https://your-server.example/v1"
env_key = "MY_CHAT_API_KEY"
wire_api = "chat"
# requires_openai_auth defaults to false
```

With `wire_api = "chat"`, Codex uses `/v1/chat/completions` and maps that stream
into its internal event model. Responses-only features such as remote compaction
and Responses websocket transport are not used on that path.

## Context window overrides

Codex supports overriding the model context window in `~/.codex/config.toml`
with `model_context_window`.

Example:

```toml
model_context_window = 128000
model_auto_compact_token_limit = 100000
```

This changes Codex's local model metadata and token budgeting, including when
history compaction triggers. It does not increase the actual context window
supported by your upstream model provider. If you configure a value larger than
the real provider limit, requests can still fail with context-length errors.

## Apps (Connectors)

Use `$` in the composer to insert a ChatGPT connector; the popover lists accessible
apps. The `/apps` command lists available and installed apps. Connected apps appear first
and are labeled as connected; others are marked as can be installed.

## Notify

Codex can run a notification hook when the agent finishes a turn. See the configuration reference for the latest notification settings:

- https://developers.openai.com/codex/config-reference

## JSON Schema

The generated JSON Schema for `config.toml` lives at `codex-rs/core/config.schema.json`.

## SQLite State DB

Codex stores the SQLite-backed state DB under `sqlite_home` (config key) or the
`CODEX_SQLITE_HOME` environment variable. When unset, WorkspaceWrite sandbox
sessions default to a temp directory; other modes default to `CODEX_HOME`.

## Notices

Codex stores "do not show again" flags for some UI prompts under the `[notice]` table.

## Plan mode defaults

`plan_mode_reasoning_effort` lets you set a Plan-mode-specific default reasoning
effort override. When unset, Plan mode uses the built-in Plan preset default
(currently `medium`). When explicitly set (including `none`), it overrides the
Plan preset. The string value `none` means "no reasoning" (an explicit Plan
override), not "inherit the global default". There is currently no separate
config value for "follow the global default in Plan mode".

Ctrl+C/Ctrl+D quitting uses a ~1 second double-press hint (`ctrl + c again to quit`).

# Authentication

For information about Codex CLI authentication, see [this documentation](https://developers.openai.com/codex/auth).

## Custom providers without OpenAI login

Codex can use a custom OpenAI-compatible Responses API endpoint without logging
into an OpenAI account, but that only applies when you define a custom
`model_provider` in `~/.codex/config.toml`.

Use a custom provider with:

- `wire_api = "responses"` or `wire_api = "chat"`
- `requires_openai_auth = false` or omit it, since `false` is the default
- `env_key = "YOUR_ENV_VAR"` or `experimental_bearer_token` for the credential

With that setup, Codex skips the OpenAI login flow and reads the credential from
the provider configuration instead.

This is different from the built-in `openai` provider. The built-in provider can
be pointed at another base URL with `OPENAI_BASE_URL`, but it still uses the
OpenAI auth flow and stored auth state.

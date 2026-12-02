use crate::catalog::Provider;

pub(crate) const PROVIDERS: [Provider; 8] = [
    Provider {
        id: "claude",
        name: "Claude",
        description: "OAuth-ready reference",
        auth_label: "Contract",
        accent: "#d97757",
    },
    Provider {
        id: "codex",
        name: "Codex",
        description: "Token import reference",
        auth_label: "Contract",
        accent: "#38bdf8",
    },
    Provider {
        id: "cursor",
        name: "Cursor",
        description: "Composer routing reference",
        auth_label: "Contract",
        accent: "#8b5cf6",
    },
    Provider {
        id: "cline",
        name: "Cline",
        description: "CLI bridge reference",
        auth_label: "Contract",
        accent: "#22c55e",
    },
    Provider {
        id: "openai",
        name: "OpenAI Compatible",
        description: "Custom base URLs, OpenAI chat, and responses format.",
        auth_label: "API key",
        accent: "#10b981",
    },
    Provider {
        id: "anthropic",
        name: "Anthropic Compatible",
        description: "Claude-format upstreams with model mapping.",
        auth_label: "API key",
        accent: "#f59e0b",
    },
    Provider {
        id: "gemini",
        name: "Gemini",
        description: "Google model bridge with native schema translation.",
        auth_label: "API key",
        accent: "#60a5fa",
    },
    Provider {
        id: "openrouter",
        name: "OpenRouter",
        description: "OpenAI-compatible aggregation for fallback routing.",
        auth_label: "API key",
        accent: "#e56a4a",
    },
];

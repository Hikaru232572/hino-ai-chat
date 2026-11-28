//! Versioned built-in model window specs. Used only when the user has not
//! overridden the window and the provider did not return reliable metadata.
//! Values are ordinary context windows from vendor documentation, not local
//! safety caps. Update this table when model families change.

pub const SPEC_VERSION: u32 = 1;

/// Conservative fallback for models with no manual, provider or built-in
/// window. It is a configurable starting point, never a hard ceiling.
pub const FALLBACK_WINDOW_TOKENS: usize = 32_768;

const SPECS: &[(&str, usize)] = &[
    // Explicit long-context variants must match before their model family.
    ("[1m]", 1_048_576),
    ("deepseek-flash", 1_048_576),
    ("deepseek-v3", 131_072),
    ("deepseek-chat", 131_072),
    ("deepseek-reasoner", 131_072),
    ("deepseek-r1", 131_072),
    ("deepseek", 131_072),
    ("claude-sonnet-4", 200_000),
    ("claude-opus-4", 200_000),
    ("claude-haiku-4", 200_000),
    ("claude-3", 200_000),
    ("gpt-4.1", 1_047_576),
    ("gpt-4o", 128_000),
    ("gpt-4-turbo", 128_000),
    ("gemini-2.5", 1_048_576),
    ("gemini-1.5", 1_048_576),
    ("glm-4", 131_072),
    ("kimi-k2", 262_144),
    ("llama-3.3", 131_072),
    ("llama-3.1", 131_072),
    ("qwen2.5", 131_072),
    ("qwen3", 131_072),
];

pub fn window_for(model_id: &str) -> Option<usize> {
    let id = model_id.to_ascii_lowercase();
    SPECS
        .iter()
        .find(|(pattern, _)| id.contains(*pattern))
        .map(|(_, window)| *window)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs_match_common_families_and_unknown_models_stay_unknown() {
        assert_eq!(window_for("deepseek-flash[1m]"), Some(1_048_576));
        assert_eq!(window_for("deepseek-flash"), Some(1_048_576));
        assert_eq!(window_for("deepseek-chat"), Some(131_072));
        assert_eq!(window_for("deepseek/deepseek-v3"), Some(131_072));
        assert_eq!(window_for("claude-sonnet-4-20250514"), Some(200_000));
        assert_eq!(window_for("unknown-local-model"), None);
    }
}

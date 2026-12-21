//! Model discovery types and grouping by base model + reasoning level.

use serde::{Deserialize, Serialize};

/// One raw model or reasoning option reported by an ACP agent's `configOptions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawModelOption {
    pub id: Box<str>,
    pub name: Box<str>,
}

/// One selectable reasoning variant under a [`ModelGroup`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReasoningVariant {
    /// Human-readable reasoning level label (for example `Low`, `Medium`, `High`, `XHigh`,
    /// or `Default`).
    pub level: Box<str>,
    /// The override string passed to the runner (`model_id` or `model_id#thought_level`).
    pub value: Box<str>,
}

/// A base model grouped with its selectable reasoning levels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelGroup {
    pub base: Box<str>,
    pub variants: Box<[ReasoningVariant]>,
}

/// Splits an encoded override value into `(model_id, optional thought_level)`.
#[must_use]
pub fn split_model_override(value: &str) -> (&str, Option<&str>) {
    match value.split_once('#') {
        Some((model, level)) if !model.is_empty() && !level.is_empty() => (model, Some(level)),
        _ => (value, None),
    }
}

/// Encodes `(model_id, optional thought_level)` into one override string stored in `project.toml`.
#[must_use]
pub fn encode_model_override(model_id: &str, thought_level: Option<&str>) -> Box<str> {
    match thought_level {
        Some(level) if !level.is_empty() => format!("{model_id}#{level}").into(),
        _ => model_id.into(),
    }
}

/// Groups flat ACP model options by base model and reasoning level.
///
/// Handles both:
/// - Agents that bake reasoning levels into model names/ids (for example `Gemini Neon (Low)`,
///   `Gemini Neon (Medium)`, `Gemini Neon (High)`, `claude-sonnet-4-6-high`).
/// - Agents that report a separate `ThoughtLevel` config option (`thought_levels`), expanding
///   single-variant models with those reasoning levels.
#[must_use]
pub fn group_models(
    raw_models: &[RawModelOption],
    thought_levels: &[RawModelOption],
) -> Box<[ModelGroup]> {
    let mut order: Vec<Box<str>> = Vec::new();
    let mut buckets: Vec<Vec<ReasoningVariant>> = Vec::new();

    for raw in raw_models {
        let display = if raw.name.trim().is_empty() {
            raw.id.as_ref()
        } else {
            raw.name.as_ref()
        };
        let (base, level) = parse_base_and_level(display);
        let variant = ReasoningVariant {
            level: level.unwrap_or("Default").into(),
            value: raw.id.clone(),
        };
        if let Some(pos) = order.iter().position(|existing| &**existing == base) {
            if !buckets[pos].iter().any(|item| item.value == variant.value) {
                buckets[pos].push(variant);
            }
        } else {
            order.push(base.into());
            buckets.push(vec![variant]);
        }
    }

    order
        .into_iter()
        .zip(buckets)
        .map(|(base, mut variants)| {
            if variants.len() == 1
                && !thought_levels.is_empty()
                && variants[0].level.as_ref() == "Default"
            {
                variants = expand_thought_levels(&variants[0].value, thought_levels);
            }
            variants.sort_by_key(|variant| level_rank(&variant.level));
            ModelGroup {
                base,
                variants: variants.into_boxed_slice(),
            }
        })
        .collect()
}

fn expand_thought_levels(
    model_id: &str,
    thought_levels: &[RawModelOption],
) -> Vec<ReasoningVariant> {
    thought_levels
        .iter()
        .map(|level| {
            let label = if level.name.trim().is_empty() {
                level.id.as_ref()
            } else {
                level.name.as_ref()
            };
            ReasoningVariant {
                level: label.into(),
                value: encode_model_override(model_id, Some(&level.id)),
            }
        })
        .collect()
}

fn parse_base_and_level(name: &str) -> (&str, Option<&str>) {
    let trimmed = name.trim();
    if let Some(open) = trimmed.rfind(" (")
        && trimmed.ends_with(')')
    {
        let inner = trimmed[open + 2..trimmed.len() - 1].trim();
        if let Some(canonical) = canonical_level(inner) {
            return (trimmed[..open].trim_end(), Some(canonical));
        }
    }
    if let Some((prefix, suffix)) = trimmed.rsplit_once('-')
        && !prefix.is_empty()
        && let Some(canonical) = canonical_level(suffix)
    {
        return (prefix, Some(canonical));
    }
    (trimmed, None)
}

fn canonical_level(token: &str) -> Option<&'static str> {
    match token.trim().to_ascii_lowercase().as_str() {
        "default" | "none" | "off" => Some("Default"),
        "minimal" | "min" => Some("Minimal"),
        "low" => Some("Low"),
        "medium" | "med" => Some("Medium"),
        "high" => Some("High"),
        "xhigh" | "extra high" | "extra_high" | "extra-high" => Some("XHigh"),
        "max" => Some("Max"),
        "thinking" => Some("Thinking"),
        _ => None,
    }
}

fn level_rank(level: &str) -> u8 {
    match level.to_ascii_lowercase().as_str() {
        "default" => 0,
        "minimal" => 1,
        "low" => 2,
        "medium" => 3,
        "high" => 4,
        "xhigh" => 5,
        "max" => 6,
        "thinking" => 7,
        _ => 8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_parenthesized_and_dashed_reasoning_variants_in_order() {
        let raw = [
            RawModelOption {
                id: "Gemini Neon (High)".into(),
                name: "Gemini Neon (High)".into(),
            },
            RawModelOption {
                id: "Gemini Neon (Low)".into(),
                name: "Gemini Neon (Low)".into(),
            },
            RawModelOption {
                id: "Gemini Neon (XHigh)".into(),
                name: "Gemini Neon (XHigh)".into(),
            },
            RawModelOption {
                id: "Gemini Neon (Medium)".into(),
                name: "Gemini Neon (Medium)".into(),
            },
            RawModelOption {
                id: "claude-sonnet-4-high".into(),
                name: "claude-sonnet-4-high".into(),
            },
            RawModelOption {
                id: "claude-sonnet-4-low".into(),
                name: "claude-sonnet-4-low".into(),
            },
        ];

        let groups = group_models(&raw, &[]);
        assert_eq!(groups.len(), 2);
        assert_eq!(&*groups[0].base, "Gemini Neon");
        let levels: Vec<&str> = groups[0]
            .variants
            .iter()
            .map(|variant| &*variant.level)
            .collect();
        assert_eq!(levels, ["Low", "Medium", "High", "XHigh"]);

        assert_eq!(&*groups[1].base, "claude-sonnet-4");
        let claude_levels: Vec<&str> = groups[1]
            .variants
            .iter()
            .map(|variant| &*variant.level)
            .collect();
        assert_eq!(claude_levels, ["Low", "High"]);
    }

    #[test]
    fn expands_separate_thought_levels_for_unvarianted_models() {
        let raw = [RawModelOption {
            id: "openai/o3".into(),
            name: "o3".into(),
        }];
        let levels = [
            RawModelOption {
                id: "high".into(),
                name: "High".into(),
            },
            RawModelOption {
                id: "low".into(),
                name: "Low".into(),
            },
        ];
        let groups = group_models(&raw, &levels);
        assert_eq!(groups.len(), 1);
        assert_eq!(&*groups[0].base, "o3");
        assert_eq!(&*groups[0].variants[0].level, "Low");
        assert_eq!(&*groups[0].variants[0].value, "openai/o3#low");
        assert_eq!(&*groups[0].variants[1].level, "High");
        assert_eq!(&*groups[0].variants[1].value, "openai/o3#high");
        assert_eq!(
            split_model_override("openai/o3#high"),
            ("openai/o3", Some("high"))
        );
    }
}

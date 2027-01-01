//! Parse only declared model capabilities, shared by background discovery and Codex.

pub(crate) use crate::agent_catalog::reported;
use tw_config::{Protocol, ReasoningEffort, ReasoningLevel};

pub(crate) fn requires_translation(protocol: Option<Protocol>) -> bool {
    !matches!(
        protocol,
        Some(Protocol::OpenaiResponses | Protocol::Chatgpt)
    )
}

/// Protocol restrictions apply equally to manual and discovered declarations.
pub fn usable_effort(
    effort: &ReasoningEffort,
    protocol: Option<Protocol>,
) -> (ReasoningEffort, Vec<ReasoningLevel>) {
    let mut usable = effort.clone();
    let mut filtered = Vec::new();
    if requires_translation(protocol) {
        usable.supported_levels.retain(|level| {
            let supported = tw_dialect::think::parse_openai(level.slug()).is_some();
            if !supported {
                filtered.push(*level);
            }
            supported
        });
    }
    (usable.normalized(), filtered)
}

/// A public model/alias can offer only levels confirmed by every routing candidate.
pub(crate) fn common_effort(
    profiles: &[Option<&ReasoningEffort>],
    translate: bool,
) -> Option<ReasoningEffort> {
    let mut common = profiles.first().copied().flatten()?.clone();
    if profiles.iter().any(Option::is_none) {
        return None;
    }
    common.supported_levels.retain(|level| {
        (!translate || tw_dialect::think::parse_openai(level.slug()).is_some())
            && profiles
                .iter()
                .all(|p| p.is_some_and(|p| p.supported_levels.contains(level)))
    });
    Some(common.normalized())
}

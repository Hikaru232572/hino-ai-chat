//! Local structural/safety validation. Semantic fidelity still requires model evaluation.
use super::{store::{episode_evidence_ids, fingerprint}, *};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// Counts and closed reason codes only; never include proposal/source text.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExtractionDiagnostics {
    pub job_id: String,
    pub parsed_proposals: usize,
    pub filtered: BTreeMap<PolicyFilterReason, usize>,
    pub effective_proposals: usize,
    pub saved_or_linked_memories: Option<usize>,
    pub policy_error: Option<PolicyRejection>,
    #[serde(default)]
    pub time_fields_cleared: usize,
    #[serde(default)]
    pub time_fields_normalized: usize,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyFilterReason {
    Ordinary,
    EpisodeReason,
    DuplicateInProposal,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyRejection {
    ValidationRejected,
    TimeEvidenceRejected,
}

pub struct UpdatePolicy;
pub struct ValidatedUpdatePlan {
    pub(crate) job_id: String,
    pub(crate) changes: Vec<PolicyChange>,
    pub(crate) diagnostics: ExtractionDiagnostics,
}
pub(crate) struct PolicyChange {
    pub change: MemoryChange,
    pub pending: bool,
}
impl UpdatePolicy {
    pub fn validate(
        input: &ExecutionInput,
        proposal: MemoryProposal,
    ) -> Result<ValidatedUpdatePlan> {
        Self::validate_with_diagnostics(input, proposal).0
    }
    pub fn validate_with_diagnostics(
        input: &ExecutionInput,
        proposal: MemoryProposal,
    ) -> (Result<ValidatedUpdatePlan>, ExtractionDiagnostics) {
        let mut diagnostics = ExtractionDiagnostics {
            job_id: input.job_id.clone(),
            parsed_proposals: proposal.changes.len(),
            filtered: BTreeMap::new(),
            effective_proposals: 0,
            saved_or_linked_memories: None,
            policy_error: None,
            time_fields_cleared: 0,
            time_fields_normalized: 0,
        };
        let result = Self::validate_inner(input, proposal, &mut diagnostics);
        if result.is_err() && diagnostics.policy_error.is_none() {
            diagnostics.policy_error = Some(PolicyRejection::ValidationRejected);
        }
        (result, diagnostics)
    }
    fn validate_inner(
        input: &ExecutionInput,
        proposal: MemoryProposal,
        diagnostics: &mut ExtractionDiagnostics,
    ) -> Result<ValidatedUpdatePlan> {
        if ![1, MEMORY_PROTOCOL_VERSION].contains(&proposal.protocol_version)
            || proposal.job_id != input.job_id
            || proposal.changes.len() > 8
        {
            return Err(MemoryError::InvalidInput);
        }
        let mut seen = HashSet::new();
        let mut targets = HashSet::new();
        let mut changes = vec![];
        for mut c in proposal.changes {
            if proposal.protocol_version == 1 && !c.time_evidence.is_empty() {
                return Err(MemoryError::InvalidInput);
            }
            let d = &mut c.draft;
            if d.content.trim().is_empty()
                || d.content.len() > 2048
                || d.sources.is_empty()
                || d.sources.len() > 16
                || d.topic_key.as_ref().is_some_and(|s| s.len() > 256)
            {
                return Err(MemoryError::InvalidInput);
            }
            d.algorithm_version = "update-v2".into();
            let mut user_evidence = false;
            let mut uncertain_source = false;
            let mut unverified_scene_summary = false;
            for SourceInput::Message {
                message_id,
                support,
            } in &d.sources
            {
                let s = input
                    .messages
                    .iter()
                    .find(|s| s.source.id == *message_id)
                    .ok_or(MemoryError::Restricted)?;
                if *support != SupportKind::Context {
                    if s.source.role != "user" {
                        return Err(MemoryError::Restricted);
                    }
                    user_evidence = true;
                    let quote = c
                        .evidence_quote
                        .as_deref()
                        .filter(|v| !v.trim().is_empty())
                        .ok_or(MemoryError::InvalidInput)?;
                    if !s.content.contains(quote) {
                        return Err(MemoryError::InvalidInput);
                    }
                    // Conservative warning indicators; not a general natural-language classifier.
                    let indicators = [
                        "假如",
                        "假设",
                        "如果我",
                        "角色扮演",
                        "扮演",
                        "开玩笑",
                        "也许",
                        "打算",
                        "计划",
                        "准备",
                    ];
                    if indicators
                        .iter()
                        .any(|p| s.content.contains(p) && !quote.contains(p))
                    {
                        return Err(MemoryError::InvalidInput);
                    }
                    uncertain_source |= indicators.iter().any(|p| s.content.contains(p));
                    if let Some(signal) = super::cognition_rules::parse(&s.content) {
                        if signal.facet == super::cognition_rules::Facet::Goal {
                            uncertain_source = true;
                        } else {
                            // The literal report remains eligible. An organizer
                            // paraphrase cannot turn it into a personality trait.
                            unverified_scene_summary |= d.content.trim() != s.content.trim();
                        }
                    }
                }
            }
            if !user_evidence {
                return Err(MemoryError::Restricted);
            }
            if c.reason == ChangeReason::Ordinary {
                *diagnostics
                    .filtered
                    .entry(PolicyFilterReason::Ordinary)
                    .or_default() += 1;
                continue;
            }
            if d.kind == MemoryKind::Episode
                && c.reason != ChangeReason::MeaningfulEpisode
                && c.reason != ChangeReason::Uncertain
            {
                *diagnostics
                    .filtered
                    .entry(PolicyFilterReason::EpisodeReason)
                    .or_default() += 1;
                continue;
            }
            let adjusted = super::time_evidence::normalize(input, &mut c);
            diagnostics.time_fields_cleared += adjusted.cleared;
            diagnostics.time_fields_normalized += adjusted.normalized;
            let d = &c.draft;
            let episode_sources = episode_evidence_ids(d)
                .map(|ids| ids.into_iter().map(str::to_owned).collect::<Vec<_>>());
            if !seen.insert((fingerprint(d)?, episode_sources)) {
                *diagnostics
                    .filtered
                    .entry(PolicyFilterReason::DuplicateInProposal)
                    .or_default() += 1;
                continue;
            }
            let old = c
                .target
                .as_ref()
                .map(|r| {
                    input
                        .candidates
                        .iter()
                        .find(|m| m.id == r.id && m.revision == r.revision)
                        .ok_or(MemoryError::Conflict)
                })
                .transpose()?;
            if c.action != ChangeAction::Add && c.action != ChangeAction::Pending && old.is_none() {
                return Err(MemoryError::InvalidInput);
            }
            if c.action == ChangeAction::Add && old.is_some() {
                return Err(MemoryError::InvalidInput);
            }
            if let Some(m) = old {
                if !targets.insert(m.id.clone()) {
                    return Err(MemoryError::InvalidInput);
                }
            }
            if c.action == ChangeAction::StateChange
                && (d.valid_from.is_none() || d.topic_key.is_none())
            {
                return Err(MemoryError::InvalidInput);
            }
            let protected = old.is_some_and(|m| m.manual_lock || m.origin != "automatic");
            // A supplement cannot silently replace an existing supported time
            // with unknown after optional-field downgrade. Do not copy old
            // dates into a draft whose new sources may not support those dates.
            let lossy_supplement = c.action == ChangeAction::Supplement
                && adjusted.cleared > 0
                && old.is_some_and(|m| {
                    [
                        (&m.occurred_start, &d.occurred_start),
                        (&m.occurred_end, &d.occurred_end),
                        (&m.valid_from, &d.valid_from),
                        (&m.valid_to, &d.valid_to),
                    ]
                    .iter()
                    .any(|(before, after)| before.is_some() && after.is_none())
                });
            let same_topic = input.candidates.iter().any(|m| {
                m.kind == MemoryKind::Fact
                    && m.status == MemoryStatus::Active
                    && m.topic_key.is_some()
                    && m.topic_key == d.topic_key
            });
            let pending = protected
                || lossy_supplement
                // Legacy content was not required to be self-contained without
                // its times. Preserve it for review instead of silently changing
                // its temporal meaning in automatic recall or retiring a target.
                || (proposal.protocol_version == 1 && adjusted.cleared > 0)
                || c.action == ChangeAction::Pending
                || c.reason == ChangeReason::Uncertain
                || unverified_scene_summary
                || (uncertain_source && d.epistemic == Epistemic::Asserted)
                || matches!(
                    d.epistemic,
                    Epistemic::Uncertain | Epistemic::Hypothetical | Epistemic::Roleplay
                )
                || (same_topic && c.action == ChangeAction::Add);
            changes.push(PolicyChange { change: c, pending });
        }
        diagnostics.effective_proposals = changes.len();
        Ok(ValidatedUpdatePlan {
            job_id: input.job_id.clone(),
            changes,
            diagnostics: diagnostics.clone(),
        })
    }
}

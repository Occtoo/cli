use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Client, Error};

/// The steps and rules that tell how far an entry of a card has come.
///
/// A definition is a large JSON document (steps, rules and search predicates). The library passes
/// it through as it is: the API validates it, and nothing is lost on the way back.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lifecycle {
    /// Identifier of the lifecycle.
    pub id: String,
    /// The card the lifecycle belongs to.
    pub card_definition_id: String,
    /// Version of the lifecycle. Changing, activating or deleting it takes the value from the
    /// latest read, and fails with status 412 when the lifecycle changed since.
    pub etag: u32,
    /// Where the lifecycle stands.
    pub state: LifecycleState,
    /// The revision in use. `None` until the first activation.
    pub active_revision: Option<i64>,
    /// The saved definition that is not activated yet. `None` when nothing is pending.
    pub pending_definition: Option<Value>,
    /// When it was created, as an RFC 3339 timestamp.
    pub created_at: String,
    /// When it was last changed, as an RFC 3339 timestamp.
    pub updated_at: String,
    /// Who changed it last.
    pub updated_by: String,
}

/// Where a lifecycle stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LifecycleState {
    /// Saved, never activated.
    Draft,
    /// Activated, and the existing entries are still being assessed.
    Initializing,
    /// Activated and in use.
    Ready,
    /// A state this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// Which lifecycles of a card to list. An empty filter lists all of them.
#[derive(Debug, Default, Serialize)]
pub struct LifecycleFilter {
    /// Keep lifecycles in this state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<LifecycleState>,
}

/// A definition that was activated. A revision never changes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LifecycleRevision {
    /// Number of the revision.
    pub revision: i64,
    /// Version of the format the definition is stored in.
    pub definition_format: i16,
    /// The definition, with the ids the API gave its steps and rules.
    pub definition: Value,
    /// Identifier of the activation that made this revision.
    pub activation_id: String,
    /// When it was activated, as an RFC 3339 timestamp.
    pub activated_at: String,
    /// Who activated it.
    pub activated_by: String,
    /// When the existing entries were assessed. `None` while that is still going on.
    pub ready_at: Option<String>,
}

/// How far the assessment of existing entries has come after an activation.
///
/// The counters are `None` before the scan starts.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LifecycleInitialization {
    /// Identifier of the lifecycle.
    pub lifecycle_id: String,
    /// The revision being initialized.
    pub active_revision: Option<i64>,
    /// `Initializing` until every entry is assessed, then `Ready`.
    pub state: LifecycleState,
    /// Identifier of the activation.
    pub activation_id: Option<String>,
    /// When the initialization started, as an RFC 3339 timestamp.
    pub started_at: Option<String>,
    /// Entries found so far. The total is only known once `scan_complete` is true.
    pub identified_entries: Option<i64>,
    /// Entries assessed so far.
    pub assessed_entries: Option<i64>,
    /// Entries whose assessment is searchable so far.
    pub projected_entries: Option<i64>,
    /// Batches of entries that failed.
    pub failed_batches: Option<i64>,
    /// Whether the end of the initialization was reported.
    pub reported: bool,
    /// Whether every entry was found.
    pub scan_complete: bool,
}

/// What a definition that is not saved would do to a sample of entries.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LifecyclePreview {
    /// How the sample was picked.
    pub sampling_method: String,
    /// Number of entries asked for.
    pub requested_sample_size: u32,
    /// Number of entries assessed.
    pub actual_sample_size: u32,
    /// When the sample was assessed, as an RFC 3339 timestamp.
    pub evaluated_at: String,
    /// The definition, with temporary ids for its steps and rules.
    pub definition: Value,
    /// How many entries of the sample ended in each state.
    pub sample_distribution: SampleDistribution,
    /// The assessment of every entry of the sample, as the API returns it.
    pub entries: Vec<Value>,
}

/// How many entries of a preview sample ended in each state.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SampleDistribution {
    /// Entries that completed every step.
    pub complete: u32,
    /// Entries that are stuck at a step.
    pub incomplete: u32,
    /// Entries the lifecycle does not apply to.
    pub not_applicable: u32,
}

#[derive(Serialize)]
struct NewLifecycle<'a> {
    definition: &'a Value,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewRequest<'a> {
    definition: &'a Value,
    sample_size: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PendingChanges<'a> {
    pending_definition: Option<&'a Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Activation<'a> {
    request_id: &'a str,
}

/// The `If-Match` header value for the `etag` of a lifecycle: a strong entity tag.
fn if_match(etag: u32) -> String {
    format!("\"{etag}\"")
}

/// How far an entry has come in a lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReadinessState {
    /// Every step is complete.
    Complete,
    /// At least one step is not complete.
    Incomplete,
    /// The lifecycle does not apply to the entry.
    NotApplicable,
    /// A state this version of the library does not know.
    #[serde(other)]
    Unknown,
}

/// What a lifecycle says about an entry, as search returns it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryReadiness {
    /// The lifecycle.
    pub lifecycle_id: String,
    /// The revision of the lifecycle in use. `None` until the first activation.
    pub active_revision: Option<i64>,
    /// The saved result. `None` when the entry was not assessed yet.
    pub assessment: Option<Readiness>,
}

/// The saved result of a lifecycle for an entry, without the rules.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Readiness {
    /// The revision of the lifecycle the entry was assessed with.
    pub revision: i64,
    /// When it was assessed, as an RFC 3339 timestamp.
    pub evaluated_at: String,
    /// How far the entry has come.
    pub state: ReadinessState,
    /// The first step that is not complete. `None` when all are.
    pub first_incomplete_step_id: Option<String>,
    /// Every step of the lifecycle, in order.
    pub steps: Vec<StepReadiness>,
}

/// Where an entry stands in one step of a lifecycle.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepReadiness {
    /// The step.
    pub step_id: String,
    /// Whether every blocking rule of the step holds.
    pub requirements_satisfied: bool,
    /// Whether the step is complete.
    pub complete: bool,
    /// Whether an earlier step that is not complete keeps this one closed.
    pub locked: bool,
    /// Why the step counts as complete.
    pub completion_reason: Option<String>,
}

/// What a lifecycle says about one entry, with every rule and the definition it was assessed by.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryAssessment {
    /// The lifecycle.
    pub lifecycle_id: String,
    /// The revision of the lifecycle in use. `None` until the first activation.
    pub active_revision: Option<i64>,
    /// The saved result. `None` when the entry was not assessed yet.
    pub assessment: Option<SavedAssessment>,
    /// The definition the entry was assessed by. `None` when there is no saved result.
    pub definition: Option<Value>,
}

/// The saved result of a lifecycle for an entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedAssessment {
    /// The revision of the lifecycle the entry was assessed with.
    pub revision: i64,
    /// When it was assessed, as an RFC 3339 timestamp.
    pub evaluated_at: String,
    /// How far the entry has come.
    pub state: ReadinessState,
    /// The first step that is not complete. `None` when all are.
    pub first_incomplete_step_id: Option<String>,
    /// Every step of the lifecycle, in order.
    pub steps: Vec<StepAssessment>,
}

/// Where an entry stands in one step of a lifecycle, rule by rule.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepAssessment {
    /// The step.
    pub step_id: String,
    /// Short name of the step.
    pub slug: String,
    /// Whether every blocking rule of the step holds.
    pub requirements_satisfied: bool,
    /// Whether the step is complete.
    pub complete: bool,
    /// Whether an earlier step that is not complete keeps this one closed.
    pub locked: bool,
    /// Why the step counts as complete.
    pub completion_reason: Option<String>,
    /// The rules of the step.
    pub rules: Vec<RuleAssessment>,
}

/// What one rule says about an entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleAssessment {
    /// The rule.
    pub rule_id: String,
    /// Short name of the rule.
    pub slug: String,
    /// `Error`, `Warning` or `Advisory`.
    pub severity: String,
    /// What the rule asks for, in words.
    pub message: String,
    /// `Satisfied`, `Failed` or `Skipped`.
    pub outcome: String,
    /// Why the rule was skipped.
    pub skipped_reason: Option<String>,
    /// What a failed rule was checked against, when it was collected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Value>,
}

impl Client {
    /// Reads what a lifecycle last said about an entry of a card, rule by rule. Nothing is
    /// assessed by the call.
    pub async fn lifecycle_assessment(
        &self,
        card_id: &str,
        entry_id: &str,
        lifecycle_id: &str,
    ) -> Result<EntryAssessment, Error> {
        let segments = [
            "v1",
            "card-definitions",
            card_id,
            "entries",
            entry_id,
            "lifecycles",
            lifecycle_id,
        ];
        self.json(self.request(Method::GET, &segments)).await
    }

    /// Lists the lifecycles of a card that match `filter`, at most `max` of them.
    pub async fn list_lifecycles(
        &self,
        card_id: &str,
        filter: &LifecycleFilter,
        max: usize,
    ) -> Result<Vec<Lifecycle>, Error> {
        self.pages(
            &["v1", "card-definitions", card_id, "lifecycles"],
            filter,
            max,
        )
        .await
    }

    /// Reads one lifecycle.
    pub async fn lifecycle(&self, id: &str) -> Result<Lifecycle, Error> {
        self.json(self.request(Method::GET, &["v1", "lifecycles", id]))
            .await
    }

    /// Saves `definition` as a new lifecycle draft on a card. Nothing is assessed until it is
    /// activated.
    pub async fn create_lifecycle(
        &self,
        card_id: &str,
        definition: &Value,
    ) -> Result<Lifecycle, Error> {
        self.json(
            self.request(
                Method::POST,
                &["v1", "card-definitions", card_id, "lifecycles"],
            )
            .json(&NewLifecycle { definition }),
        )
        .await
    }

    /// Assesses `sample_size` entries of a card against `definition`. Saves nothing.
    pub async fn preview_lifecycle(
        &self,
        card_id: &str,
        definition: &Value,
        sample_size: u32,
    ) -> Result<LifecyclePreview, Error> {
        self.json(
            self.request(
                Method::POST,
                &["v1", "card-definitions", card_id, "lifecycles", "preview"],
            )
            .json(&PreviewRequest {
                definition,
                sample_size,
            }),
        )
        .await
    }

    /// Replaces the pending definition of a lifecycle, or discards it when `definition` is
    /// `None`. `etag` comes from the latest read of the lifecycle.
    pub async fn save_pending_lifecycle(
        &self,
        id: &str,
        etag: u32,
        definition: Option<&Value>,
    ) -> Result<Lifecycle, Error> {
        self.json(
            self.request(Method::PATCH, &["v1", "lifecycles", id])
                .header("If-Match", if_match(etag))
                .json(&PendingChanges {
                    pending_definition: definition,
                }),
        )
        .await
    }

    /// Deletes a lifecycle. Its data is cleaned up in the background. `etag` comes from the
    /// latest read of the lifecycle.
    pub async fn delete_lifecycle(&self, id: &str, etag: u32) -> Result<(), Error> {
        self.send(
            self.request(Method::DELETE, &["v1", "lifecycles", id])
                .header("If-Match", if_match(etag)),
        )
        .await
        .map(|_| ())
    }

    /// Activates the pending definition of a lifecycle. The existing entries are then assessed
    /// in the background: follow that with [`Client::lifecycle_initialization`].
    ///
    /// `etag` comes from the latest read of the lifecycle. `request_id` is a UUID the caller
    /// makes up: trying again with the same `etag` and `request_id` does not activate twice.
    pub async fn activate_lifecycle(
        &self,
        id: &str,
        etag: u32,
        request_id: &str,
    ) -> Result<Lifecycle, Error> {
        self.json(
            self.request(Method::POST, &["v1", "lifecycles", id, "activations"])
                .header("If-Match", if_match(etag))
                .json(&Activation { request_id }),
        )
        .await
    }

    /// Reads one activated revision of a lifecycle.
    pub async fn lifecycle_revision(
        &self,
        id: &str,
        revision: i64,
    ) -> Result<LifecycleRevision, Error> {
        self.json(self.request(
            Method::GET,
            &["v1", "lifecycles", id, "revisions", &revision.to_string()],
        ))
        .await
    }

    /// Reads how far the assessment of existing entries has come since the last activation.
    pub async fn lifecycle_initialization(
        &self,
        id: &str,
    ) -> Result<LifecycleInitialization, Error> {
        self.json(self.request(Method::GET, &["v1", "lifecycles", id, "initialization"]))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn if_match_etag_is_a_quoted_strong_entity_tag() {
        assert_eq!(if_match(7), "\"7\"");
    }
}

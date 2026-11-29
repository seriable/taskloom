//! Pure, redacted comparison of ordinary saved runs, including failed runs.
use serde::Serialize;

use super::TraceSnapshot;
use crate::ledger::Usage;
use crate::runtime::{
    state::fingerprint, RunState, RunStatus, RuntimeError, StopReason, ToolProgress,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunComparisonIssue {
    pub stage: String,
    pub code: String,
}

/// Generation accounting only, in each host's configured currency units.
/// Unknown attempts remain charged. This does not attribute tool/embedding bills.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunComparisonCost {
    pub limit_micros: Option<u64>,
    pub committed_micros: u64,
    pub in_flight_micros: u64,
    pub in_flight_attempts: u64,
    pub uncertain_micros: u64,
    pub uncertain_attempts: u64,
    pub denied: bool,
}

#[derive(Debug, Serialize)]
pub struct RunComparisonSide {
    pub state_sha256: String,
    pub run_id_sha256: String,
    pub revision: u64,
    pub status: RunStatus,
    pub stop_reason: StopReason,
    pub issues: Vec<RunComparisonIssue>,
    pub configuration_sha256: String,
    pub permissions_sha256: String,
    pub tools_sha256: String,
    pub initial_input_sha256: String,
    pub transcript_sha256: String,
    pub failure_detail_sha256: Option<String>,
    pub generation_cost: RunComparisonCost,
    pub usage: Usage,
    pub generation_usage_reported: bool,
    pub saved_observations_complete: bool,
    pub elapsed_ms: u64,
    pub steps: usize,
    pub tool_calls: usize,
    pub uncertain_tool_steps: usize,
}

#[derive(Debug, Serialize)]
pub struct RunComparison {
    pub version: u32,
    pub left: RunComparisonSide,
    pub right: RunComparisonSide,
    /// Field names are a fixed allowlist; values containing content are hashes.
    pub changed_fields: Vec<String>,
    pub first_message_difference: Option<usize>,
    pub first_event_difference: Option<usize>,
    pub first_tool_step_difference: Option<usize>,
}

fn side(state: &RunState) -> Result<RunComparisonSide, RuntimeError> {
    // Reject corrupt/unsupported checkpoints without exposing embedded values
    // from a validator's error string.
    let invalid = |_| {
        RuntimeError::Configuration("run comparison requires supported, structurally valid snapshots; inspect the saved checkpoint privately".into())
    };
    state.validate().map_err(invalid)?;
    let trace = TraceSnapshot::run("run-comparison-v1", state).map_err(invalid)?;
    let budget = &state.report.budget;
    Ok(RunComparisonSide {
        state_sha256: fingerprint(state)?,
        run_id_sha256: fingerprint(&state.report.run_id)?,
        revision: state.revision,
        status: state.status,
        stop_reason: state.report.stop_reason,
        issues: trace
            .issues
            .into_iter()
            .map(|i| RunComparisonIssue {
                stage: i.stage,
                code: i.code,
            })
            .collect(),
        configuration_sha256: fingerprint(&state.config)?,
        permissions_sha256: fingerprint(&(
            &state.config.policy,
            &state.config.approvals,
            &state.config.skill_binding,
        ))?,
        tools_sha256: fingerprint(&state.config.tools)?,
        initial_input_sha256: fingerprint(&&state.report.messages[..state.initial_message_count])?,
        transcript_sha256: fingerprint(&state.report.messages)?,
        failure_detail_sha256: state.report.detail.as_ref().map(fingerprint).transpose()?,
        generation_cost: RunComparisonCost {
            limit_micros: budget.limit_micros,
            committed_micros: budget.committed_micros,
            in_flight_micros: budget.in_flight_micros,
            in_flight_attempts: budget.in_flight_attempts,
            uncertain_micros: budget.uncertain_micros,
            uncertain_attempts: budget.uncertain_attempts,
            denied: budget.denial.is_some(),
        },
        usage: state.report.usage,
        generation_usage_reported: trace.metrics.generation_usage_reported,
        saved_observations_complete: trace.metrics.saved_run_observations_complete,
        elapsed_ms: state.report.elapsed_ms,
        steps: state.report.steps,
        tool_calls: state.report.tool_calls,
        uncertain_tool_steps: state
            .tool_steps
            .iter()
            .filter(|s| {
                matches!(
                    s.progress,
                    ToolProgress::Uncertain { .. } | ToolProgress::InFlight { .. }
                )
            })
            .count(),
    })
}

fn first_difference<T: Serialize>(left: &[T], right: &[T]) -> Result<Option<usize>, RuntimeError> {
    for index in 0..left.len().max(right.len()) {
        if left.get(index).map(fingerprint).transpose()?
            != right.get(index).map(fingerprint).transpose()?
        {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

/// Compare two validated snapshots without executing, acquiring ownership,
/// retrying, reconciling or changing either run. The host authorizes access.
/// Hash equality is not publisher authentication or semantic answer quality.
pub fn compare_runs(left: &RunState, right: &RunState) -> Result<RunComparison, RuntimeError> {
    let l = side(left)?;
    let r = side(right)?;
    let mut changed_fields = vec![];
    macro_rules! changed {
        ($($field:ident),* $(,)?) => { $(if l.$field != r.$field { changed_fields.push(stringify!($field).into()); })* };
    }
    changed!(
        state_sha256,
        run_id_sha256,
        revision,
        status,
        stop_reason,
        issues,
        configuration_sha256,
        permissions_sha256,
        tools_sha256,
        initial_input_sha256,
        transcript_sha256,
        failure_detail_sha256,
        generation_cost,
        usage,
        generation_usage_reported,
        saved_observations_complete,
        elapsed_ms,
        steps,
        tool_calls,
        uncertain_tool_steps
    );
    Ok(RunComparison {
        version: 1,
        left: l,
        right: r,
        changed_fields,
        first_message_difference: first_difference(&left.report.messages, &right.report.messages)?,
        first_event_difference: first_difference(&left.report.events, &right.report.events)?,
        first_tool_step_difference: first_difference(&left.tool_steps, &right.tool_steps)?,
    })
}

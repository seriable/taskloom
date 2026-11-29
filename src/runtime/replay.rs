//! Private, bounded runtime cassettes with durable before-dispatch intent.
//!
//! Recording delegates real cost reservations to the inner [`Model`]. Replay
//! uses only recorded boundary results: no live model or tool is retained.
//! Fresh replay runs use the original permission and approval *policies*, not
//! the original approval decisions. Changed code/input requires a new branch.
mod store;

use std::path::Path;
use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{
    ApprovalDecision, BudgetSnapshot, DurableAgent, Message, Model, ModelOutput, ModelRequest,
    RunBudget, RunConfig, RunState, RunStatus, RunStore, RuntimeError, StopReason, Tool, ToolCall,
    ToolContext, ToolDefinition, ToolError, ToolProgress, ToolRegistry, ToolResult,
};

const VERSION: u32 = 1;
const MAX_ENTRIES: usize = 4096;
const MAX_BYTES: u64 = 16 * 1024 * 1024;

fn invalid(message: &str) -> RuntimeError {
    RuntimeError::Conflict(format!("cassette: {message}"))
}
fn digest(value: &impl Serialize) -> Result<String, RuntimeError> {
    Ok(hex::encode(Sha256::digest(
        serde_json::to_vec(value).map_err(super::store::storage)?,
    )))
}
fn identity(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Host-selected code and provider/account identities. Hashes do not authenticate
/// an untrusted publisher; store cassettes as private, trusted application data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CassetteContract {
    pub source_sha256: String,
    pub provider_sha256: String,
    pub origin_run_id: String,
    pub config: RunConfig,
    pub initial_messages: Vec<Message>,
}
impl CassetteContract {
    pub fn for_run(
        source_sha256: String,
        provider_sha256: String,
        state: &RunState,
    ) -> Result<Self, RuntimeError> {
        state.validate()?;
        let contract = Self {
            source_sha256,
            provider_sha256,
            origin_run_id: state.report.run_id.clone(),
            config: state.config.clone(),
            initial_messages: state.report.messages[..state.initial_message_count].to_vec(),
        };
        contract.validate()?;
        Ok(contract)
    }
    fn validate(&self) -> Result<(), RuntimeError> {
        if !identity(&self.source_sha256)
            || !identity(&self.provider_sha256)
            || self.origin_run_id.trim().is_empty()
            || self.origin_run_id.len() > 512
            || self.config.context.is_some()
            || self.config.compressor_id.is_some()
            || self.config.skill_binding.is_some()
        {
            return Err(invalid(
                "invalid identity, or unsupported context/skill transformation in v1",
            ));
        }
        self.config.limits.validate()?;
        super::types::validate_history(&self.initial_messages)?;
        let mut tools = ToolRegistry::new();
        for definition in &self.config.tools {
            if !self.config.policy.permits(definition) {
                return Err(invalid("tool definition exceeds frozen grants"));
            }
            tools.register(DefinitionOnly(definition.clone()))?;
        }
        if self.config.model.trim().is_empty()
            || self.config.label.trim().is_empty()
            || !self.config.temperature.is_finite()
            || self.config.max_output_tokens == 0
        {
            return Err(invalid("invalid frozen model contract"));
        }
        Ok(())
    }
}

struct DefinitionOnly(ToolDefinition);
impl Tool for DefinitionOnly {
    fn definition(&self) -> ToolDefinition {
        self.0.clone()
    }
    fn execute<'a>(&'a self, _: Value, _: ToolContext) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async { Err(ToolError("definition validation only".into())) })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Boundary {
    Model {
        request: ModelRequest,
    },
    Tool {
        definition: ToolDefinition,
        call: ToolCall,
    },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
enum Outcome {
    /// Written and fsynced before dispatch. Crash/cancellation leaves this intact.
    Pending,
    Model {
        output: Box<ModelOutput>,
        budget_after: BudgetSnapshot,
    },
    Tool {
        output: Value,
    },
    /// A callback failure does not prove that an external effect did not occur.
    Failed {
        category: String,
    },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    sequence: usize,
    boundary: Boundary,
    outcome: Outcome,
}
impl Entry {
    fn known(&self) -> bool {
        match &self.outcome {
            Outcome::Model { budget_after, .. } => {
                budget_after.in_flight_attempts == 0
                    && budget_after.uncertain_attempts == 0
                    && budget_after.in_flight_micros == 0
                    && budget_after.uncertain_micros == 0
            }
            Outcome::Tool { .. } => true,
            _ => false,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Data {
    version: u32,
    contract: CassetteContract,
    entries: Vec<Entry>,
    /// Full private end state binds exact approval/effect history for inspection.
    sealed: Option<RunState>,
}
impl Data {
    fn transcript(&self) -> Result<Vec<Message>, RuntimeError> {
        let mut messages = self.contract.initial_messages.clone();
        for (index, entry) in self.entries.iter().enumerate() {
            if entry.sequence != index {
                return Err(invalid("invalid entry cursor"));
            }
            validate_boundary(&self.contract, &messages, &entry.boundary)?;
            match (&entry.boundary, &entry.outcome) {
                (
                    Boundary::Model { request },
                    Outcome::Model {
                        output,
                        budget_after,
                    },
                ) => {
                    if output.model != request.model
                        || budget_after.in_flight_attempts != 0
                        || budget_after.uncertain_attempts != 0
                        || budget_after.in_flight_micros != 0
                        || budget_after.uncertain_micros != 0
                        || budget_after.limit_micros != self.contract.config.limits.max_cost_micros
                    {
                        return Err(invalid("unknown model usage or changed serving model"));
                    }
                    output.turn.validate()?;
                    messages.push(Message::Assistant {
                        turn: output.turn.clone(),
                    });
                }
                (Boundary::Tool { call, .. }, Outcome::Tool { output }) => {
                    messages.push(Message::Tool {
                        result: ToolResult {
                            call_id: call.id.clone(),
                            output: output.clone(),
                            is_error: false,
                        },
                    })
                }
                _ => {
                    return Err(invalid(
                        "pending, failed, mismatched or unknown boundary; no automatic replay",
                    ))
                }
            }
        }
        Ok(messages)
    }
    fn validate(&self, require_sealed: bool) -> Result<(), RuntimeError> {
        self.contract.validate()?;
        if self.version != VERSION || self.entries.len() > MAX_ENTRIES {
            return Err(invalid("unsupported version or entry limit"));
        }
        // Unsealed files may contain exactly one final unknown intent. Earlier
        // boundaries must remain a valid linear history.
        let complete = self.entries.iter().take_while(|e| e.known()).count();
        if self.entries.len() > complete + 1 {
            return Err(invalid("entries after unknown outcome"));
        }
        let prefix = Data {
            entries: self.entries[..complete].to_vec(),
            sealed: None,
            ..self.clone()
        };
        let messages = prefix.transcript()?;
        if let Some(entry) = self.entries.get(complete) {
            if entry.sequence != complete {
                return Err(invalid("invalid pending cursor"));
            }
            validate_boundary(&self.contract, &messages, &entry.boundary)?;
        }
        if require_sealed && self.sealed.is_none() {
            return Err(invalid("cassette is not sealed"));
        }
        if let Some(end) = &self.sealed {
            end.validate()?;
            if complete != self.entries.len() || end.report.run_id != self.contract.origin_run_id
                || end.config != self.contract.config || end.status != RunStatus::Finished
                || end.report.stop_reason != StopReason::Completed || end.report.messages != messages
                || end.initial_message_count != self.contract.initial_messages.len()
                || end.report.budget.uncertain_attempts != 0 || end.report.budget.in_flight_attempts != 0
                || end.report.budget.uncertain_micros != 0 || end.report.budget.in_flight_micros != 0
                || end.tool_steps.iter().any(|step| !matches!(&step.progress, ToolProgress::Complete { result } if !result.is_error))
            { return Err(invalid("end state is incomplete, uncertain or differs from boundary history")); }
            super::types::validate_history(&messages)?;
        }
        Ok(())
    }
}
fn validate_boundary(
    contract: &CassetteContract,
    messages: &[Message],
    boundary: &Boundary,
) -> Result<(), RuntimeError> {
    match boundary {
        Boundary::Model { request } => {
            super::types::validate_history(messages)?;
            if request.model != contract.config.model
                || request.label != contract.config.label
                || request.temperature != contract.config.temperature
                || request.max_output_tokens != contract.config.max_output_tokens
                || request.messages != messages
                || request.tools != contract.config.tools
            {
                return Err(invalid("model input/definition/grants divergence"));
            }
        }
        Boundary::Tool { definition, call } => {
            if !contract.config.policy.permits(definition)
                || !contract.config.tools.contains(definition)
            {
                return Err(invalid("tool definition or grants divergence"));
            }
            let pending = super::types::pending_calls(messages)?;
            let original = messages.iter().rev().find_map(|message| match message {
                Message::Assistant { turn } => turn.tool_calls.iter().find(|c| c.id == call.id),
                _ => None,
            });
            if !pending.contains(&call.id) || original != Some(call) || call.name != definition.name
            {
                return Err(invalid("tool input/correlation divergence"));
            }
        }
    }
    Ok(())
}

/// Exclusive recorder. Its OS lock lives as long as any wrapper clone exists.
#[derive(Clone)]
pub struct CassetteRecorder {
    inner: Arc<store::Writer>,
}
impl CassetteRecorder {
    pub fn create(
        path: impl AsRef<Path>,
        contract: CassetteContract,
    ) -> Result<Self, RuntimeError> {
        contract.validate()?;
        Ok(Self {
            inner: Arc::new(store::Writer::create(
                path.as_ref(),
                Data {
                    version: VERSION,
                    contract,
                    entries: vec![],
                    sealed: None,
                },
            )?),
        })
    }
    /// Continue recording after an approval pause in another process. Unknown
    /// outcomes are never cleared; they refuse this constructor.
    pub fn open(path: impl AsRef<Path>, expected: &CassetteContract) -> Result<Self, RuntimeError> {
        Ok(Self {
            inner: Arc::new(store::Writer::open(path.as_ref(), expected)?),
        })
    }
    pub fn model<'a>(&self, inner: &'a dyn Model) -> RecordingModel<'a> {
        RecordingModel {
            inner,
            recorder: self.clone(),
        }
    }
    pub fn tool<T: Tool>(&self, inner: T) -> RecordingTool<T> {
        RecordingTool {
            inner,
            recorder: self.clone(),
        }
    }
    pub fn seal(&self, completed: &RunState) -> Result<(), RuntimeError> {
        self.inner.seal(completed)
    }
    pub fn snapshot(&self) -> Result<CassetteSnapshot, RuntimeError> {
        self.inner.snapshot()
    }
}
pub struct RecordingModel<'a> {
    inner: &'a dyn Model,
    recorder: CassetteRecorder,
}
impl Model for RecordingModel<'_> {
    fn generate<'a>(
        &'a self,
        request: &'a ModelRequest,
        budget: &'a RunBudget,
    ) -> BoxFuture<'a, Result<ModelOutput, RuntimeError>> {
        Box::pin(async move {
            let index = self.recorder.inner.begin(
                Boundary::Model {
                    request: request.clone(),
                },
                None,
            )?;
            // Only the real inner adapter reserves/settles paid attempts. A
            // cancelled future leaves its fsynced Pending intent and budget.
            let result = self.inner.generate(request, budget).await;
            let outcome = match &result {
                Ok(output) => Outcome::Model {
                    output: Box::new(output.clone()),
                    budget_after: budget.snapshot(),
                },
                Err(_) => Outcome::Failed {
                    category: "model_outcome_or_usage_unknown".into(),
                },
            };
            self.recorder.inner.complete(index, outcome)?;
            result
        })
    }
}
pub struct RecordingTool<T> {
    inner: T,
    recorder: CassetteRecorder,
}
impl<T: Tool> Tool for RecordingTool<T> {
    fn definition(&self) -> ToolDefinition {
        self.inner.definition()
    }
    fn execute<'a>(
        &'a self,
        arguments: Value,
        context: ToolContext,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async move {
            let boundary = Boundary::Tool {
                definition: self.inner.definition(),
                call: ToolCall {
                    id: context.call_id.clone(),
                    name: self.inner.definition().name,
                    arguments: arguments.clone(),
                },
            };
            let index = self
                .recorder
                .inner
                .begin(boundary, Some(&context.run_id))
                .map_err(|e| ToolError(e.to_string()))?;
            let result = self.inner.execute(arguments, context).await;
            let outcome = match &result {
                Ok(output) => Outcome::Tool {
                    output: output.clone(),
                },
                Err(_) => Outcome::Failed {
                    category: "tool_outcome_unknown".into(),
                },
            };
            self.recorder
                .inner
                .complete(index, outcome)
                .map_err(|e| ToolError(e.to_string()))?;
            result
        })
    }
}

/// A validated private artifact. Summary/diff expose hashes and counts; full
/// snapshots can contain prompts, tool output and opaque provider state.
#[derive(Clone)]
pub struct CassetteSnapshot {
    data: Data,
    sha256: String,
}
#[derive(Debug, Serialize)]
pub struct CassetteSummary {
    pub version: u32,
    pub sha256: String,
    pub sealed: bool,
    pub boundaries: usize,
    pub model_boundaries: usize,
    pub tool_boundaries: usize,
    pub unknown_boundaries: usize,
    pub source_sha256: String,
    pub provider_sha256: String,
}
impl CassetteSnapshot {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, RuntimeError> {
        store::load(path.as_ref())
    }
    pub fn contract(&self) -> &CassetteContract {
        &self.data.contract
    }
    pub fn summary(&self) -> CassetteSummary {
        CassetteSummary {
            version: VERSION,
            sha256: self.sha256.clone(),
            sealed: self.data.sealed.is_some(),
            boundaries: self.data.entries.len(),
            model_boundaries: self
                .data
                .entries
                .iter()
                .filter(|e| matches!(e.boundary, Boundary::Model { .. }))
                .count(),
            tool_boundaries: self
                .data
                .entries
                .iter()
                .filter(|e| matches!(e.boundary, Boundary::Tool { .. }))
                .count(),
            unknown_boundaries: self.data.entries.iter().filter(|e| !e.known()).count(),
            source_sha256: self.data.contract.source_sha256.clone(),
            provider_sha256: self.data.contract.provider_sha256.clone(),
        }
    }
    pub fn replay(
        &self,
        source_sha256: &str,
        provider_sha256: &str,
        new_run_id: &str,
    ) -> Result<ReplaySession, RuntimeError> {
        self.data.validate(true)?;
        if source_sha256 != self.data.contract.source_sha256
            || provider_sha256 != self.data.contract.provider_sha256
        {
            return Err(invalid(
                "source/provider identity divergence; create a new branch",
            ));
        }
        new_id(new_run_id, &self.data.contract.origin_run_id)?;
        Ok(ReplaySession {
            snapshot: self.clone(),
            run_id: new_run_id.into(),
            cursor: Arc::new(Mutex::new(0)),
        })
    }
    /// Plan a fresh run, without copying grants, tools, approvals, old results or
    /// cursor. The supplied current host DurableAgent owns the new execution.
    pub fn branch(
        &self,
        new_run_id: &str,
        new_messages: Vec<Message>,
        source_sha256: &str,
    ) -> Result<BranchPlan, RuntimeError> {
        self.data.validate(true)?;
        new_id(new_run_id, &self.data.contract.origin_run_id)?;
        if !identity(source_sha256) {
            return Err(invalid("branch source identity must be SHA-256"));
        }
        super::types::validate_history(&new_messages)?;
        if new_messages
            .iter()
            .any(|m| matches!(m, Message::Assistant { .. } | Message::Tool { .. }))
        {
            return Err(invalid("new branch accepts fresh system/user input only"));
        }
        Ok(BranchPlan {
            origin_cassette_sha256: self.sha256.clone(),
            source_sha256: source_sha256.into(),
            new_run_id: new_run_id.into(),
            messages: new_messages,
        })
    }
    pub fn compare(&self, other: &Self) -> Result<Vec<CassetteDifference>, RuntimeError> {
        let mut differences = vec![];
        for (field, left, right) in [
            (
                "source",
                digest(&self.data.contract.source_sha256)?,
                digest(&other.data.contract.source_sha256)?,
            ),
            (
                "provider",
                digest(&self.data.contract.provider_sha256)?,
                digest(&other.data.contract.provider_sha256)?,
            ),
            (
                "configuration_and_grants",
                digest(&self.data.contract.config)?,
                digest(&other.data.contract.config)?,
            ),
            (
                "initial_input",
                digest(&self.data.contract.initial_messages)?,
                digest(&other.data.contract.initial_messages)?,
            ),
        ] {
            if left != right {
                differences.push(CassetteDifference {
                    sequence: None,
                    field: field.into(),
                    left_sha256: Some(left),
                    right_sha256: Some(right),
                });
            }
        }
        for index in 0..self.data.entries.len().max(other.data.entries.len()) {
            let left = self.data.entries.get(index).map(digest).transpose()?;
            let right = other.data.entries.get(index).map(digest).transpose()?;
            if left != right {
                differences.push(CassetteDifference {
                    sequence: Some(index),
                    field: "boundary_input_or_outcome".into(),
                    left_sha256: left,
                    right_sha256: right,
                });
            }
        }
        Ok(differences)
    }
}
fn new_id(id: &str, original: &str) -> Result<(), RuntimeError> {
    if id.trim().is_empty() || id.len() > 512 || id == original {
        return Err(invalid("a distinct, nonempty new run ID is required"));
    }
    Ok(())
}
#[derive(Debug, Serialize)]
pub struct CassetteDifference {
    pub sequence: Option<usize>,
    pub field: String,
    pub left_sha256: Option<String>,
    pub right_sha256: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct BranchPlan {
    origin_cassette_sha256: String,
    source_sha256: String,
    new_run_id: String,
    messages: Vec<Message>,
}
impl BranchPlan {
    pub async fn create(
        &self,
        current_host: &DurableAgent<'_, '_>,
    ) -> Result<RunState, RuntimeError> {
        current_host
            .create(&self.new_run_id, self.messages.clone())
            .await
    }
}

/// A fresh durable replay run. Only exact recorded model/tool boundaries are
/// available. Tools requiring approval under the frozen policy still require
/// fresh approval tickets; no old decision is inherited.
#[derive(Clone)]
pub struct ReplaySession {
    snapshot: CassetteSnapshot,
    run_id: String,
    cursor: Arc<Mutex<usize>>,
}
impl ReplaySession {
    fn config(&self) -> RunConfig {
        let mut config = self.snapshot.data.contract.config.clone();
        config.label = format!("cassette-replay-v1:{}", self.snapshot.sha256);
        config
    }
    fn advance(
        &self,
        mut boundary: Boundary,
        context: Option<&ToolContext>,
    ) -> Result<Outcome, RuntimeError> {
        let mut cursor = self
            .cursor
            .lock()
            .map_err(|_| invalid("replay cursor poisoned"))?;
        if let Boundary::Model { request } = &mut boundary {
            if request.label != self.config().label {
                return Err(invalid("replay mode label changed"));
            }
            request.label = self.snapshot.data.contract.config.label.clone();
        }
        if context.is_some_and(|c| c.run_id != self.run_id) {
            return Err(invalid("replay run context changed"));
        }
        let entry = self
            .snapshot
            .data
            .entries
            .get(*cursor)
            .ok_or_else(|| invalid("extra boundary beyond sealed cursor"))?;
        if entry.boundary != boundary {
            return Err(invalid("boundary divergence; no live fallback"));
        }
        let outcome = entry.outcome.clone();
        *cursor += 1;
        Ok(outcome)
    }
    fn restore_cursor(&self, state: &RunState) -> Result<(), RuntimeError> {
        state.validate()?;
        if state.report.run_id != self.run_id
            || state.config != self.config()
            || state.initial_message_count != self.snapshot.data.contract.initial_messages.len()
        {
            return Err(invalid("saved replay contract changed"));
        }
        let count = state
            .report
            .messages
            .len()
            .checked_sub(state.initial_message_count)
            .ok_or_else(|| invalid("invalid replay input boundary"))?;
        if count > self.snapshot.data.entries.len() {
            return Err(invalid("saved replay cursor beyond cassette"));
        }
        let prefix = Data {
            entries: self.snapshot.data.entries[..count].to_vec(),
            sealed: None,
            ..self.snapshot.data.clone()
        };
        if prefix.transcript()? != state.report.messages {
            return Err(invalid("saved replay history divergence"));
        }
        *self
            .cursor
            .lock()
            .map_err(|_| invalid("replay cursor poisoned"))? = count;
        Ok(())
    }
    async fn run(
        &self,
        store: &dyn RunStore,
        decision: Option<(&str, ApprovalDecision)>,
        start: bool,
    ) -> Result<RunState, RuntimeError> {
        let config = self.config();
        let model = ReplayModel(self.clone());
        let mut tools = ToolRegistry::new();
        for definition in &config.tools {
            tools.register(ReplayTool {
                definition: definition.clone(),
                session: self.clone(),
            })?;
        }
        let mut agent = super::AgentLoop::new(&model, &tools, &config.model)
            .with_label(&config.label)
            .with_policy(config.policy.clone())
            .with_limits(config.limits.clone())
            .with_temperature(config.temperature)
            .with_output_tokens(config.max_output_tokens);
        if let Some(output) = &config.output_policy {
            agent = agent.with_output_policy(output.clone());
        }
        let durable = DurableAgent::new(&agent, store).with_approvals(config.approvals.clone());
        let result = if start {
            if store.inspect(&self.run_id).await?.is_some() {
                return Err(invalid("replay requires an unused new run ID"));
            }
            *self
                .cursor
                .lock()
                .map_err(|_| invalid("replay cursor poisoned"))? = 0;
            durable
                .start(
                    &self.run_id,
                    self.snapshot.data.contract.initial_messages.clone(),
                )
                .await?
        } else {
            let state = store
                .inspect(&self.run_id)
                .await?
                .ok_or_else(|| invalid("replay run does not exist"))?;
            self.restore_cursor(&state)?;
            if let Some((ticket, decision)) = decision {
                durable.decide(&self.run_id, ticket, decision).await?
            } else {
                durable.resume(&self.run_id).await?
            }
        };
        if result.report.stop_reason == StopReason::Completed
            && result.status == RunStatus::Finished
            && (*self
                .cursor
                .lock()
                .map_err(|_| invalid("replay cursor poisoned"))?
                != self.snapshot.data.entries.len()
                || result.report.messages
                    != self.snapshot.data.sealed.as_ref().unwrap().report.messages)
        {
            return Err(invalid(
                "completed replay did not consume exact sealed transcript",
            ));
        }
        Ok(result)
    }
    pub async fn start(&self, store: &dyn RunStore) -> Result<RunState, RuntimeError> {
        self.run(store, None, true).await
    }
    pub async fn resume(&self, store: &dyn RunStore) -> Result<RunState, RuntimeError> {
        self.run(store, None, false).await
    }
    pub async fn decide(
        &self,
        store: &dyn RunStore,
        ticket: &str,
        decision: ApprovalDecision,
    ) -> Result<RunState, RuntimeError> {
        self.run(store, Some((ticket, decision)), false).await
    }
    pub fn consumed_boundaries(&self) -> Result<usize, RuntimeError> {
        Ok(*self
            .cursor
            .lock()
            .map_err(|_| invalid("replay cursor poisoned"))?)
    }
}
struct ReplayModel(ReplaySession);
impl Model for ReplayModel {
    fn generate<'a>(
        &'a self,
        request: &'a ModelRequest,
        budget: &'a RunBudget,
    ) -> BoxFuture<'a, Result<ModelOutput, RuntimeError>> {
        Box::pin(async move {
            let reservation = budget.reserve_before_dispatch(0).await?;
            let outcome = self.0.advance(
                Boundary::Model {
                    request: request.clone(),
                },
                None,
            )?;
            reservation.settle(0);
            match outcome {
                Outcome::Model { output, .. } => Ok(*output),
                _ => Err(invalid("recorded boundary is not a known model result")),
            }
        })
    }
}
struct ReplayTool {
    definition: ToolDefinition,
    session: ReplaySession,
}
impl Tool for ReplayTool {
    fn definition(&self) -> ToolDefinition {
        self.definition.clone()
    }
    fn execute<'a>(
        &'a self,
        arguments: Value,
        context: ToolContext,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async move {
            let boundary = Boundary::Tool {
                definition: self.definition.clone(),
                call: ToolCall {
                    id: context.call_id.clone(),
                    name: self.definition.name.clone(),
                    arguments,
                },
            };
            match self
                .session
                .advance(boundary, Some(&context))
                .map_err(|e| ToolError(e.to_string()))?
            {
                Outcome::Tool { output } => Ok(output),
                _ => Err(ToolError("cassette: unknown recorded tool outcome".into())),
            }
        })
    }
}

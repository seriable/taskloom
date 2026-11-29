//! Bounded native wire streams. A partial stream never becomes a final answer.
use super::*;
use futures_util::StreamExt;
use std::collections::{BTreeMap, BTreeSet};

const MAX_STREAM: usize = 4 * 1024 * 1024;
fn invalid() -> ModelError {
    ModelError::schema_mismatch("invalid or incomplete native stream; usage may be unknown")
}

impl NativeProvider {
    pub(super) async fn post_stream(
        &self,
        model: &str,
        mut body: Value,
        options: Streaming<'_>,
    ) -> Result<Value, ModelError> {
        let mut url = self.url(model)?;
        match self.protocol {
            NativeProtocol::Responses => body["stream"] = json!(true),
            NativeProtocol::Azure => {
                body["stream"] = json!(true);
                body["stream_options"] = json!({"include_usage":true});
            }
            NativeProtocol::Gemini | NativeProtocol::Vertex => {
                let path = url
                    .path()
                    .strip_suffix(":generateContent")
                    .ok_or_else(invalid)?
                    .to_owned();
                url.set_path(&format!("{path}:streamGenerateContent"));
                url.set_query(Some("alt=sse"));
            }
            NativeProtocol::Bedrock => {
                let path = url
                    .path()
                    .strip_suffix("/converse")
                    .ok_or_else(invalid)?
                    .to_owned();
                url.set_path(&format!("{path}/converse-stream"));
            }
        }
        let bytes = serde_json::to_vec(&body).map_err(|_| invalid())?;
        if bytes.len() > 2 * 1024 * 1024 {
            return Err(ModelError::misconfigured("native request exceeds 2 MiB"));
        }
        let response = self
            .authorized_request(url, &bytes)
            .await?
            .body(bytes)
            .send()
            .await
            .map_err(|e| ModelError::from_transport_error(&e, "native stream transport failed"))?;
        if !response.status().is_success() {
            return Err(ModelError::from_http_status(
                response.status().as_u16(),
                "",
                format!("native stream HTTP {}", response.status().as_u16()),
            ));
        }
        let mime = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let binary = self.protocol == NativeProtocol::Bedrock;
        if mime
            != if binary {
                "application/vnd.amazon.eventstream"
            } else {
                "text/event-stream"
            }
        {
            return Err(invalid());
        }
        let mut state = Accumulator::new(self.protocol);
        let mut stream = response.bytes_stream();
        let mut buffer = Vec::new();
        let mut total = 0usize;
        let result: Result<(), ModelError> = async {
            loop {
                let next = match options.idle_timeout {
                    Some(limit) => tokio::time::timeout(limit, stream.next())
                        .await
                        .map_err(|_| ModelError::transient(None, "native stream idle timeout"))?,
                    None => stream.next().await,
                };
                let Some(chunk) = next else {
                    break;
                };
                let chunk = chunk.map_err(|e| {
                    ModelError::from_transport_error(&e, "native stream interrupted")
                })?;
                total = total.saturating_add(chunk.len());
                if total > MAX_STREAM {
                    return Err(invalid());
                }
                buffer.extend_from_slice(&chunk);
                let mut consumed = 0;
                if binary {
                    while let Some((event, value, used)) = binary_event(&buffer[consumed..])? {
                        state.event(Some(&event), value, options.on_delta)?;
                        consumed += used;
                    }
                } else {
                    // Normalize line endings only after a complete UTF-8 line.
                    while let Some(position) = buffer[consumed..].iter().position(|v| *v == b'\n') {
                        let end = consumed + position + 1;
                        let line = std::str::from_utf8(&buffer[consumed..end])
                            .map_err(|_| invalid())?
                            .trim_end_matches(['\r', '\n']);
                        state.line(line, options.on_delta)?;
                        consumed = end;
                    }
                }
                buffer.drain(..consumed);
            }
            if !buffer.is_empty() {
                return Err(invalid());
            }
            if !binary && (!state.data.is_empty() || state.event_name.is_some()) {
                return Err(invalid());
            }
            state.finish()
        }
        .await;
        if let Err(error) = result {
            // Interim counters do not bound the final bill after a disconnect.
            // Only terminal usage may release the durable reservation.
            if state.usage_final && (self.protocol != NativeProtocol::Azure || state.done) {
                state.restore_final_usage();
                state.value["native_stream_invalid"] = json!(true);
                return Ok(state.value);
            }
            return Err(error);
        }
        Ok(state.value)
    }
}

struct Accumulator {
    protocol: NativeProtocol,
    value: Value,
    text: String,
    data: String,
    event_name: Option<String>,
    done: bool,
    stopped: bool,
    usage_final: bool,
    terminal_usage: Option<Value>,
    calls: BTreeMap<u64, Value>,
    parts: Vec<Value>,
    blocks: BTreeMap<u64, Value>,
    seen_blocks: BTreeSet<u64>,
}
impl Accumulator {
    fn new(protocol: NativeProtocol) -> Self {
        Self {
            protocol,
            value: json!({}),
            text: String::new(),
            data: String::new(),
            event_name: None,
            done: false,
            stopped: false,
            usage_final: false,
            terminal_usage: None,
            calls: BTreeMap::new(),
            parts: vec![],
            blocks: BTreeMap::new(),
            seen_blocks: BTreeSet::new(),
        }
    }
    fn line(
        &mut self,
        line: &str,
        delta: Option<&(dyn Fn(&str) + Send + Sync)>,
    ) -> Result<(), ModelError> {
        if line.is_empty() {
            let data = std::mem::take(&mut self.data);
            let name = self.event_name.take();
            if data.is_empty() {
                return Ok(());
            }
            if data == "[DONE]" {
                if self.protocol != NativeProtocol::Azure || self.done {
                    return Err(invalid());
                }
                self.done = true;
                return Ok(());
            }
            let value = serde_json::from_str(&data).map_err(|_| invalid())?;
            return self.event(name.as_deref(), value, delta);
        }
        if line.starts_with(':') {
            return Ok(());
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "data" => {
                if !self.data.is_empty() {
                    self.data.push('\n');
                }
                self.data.push_str(value);
            }
            "event" => self.event_name = Some(value.into()),
            _ => {}
        }
        Ok(())
    }
    fn emit(&mut self, text: &str, delta: Option<&(dyn Fn(&str) + Send + Sync)>) {
        self.text.push_str(text);
        if let Some(callback) = delta {
            callback(text);
        }
    }
    fn seal_usage(&mut self) -> Result<(), ModelError> {
        let key = if matches!(
            self.protocol,
            NativeProtocol::Gemini | NativeProtocol::Vertex
        ) {
            "usageMetadata"
        } else {
            "usage"
        };
        if let Some(usage) = self.value.get(key) {
            if self
                .terminal_usage
                .as_ref()
                .is_some_and(|saved| saved != usage)
            {
                return Err(invalid());
            }
            self.terminal_usage = Some(usage.clone());
            self.usage_final = true;
        }
        Ok(())
    }
    fn restore_final_usage(&mut self) {
        let key = if matches!(
            self.protocol,
            NativeProtocol::Gemini | NativeProtocol::Vertex
        ) {
            "usageMetadata"
        } else {
            "usage"
        };
        if let Some(usage) = &self.terminal_usage {
            self.value[key] = usage.clone();
        }
    }
    fn event(
        &mut self,
        name: Option<&str>,
        value: Value,
        delta: Option<&(dyn Fn(&str) + Send + Sync)>,
    ) -> Result<(), ModelError> {
        if self.done {
            return Err(invalid());
        }
        match self.protocol {
            NativeProtocol::Responses => {
                let kind = value
                    .get("type")
                    .and_then(Value::as_str)
                    .ok_or_else(invalid)?;
                if name.is_some_and(|n| n != kind) {
                    return Err(invalid());
                }
                match kind {
                    "response.output_text.delta" => self.emit(
                        value
                            .get("delta")
                            .and_then(Value::as_str)
                            .ok_or_else(invalid)?,
                        delta,
                    ),
                    "response.completed" | "response.incomplete" | "response.failed" => {
                        self.value = value
                            .get("response")
                            .filter(|v| v.is_object())
                            .ok_or_else(invalid)?
                            .clone();
                        self.done = true;
                        self.seal_usage()?;
                    }
                    "error" => return Err(invalid()),
                    // Known lifecycle events are provisional; only the final
                    // response's items may become a tool call or continuation.
                    "response.created"
                    | "response.in_progress"
                    | "response.queued"
                    | "response.output_item.added"
                    | "response.output_item.done"
                    | "response.content_part.added"
                    | "response.content_part.done"
                    | "response.output_text.done"
                    | "response.refusal.delta"
                    | "response.refusal.done"
                    | "response.function_call_arguments.delta"
                    | "response.function_call_arguments.done"
                    | "response.reasoning_summary_part.added"
                    | "response.reasoning_summary_part.done"
                    | "response.reasoning_summary_text.delta"
                    | "response.reasoning_summary_text.done"
                    | "response.reasoning_text.delta"
                    | "response.reasoning_text.done" => {}
                    _ => return Err(invalid()),
                }
            }
            NativeProtocol::Gemini | NativeProtocol::Vertex => {
                if let Some(usage) = value.get("usageMetadata") {
                    self.value["usageMetadata"] = usage.clone();
                }
                if let Some(feedback) = value.get("promptFeedback") {
                    self.value["promptFeedback"] = feedback.clone();
                }
                let candidates = value
                    .get("candidates")
                    .and_then(Value::as_array)
                    .ok_or_else(invalid)?;
                if candidates.is_empty() && value.get("usageMetadata").is_some() {
                    if !self.stopped {
                        return Err(invalid());
                    }
                    self.seal_usage()?;
                    return Ok(());
                }
                if candidates.len() != 1
                    || candidates[0]
                        .get("index")
                        .is_some_and(|v| v.as_u64() != Some(0))
                    || self.stopped
                {
                    return Err(invalid());
                }
                let candidate = &candidates[0];
                if let Some(content) = candidate.get("content") {
                    if content.get("role").and_then(Value::as_str) != Some("model") {
                        return Err(invalid());
                    }
                    for part in content
                        .get("parts")
                        .and_then(Value::as_array)
                        .ok_or_else(invalid)?
                    {
                        if part.get("thought").and_then(Value::as_bool) != Some(true) {
                            if let Some(text) = part.get("text").and_then(Value::as_str) {
                                self.emit(text, delta);
                            }
                        }
                        self.parts.push(part.clone());
                    }
                }
                if let Some(reason) = candidate.get("finishReason") {
                    self.value["finishReason"] = reason.clone();
                    self.stopped = true;
                    if value.get("usageMetadata").is_some() {
                        self.seal_usage()?;
                    }
                }
            }
            NativeProtocol::Azure => {
                if let Some(usage) = value.get("usage").filter(|v| !v.is_null()) {
                    self.value["usage"] = usage.clone();
                }
                let choices = value
                    .get("choices")
                    .and_then(Value::as_array)
                    .ok_or_else(invalid)?;
                if choices.is_empty() && value.get("usage").is_some() {
                    if !self.stopped {
                        return Err(invalid());
                    }
                    if !value.get("usage").is_some_and(Value::is_object) {
                        return Err(invalid());
                    }
                    self.seal_usage()?;
                    return Ok(());
                }
                if choices.len() != 1
                    || choices[0].get("index").and_then(Value::as_u64) != Some(0)
                    || self.stopped
                {
                    return Err(invalid());
                }
                let choice = &choices[0];
                let change = choice
                    .get("delta")
                    .and_then(Value::as_object)
                    .ok_or_else(invalid)?;
                if change
                    .keys()
                    .any(|k| !matches!(k.as_str(), "role" | "content" | "tool_calls" | "refusal"))
                    || change
                        .get("role")
                        .is_some_and(|v| v.as_str() != Some("assistant"))
                {
                    return Err(invalid());
                }
                if let Some(text) = change.get("content").filter(|v| !v.is_null()) {
                    self.emit(text.as_str().ok_or_else(invalid)?, delta);
                }
                if change
                    .get("refusal")
                    .is_some_and(|v| !v.is_null() && v.as_str() != Some(""))
                {
                    self.value["refusal"] = json!("model refusal");
                }
                if let Some(calls) = change.get("tool_calls") {
                    for call in calls.as_array().ok_or_else(invalid)? {
                        let index = call
                            .get("index")
                            .and_then(Value::as_u64)
                            .filter(|v| *v < 128)
                            .ok_or_else(invalid)?;
                        let entry=self.calls.entry(index).or_insert_with(||json!({"id":"","type":"function","function":{"name":"","arguments":""}}));
                        if call
                            .get("type")
                            .is_some_and(|v| v.as_str() != Some("function"))
                        {
                            return Err(invalid());
                        }
                        for (source, target) in [
                            ("/id", "/id"),
                            ("/function/name", "/function/name"),
                            ("/function/arguments", "/function/arguments"),
                        ] {
                            if let Some(part) = call.pointer(source) {
                                let text = part.as_str().ok_or_else(invalid)?;
                                let old =
                                    entry.pointer(target).and_then(Value::as_str).unwrap_or("");
                                *entry.pointer_mut(target).unwrap() = json!(format!("{old}{text}"));
                            }
                        }
                    }
                }
                if let Some(reason) = choice.get("finish_reason").filter(|v| !v.is_null()) {
                    self.value["finish_reason"] = reason.clone();
                    self.stopped = true;
                }
            }
            NativeProtocol::Bedrock => self.bedrock(name.ok_or_else(invalid)?, value, delta)?,
        }
        Ok(())
    }
    fn bedrock(
        &mut self,
        event: &str,
        value: Value,
        delta: Option<&(dyn Fn(&str) + Send + Sync)>,
    ) -> Result<(), ModelError> {
        match event {
            "messageStart" if self.value.get("role").is_none() => {
                if value.get("role").and_then(Value::as_str) != Some("assistant") {
                    return Err(invalid());
                }
                self.value["role"] = json!("assistant");
            }
            "contentBlockStart" if !self.stopped && self.value.get("role").is_some() => {
                let i = value
                    .get("contentBlockIndex")
                    .and_then(Value::as_u64)
                    .filter(|v| *v < 128)
                    .ok_or_else(invalid)?;
                if !self.seen_blocks.insert(i) {
                    return Err(invalid());
                }
                let start = value.get("start").ok_or_else(invalid)?;
                if let Some(tool) = start.get("toolUse") {
                    self.blocks.insert(i,json!({"toolUse":{"toolUseId":tool["toolUseId"],"name":tool["name"],"input":""}}));
                } else if start.as_object().is_some_and(|v| v.is_empty()) {
                    self.blocks.insert(i, json!({"text":""}));
                } else {
                    return Err(invalid());
                }
            }
            "contentBlockDelta" if !self.stopped && self.value.get("role").is_some() => {
                let i = value
                    .get("contentBlockIndex")
                    .and_then(Value::as_u64)
                    .filter(|v| *v < 128)
                    .ok_or_else(invalid)?;
                let change = value
                    .get("delta")
                    .and_then(Value::as_object)
                    .filter(|v| v.len() == 1)
                    .ok_or_else(invalid)?;
                if let Some(text) = change.get("text") {
                    let text = text.as_str().ok_or_else(invalid)?;
                    if !self.blocks.contains_key(&i) && !self.seen_blocks.insert(i) {
                        return Err(invalid());
                    }
                    let entry = self.blocks.entry(i).or_insert_with(|| json!({"text":""}));
                    let old = entry
                        .get("text")
                        .and_then(Value::as_str)
                        .ok_or_else(invalid)?;
                    entry["text"] = json!(format!("{old}{text}"));
                    self.emit(text, delta);
                } else if let Some(tool) = change.get("toolUse") {
                    let entry = self.blocks.get_mut(&i).ok_or_else(invalid)?;
                    let old = entry
                        .pointer("/toolUse/input")
                        .and_then(Value::as_str)
                        .ok_or_else(invalid)?;
                    entry["toolUse"]["input"] = json!(format!(
                        "{old}{}",
                        tool.get("input")
                            .and_then(Value::as_str)
                            .ok_or_else(invalid)?
                    ));
                } else {
                    return Err(invalid());
                }
            }
            "contentBlockStop" if !self.stopped && self.value.get("role").is_some() => {
                let i = value
                    .get("contentBlockIndex")
                    .and_then(Value::as_u64)
                    .ok_or_else(invalid)?;
                let mut block = self.blocks.remove(&i).ok_or_else(invalid)?;
                if let Some(input) = block.pointer("/toolUse/input") {
                    block["toolUse"]["input"] =
                        serde_json::from_str(input.as_str().ok_or_else(invalid)?)
                            .map_err(|_| invalid())?;
                }
                self.parts.push(block);
            }
            "messageStop"
                if !self.stopped && self.blocks.is_empty() && self.value.get("role").is_some() =>
            {
                self.stopped = true;
                self.value["stopReason"] = value["stopReason"].clone();
            }
            "metadata" if self.stopped => {
                self.value["usage"] = value.get("usage").ok_or_else(invalid)?.clone();
                self.done = true;
                self.seal_usage()?;
            }
            _ => return Err(invalid()),
        }
        Ok(())
    }
    fn finish(&mut self) -> Result<(), ModelError> {
        if !self.usage_final {
            self.value.as_object_mut().unwrap().remove("usage");
            self.value.as_object_mut().unwrap().remove("usageMetadata");
        } else {
            self.restore_final_usage();
        }
        match self.protocol {
            NativeProtocol::Responses => {
                if !self.done {
                    return Err(invalid());
                }
                let final_text = self
                    .value
                    .get("output")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|v| v["type"] == "message")
                    .flat_map(|v| {
                        v.get("content")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                    })
                    .filter(|v| v["type"] == "output_text")
                    .filter_map(|v| v.get("text").and_then(Value::as_str))
                    .collect::<String>();
                if self.text != final_text {
                    return Err(invalid());
                }
            }
            NativeProtocol::Gemini | NativeProtocol::Vertex => {
                if !self.stopped {
                    return Err(invalid());
                }
                self.value["candidates"] = json!([{"finishReason":self.value["finishReason"],"content":{"role":"model","parts":self.parts}}]);
            }
            NativeProtocol::Azure => {
                if !self.done || !self.stopped {
                    return Err(invalid());
                }
                self.value["choices"] = json!([{"finish_reason":self.value["finish_reason"],"message":{"role":"assistant","content":self.text,"tool_calls":self.calls.values().collect::<Vec<_>>(),"refusal":self.value["refusal"]}}]);
            }
            NativeProtocol::Bedrock => {
                if !self.done || !self.stopped || self.value.get("role").is_none() {
                    return Err(invalid());
                }
                self.value["output"] = json!({"message":{"role":"assistant","content":self.parts}});
            }
        }
        Ok(())
    }
}

/// AWS event-stream framing: prelude CRC, header types and message CRC are
/// checked before any payload is interpreted. No lossy UTF-8 conversion.
fn binary_event(bytes: &[u8]) -> Result<Option<(String, Value, usize)>, ModelError> {
    if bytes.len() < 12 {
        return Ok(None);
    }
    let word = |i| u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
    let total = word(0);
    let headers = word(4);
    if !(16..=1024 * 1024).contains(&total)
        || headers > total - 16
        || crc32(&bytes[..8]) != word(8) as u32
    {
        return Err(invalid());
    }
    if bytes.len() < total {
        return Ok(None);
    }
    if crc32(&bytes[..total - 4]) != word(total - 4) as u32 {
        return Err(invalid());
    }
    let mut cursor = 12;
    let end = 12 + headers;
    let mut values = BTreeMap::new();
    while cursor < end {
        let len = bytes[cursor] as usize;
        cursor += 1;
        if cursor + len + 3 > end {
            return Err(invalid());
        }
        let name = std::str::from_utf8(&bytes[cursor..cursor + len]).map_err(|_| invalid())?;
        cursor += len;
        if bytes[cursor] != 7 {
            return Err(invalid());
        }
        cursor += 1;
        let len = u16::from_be_bytes(bytes[cursor..cursor + 2].try_into().unwrap()) as usize;
        cursor += 2;
        if cursor + len > end {
            return Err(invalid());
        }
        let value = std::str::from_utf8(&bytes[cursor..cursor + len]).map_err(|_| invalid())?;
        cursor += len;
        if values.insert(name, value).is_some() {
            return Err(invalid());
        }
    }
    if values.get(":message-type") != Some(&"event")
        || values.get(":content-type") != Some(&"application/json")
    {
        return Err(invalid());
    }
    let event = values.get(":event-type").ok_or_else(invalid)?.to_string();
    let value = serde_json::from_slice(&bytes[end..total - 4]).map_err(|_| invalid())?;
    Ok(Some((event, value, total)))
}
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= *byte as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ ((0u32.wrapping_sub(crc & 1)) & 0xedb88320);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    fn chat() -> ChatRequest {
        ChatRequest {
            model: "test-model".into(),
            system_prompt: "system".into(),
            user_prompt: "question".into(),
            images: vec![],
            temperature: 0.0,
            max_output_tokens: Some(50),
            json: false,
            schema: None,
            schema_name: "test".into(),
            seed: None,
        }
    }
    fn sse(value: Value) -> String {
        format!("data: {value}\n\n")
    }
    #[tokio::test]
    async fn three_sse_protocols_stream_actual_http_and_keep_usage() {
        for protocol in [
            NativeProtocol::Responses,
            NativeProtocol::Gemini,
            NativeProtocol::Vertex,
            NativeProtocol::Azure,
        ] {
            let chunks = match protocol {
                NativeProtocol::Responses => vec![
                    sse(json!({"type":"response.output_text.delta","delta":"你"})),
                    sse(json!({"type":"response.output_text.delta","delta":"好"})),
                    sse(
                        json!({"type":"response.completed","response":{"status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"你好"}]}],"usage":{"input_tokens":5,"output_tokens":2}}}),
                    ),
                ],
                NativeProtocol::Gemini | NativeProtocol::Vertex => vec![
                    sse(
                        json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"你"}]}}]}),
                    ),
                    sse(
                        json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"好"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":5,"candidatesTokenCount":2}}),
                    ),
                ],
                NativeProtocol::Azure => vec![
                    sse(
                        json!({"choices":[{"index":0,"delta":{"role":"assistant","content":"你"},"finish_reason":null}]}),
                    ),
                    sse(
                        json!({"choices":[{"index":0,"delta":{"content":"好"},"finish_reason":"stop"}]}),
                    ),
                    sse(json!({"choices":[],"usage":{"prompt_tokens":5,"completion_tokens":2}})),
                    "data: [DONE]\n\n".into(),
                ],
                _ => unreachable!(),
            };
            let (mut endpoint, server) =
                crate::test_http::serve_once(200, true, chunks, Duration::ZERO).await;
            if protocol == NativeProtocol::Azure {
                endpoint.push_str(
                    "/openai/deployments/test-model/chat/completions?api-version=2024-10-21",
                );
            }
            let provider = NativeProvider::new(protocol, endpoint, "fixture-key").unwrap();
            let seen = Mutex::new(String::new());
            let callback = |s: &str| seen.lock().unwrap().push_str(s);
            let reply = provider
                .complete(
                    &chat(),
                    Some(Streaming {
                        on_delta: Some(&callback),
                        idle_timeout: Some(Duration::from_secs(2)),
                    }),
                )
                .await
                .unwrap();
            assert_eq!(reply.content, "你好");
            assert_eq!(seen.into_inner().unwrap(), "你好");
            assert_eq!(reply.finish_reason.as_deref(), Some("stop"));
            assert_eq!(reply.usage.unwrap().prompt_tokens, Some(5));
            let wire = server.await.unwrap();
            if matches!(protocol, NativeProtocol::Gemini | NativeProtocol::Vertex) {
                assert!(wire.contains(":streamGenerateContent?alt=sse"));
            } else {
                assert!(wire.contains("\"stream\":true"));
            }
        }
    }
    #[tokio::test]
    async fn truncation_keeps_partial_counters_unknown() {
        for tail in ["", "data: [DONE]\n\n"] {
            let chunk = sse(
                json!({"choices":[{"index":0,"delta":{"content":"partial"},"finish_reason":null}],"usage":{"prompt_tokens":7,"completion_tokens":1}}),
            );
            let (endpoint, server) =
                crate::test_http::serve_once(200, true, vec![chunk, tail.into()], Duration::ZERO)
                    .await;
            let provider = NativeProvider::new(
                NativeProtocol::Azure,
                format!("{endpoint}/openai/deployments/test-model/chat/completions?api-version=x"),
                "key",
            )
            .unwrap();
            let reply = provider.complete(&chat(), Some(Streaming::default())).await;
            assert!(reply.is_err());
            server.await.unwrap();
        }
    }
    #[tokio::test]
    async fn idle_timeout_does_not_turn_a_partial_answer_into_success() {
        let (endpoint, server) = crate::test_http::serve_once(
            200,
            true,
            vec![
                sse(json!({"type":"response.output_text.delta","delta":"partial"})),
                sse(json!({"type":"response.in_progress"})),
            ],
            Duration::from_millis(100),
        )
        .await;
        let provider = NativeProvider::new(NativeProtocol::Responses, endpoint, "key").unwrap();
        assert!(provider
            .complete(
                &chat(),
                Some(Streaming {
                    on_delta: None,
                    idle_timeout: Some(Duration::from_millis(15))
                })
            )
            .await
            .is_err());
        server.await.unwrap();
    }
    #[tokio::test]
    async fn responses_delta_and_final_text_must_agree() {
        let chunks = vec![
            sse(json!({"type":"response.output_text.delta","delta":"wrong"})),
            sse(
                json!({"type":"response.completed","response":{"status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"different"}]}],"usage":{"input_tokens":3,"output_tokens":2}}}),
            ),
        ];
        let (endpoint, server) =
            crate::test_http::serve_once(200, true, chunks, Duration::ZERO).await;
        let provider = NativeProvider::new(NativeProtocol::Responses, endpoint, "key").unwrap();
        let reply = provider
            .complete(&chat(), Some(Streaming::default()))
            .await
            .unwrap();
        assert_eq!(reply.finish_reason.as_deref(), Some("native_invalid"));
        assert!(reply.usage.is_some());
        server.await.unwrap();
    }
    fn frame(event: &str, value: Value) -> Vec<u8> {
        let mut headers = vec![];
        for (name, value) in [
            (":message-type", "event"),
            (":content-type", "application/json"),
            (":event-type", event),
        ] {
            headers.push(name.len() as u8);
            headers.extend(name.as_bytes());
            headers.push(7);
            headers.extend((value.len() as u16).to_be_bytes());
            headers.extend(value.as_bytes());
        }
        let payload = value.to_string();
        let total = 16 + headers.len() + payload.len();
        let mut bytes = vec![];
        bytes.extend((total as u32).to_be_bytes());
        bytes.extend((headers.len() as u32).to_be_bytes());
        bytes.extend(crc32(&bytes).to_be_bytes());
        bytes.extend(headers);
        bytes.extend(payload.as_bytes());
        bytes.extend(crc32(&bytes).to_be_bytes());
        bytes
    }
    #[test]
    fn aws_binary_crc_framing_and_tools_are_verified() {
        assert_eq!(crc32(b"123456789"), 0xcbf43926);
        let events = [
            ("messageStart", json!({"role":"assistant"})),
            (
                "contentBlockStart",
                json!({"contentBlockIndex":0,"start":{"toolUse":{"toolUseId":"call-1","name":"lookup"}}}),
            ),
            (
                "contentBlockDelta",
                json!({"contentBlockIndex":0,"delta":{"toolUse":{"input":"{\"q\":"}}}),
            ),
            (
                "contentBlockDelta",
                json!({"contentBlockIndex":0,"delta":{"toolUse":{"input":"1}"}}}),
            ),
            ("contentBlockStop", json!({"contentBlockIndex":0})),
            ("messageStop", json!({"stopReason":"tool_use"})),
            (
                "metadata",
                json!({"usage":{"inputTokens":9,"outputTokens":4}}),
            ),
        ];
        let mut state = Accumulator::new(NativeProtocol::Bedrock);
        for (kind, value) in events {
            let mut bytes = frame(kind, value);
            for len in 0..bytes.len() {
                assert!(binary_event(&bytes[..len]).unwrap().is_none());
            }
            let (event, value, _) = binary_event(&bytes).unwrap().unwrap();
            state.event(Some(&event), value, None).unwrap();
            let last = bytes.len() - 1;
            bytes[last] ^= 1;
            assert!(binary_event(&bytes).is_err());
        }
        state.finish().unwrap();
        assert_eq!(
            state
                .value
                .pointer("/output/message/content/0/toolUse/input/q"),
            Some(&json!(1))
        );
    }
    #[test]
    fn azure_fragmented_parallel_tools_are_assembled_before_validation() {
        let mut state = Accumulator::new(NativeProtocol::Azure);
        for value in [
            json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call-1","type":"function","function":{"name":"lookup","arguments":"{\"q\":"}},{"index":1,"id":"call-2","type":"function","function":{"name":"lookup","arguments":"{\"q\":2}"}}]},"finish_reason":null}]}),
            json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"1}"}}]},"finish_reason":"tool_calls"}]}),
        ] {
            state.event(None, value, None).unwrap();
        }
        state.done = true;
        state.finish().unwrap();
        assert_eq!(
            state.value["choices"][0]["message"]["tool_calls"][0]["function"]["arguments"],
            "{\"q\":1}"
        );
    }
    #[test]
    fn refusal_and_unknown_events_cannot_become_success() {
        let mut state = Accumulator::new(NativeProtocol::Responses);
        assert!(state
            .event(
                None,
                json!({"type":"response.some_hosted_tool.delta"}),
                None
            )
            .is_err());
        let mut state = Accumulator::new(NativeProtocol::Azure);
        state.event(None,json!({"choices":[{"index":0,"delta":{"content":"prefix","refusal":"no"},"finish_reason":"stop"}]}),None).unwrap();
        state.done = true;
        state.finish().unwrap();
        let provider = NativeProvider::new(
            NativeProtocol::Azure,
            "http://127.0.0.1/openai/deployments/test-model/chat/completions?api-version=x",
            "key",
        )
        .unwrap();
        assert_eq!(
            provider
                .chat_response(&state.value)
                .unwrap()
                .finish_reason
                .as_deref(),
            Some("refusal")
        );
    }
    #[test]
    fn final_usage_is_immutable_and_bedrock_rejects_bad_order_or_reused_blocks() {
        let mut state = Accumulator::new(NativeProtocol::Gemini);
        state.event(None,json!({"candidates":[{"content":{"role":"model","parts":[{"text":"answer"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":11,"candidatesTokenCount":3}}),None).unwrap();
        assert!(state.event(None,json!({"candidates":[{"content":{"role":"model","parts":[{"text":"extra"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":0,"candidatesTokenCount":0}}),None).is_err());
        state.restore_final_usage();
        assert_eq!(state.value["usageMetadata"]["promptTokenCount"], 11);
        let mut state = Accumulator::new(NativeProtocol::Bedrock);
        assert!(state
            .event(
                Some("contentBlockDelta"),
                json!({"contentBlockIndex":0,"delta":{"text":"before role"}}),
                None
            )
            .is_err());
        state
            .event(Some("messageStart"), json!({"role":"assistant"}), None)
            .unwrap();
        state
            .event(
                Some("contentBlockDelta"),
                json!({"contentBlockIndex":0,"delta":{"text":"text"}}),
                None,
            )
            .unwrap();
        state
            .event(
                Some("contentBlockStop"),
                json!({"contentBlockIndex":0}),
                None,
            )
            .unwrap();
        assert!(state
            .event(
                Some("contentBlockDelta"),
                json!({"contentBlockIndex":0,"delta":{"text":"reused"}}),
                None
            )
            .is_err());
    }
}

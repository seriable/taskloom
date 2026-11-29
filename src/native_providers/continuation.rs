use super::*;

pub(super) fn validate_reasoning(item: &Value) -> Result<(), ModelError> {
    let invalid = || ModelError::schema_mismatch("malformed native reasoning item");
    let object = item.as_object().ok_or_else(invalid)?;
    if object.keys().any(|k| {
        !matches!(
            k.as_str(),
            "type" | "id" | "status" | "summary" | "content" | "encrypted_content"
        )
    }) || item
        .get("encrypted_content")
        .is_some_and(|v| !v.is_null() && !v.is_string())
        || item.get("summary").is_some_and(|v| !v.is_array())
        || item
            .get("content")
            .is_some_and(|v| !v.is_null() && !v.is_array())
        || serde_json::to_vec(item).map_or(true, |v| v.len() > 256 * 1024)
    {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(feature = "runtime")]
impl NativeProvider {
    fn continuation_protocol(&self) -> &'static str {
        match self.protocol {
            NativeProtocol::Responses => "responses-v1",
            NativeProtocol::Gemini => "gemini-v1",
            NativeProtocol::Vertex => "vertex-v1",
            _ => "unsupported",
        }
    }
    pub(super) fn capture_continuation(
        &self,
        model: &str,
        value: &Value,
    ) -> Result<Option<crate::runtime::ProviderContinuation>, ModelError> {
        if !self.reasoning_state {
            return Ok(None);
        }
        let response = match self.protocol {
            NativeProtocol::Responses => {
                json!({"status": value["status"], "output": value["output"]})
            }
            NativeProtocol::Gemini | NativeProtocol::Vertex => {
                json!({"candidates":value["candidates"],"taskloom_call_prefix":value["taskloom_call_prefix"]})
            }
            _ => return Ok(None),
        };
        let state = crate::runtime::ProviderContinuation {
            protocol: self.continuation_protocol().into(),
            provider_identity: self.cache_namespace(),
            endpoint: self.endpoint.clone(),
            model: model.into(),
            response,
        };
        if serde_json::to_vec(&state).map_or(true, |bytes| bytes.len() > 256 * 1024) {
            return Err(ModelError::schema_mismatch(
                "native continuation exceeds 256 KiB",
            ));
        }
        Ok(Some(state))
    }
    pub(super) fn validate_continuation(
        &self,
        model: &str,
        turn: &crate::runtime::AssistantTurn,
        state: &crate::runtime::ProviderContinuation,
    ) -> Result<(), ModelError> {
        if !self.reasoning_state
            || state.protocol != self.continuation_protocol()
            || state.provider_identity != self.cache_namespace()
            || state.endpoint != self.endpoint
            || state.model != model
        {
            return Err(ModelError::misconfigured(
                "native continuation identity changed; explicit new run required",
            ));
        }
        turn.validate()
            .map_err(|_| ModelError::misconfigured("invalid native continuation"))?;
        let parsed = self.parse_turn(&state.response)?;
        if parsed.content != turn.content || parsed.tool_calls != turn.tool_calls {
            return Err(ModelError::misconfigured(
                "native continuation differs from visible assistant turn",
            ));
        }
        Ok(())
    }
}

#[cfg(all(test, feature = "runtime"))]
mod tests {
    use super::*;
    use crate::runtime::{AssistantTurn, Message, ModelRequest, ToolDefinition, ToolEffect};
    fn request() -> ModelRequest {
        ModelRequest {
            label: "continuation".into(),
            model: "model".into(),
            messages: vec![Message::user("question")],
            tools: vec![ToolDefinition {
                name: "lookup".into(),
                description: "read".into(),
                input_schema: json!({"type":"object"}),
                effect: ToolEffect::ReadOnly,
                permissions: Default::default(),
            }],
            temperature: 0.0,
            max_output_tokens: 100,
        }
    }
    #[tokio::test]
    async fn signed_gemini_tool_turn_survives_serialization_and_replays_exact_parts() {
        let body = json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"thought":true,"text":"private reasoning"},{"functionCall":{"name":"lookup","args":{"q":1}},"thoughtSignature":"opaque-signature"}]}}],"usageMetadata":{"promptTokenCount":5,"candidatesTokenCount":3,"thoughtsTokenCount":2}});
        let (endpoint, server) =
            crate::test_http::serve_once(200, false, vec![body.to_string()], Duration::ZERO).await;
        let provider = NativeProvider::new(NativeProtocol::Gemini, endpoint, "key")
            .unwrap()
            .with_reasoning_state(true);
        let reply = provider.converse(&request()).await.unwrap();
        assert_eq!(reply.usage.unwrap().completion_tokens, Some(5));
        let turn = reply.turn.unwrap();
        assert!(turn.content.is_empty());
        assert!(turn.provider_state.is_some());
        server.await.unwrap();
        let restored: AssistantTurn =
            serde_json::from_slice(&serde_json::to_vec(&turn).unwrap()).unwrap();
        let mut req = request();
        req.messages.push(Message::Assistant {
            turn: restored.clone(),
        });
        req.messages.push(Message::Tool {
            result: crate::runtime::ToolResult {
                call_id: restored.tool_calls[0].id.clone(),
                output: json!(7),
                is_error: false,
            },
        });
        let wire = provider.turn_body(&req).unwrap();
        assert_eq!(wire["contents"][1], body["candidates"][0]["content"]);
        assert!(wire["contents"][2]["parts"][0]["functionResponse"]
            .get("id")
            .is_none());
        let mut changed = req.clone();
        if let Message::Assistant { turn } = &mut changed.messages[1] {
            turn.tool_calls[0].arguments = json!({"q":2});
        }
        assert!(provider.turn_body(&changed).is_err());
        req.model = "other-model".into();
        assert!(provider.turn_body(&req).is_err());
        let other = NativeProvider::new(NativeProtocol::Gemini, "http://127.0.0.1:9", "key")
            .unwrap()
            .with_reasoning_state(true);
        req.model = "model".into();
        assert!(other.turn_body(&req).is_err());
        let disabled = provider.clone().with_reasoning_state(false);
        assert!(disabled.turn_body(&req).is_err());
        assert_ne!(provider.cache_namespace(), disabled.cache_namespace());
    }
    #[tokio::test]
    async fn identical_gemini_calls_in_later_turns_have_distinct_stable_host_ids() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let body=json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"functionCall":{"name":"lookup","args":{"q":1}},"thoughtSignature":"signature"}]}}]}).to_string();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                loop {
                    let mut buffer = [0u8; 4096];
                    let n = socket.read(&mut buffer).await.unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&buffer[..n]);
                    assert!(bytes.len() < 65536);
                    if let Some(end) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                        let head = std::str::from_utf8(&bytes[..end]).unwrap();
                        let len = head
                            .lines()
                            .find_map(|line| {
                                line.split_once(':')
                                    .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                                    .map(|(_, v)| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap();
                        if bytes.len() >= end + 4 + len {
                            break;
                        }
                    }
                }
                let header=format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len());
                socket.write_all(header.as_bytes()).await.unwrap();
                socket.write_all(body.as_bytes()).await.unwrap();
            }
        });
        let provider = NativeProvider::new(NativeProtocol::Gemini, endpoint, "key")
            .unwrap()
            .with_reasoning_state(true);
        let first = provider.converse(&request()).await.unwrap().turn.unwrap();
        let mut req = request();
        req.messages.push(Message::Assistant {
            turn: first.clone(),
        });
        req.messages.push(Message::Tool {
            result: crate::runtime::ToolResult {
                call_id: first.tool_calls[0].id.clone(),
                output: json!(1),
                is_error: false,
            },
        });
        let second = provider.converse(&req).await.unwrap().turn.unwrap();
        server.await.unwrap();
        assert_ne!(first.tool_calls[0].id, second.tool_calls[0].id);
        let state = second.provider_state.as_ref().unwrap();
        let restored =
            serde_json::from_slice::<AssistantTurn>(&serde_json::to_vec(&second).unwrap()).unwrap();
        provider
            .validate_continuation("model", &restored, state)
            .unwrap();
    }
    #[tokio::test]
    async fn responses_encrypted_reasoning_and_call_ids_roundtrip_without_server_state() {
        let body = json!({"status":"completed","output":[{"type":"reasoning","id":"r1","summary":[],"encrypted_content":"opaque-encrypted-state"},{"type":"function_call","id":"f1","call_id":"call-1","name":"lookup","arguments":"{\"q\":1}"}],"usage":{"input_tokens":4,"output_tokens":3}});
        let (endpoint, server) =
            crate::test_http::serve_once(200, false, vec![body.to_string()], Duration::ZERO).await;
        let provider = NativeProvider::new(NativeProtocol::Responses, endpoint, "key")
            .unwrap()
            .with_reasoning_state(true);
        let turn = provider.converse(&request()).await.unwrap().turn.unwrap();
        server.await.unwrap();
        let mut req = request();
        req.messages.push(Message::Assistant { turn });
        req.messages.push(Message::Tool {
            result: crate::runtime::ToolResult {
                call_id: "call-1".into(),
                output: json!(7),
                is_error: false,
            },
        });
        let wire = provider.turn_body(&req).unwrap();
        assert_eq!(wire["input"][1], body["output"][0]);
        assert_eq!(wire["input"][2], body["output"][1]);
        assert_eq!(wire["store"], false);
        assert!(wire.get("previous_response_id").is_none());
        assert_eq!(wire["include"], json!(["reasoning.encrypted_content"]));
        let old: AssistantTurn =
            serde_json::from_value(json!({"content":"hello","tool_calls":[]})).unwrap();
        assert!(old.provider_state.is_none());
        assert_eq!(
            serde_json::to_value(old).unwrap(),
            json!({"content":"hello","tool_calls":[]})
        );
    }
    #[tokio::test]
    async fn unrelated_adapters_refuse_native_state_before_dispatch() {
        let mut turn = AssistantTurn::text("text");
        turn.provider_state = Some(crate::runtime::ProviderContinuation {
            protocol: "gemini-v1".into(),
            provider_identity: "foreign".into(),
            endpoint: "https://example.com".into(),
            model: "model".into(),
            response: json!({}),
        });
        let mut req = request();
        req.messages.push(Message::Assistant { turn });
        assert!(
            crate::openai::OpenAiCompatible::new("http://127.0.0.1:9", "key")
                .converse(&req)
                .await
                .is_err()
        );
        #[cfg(feature = "anthropic")]
        assert!(crate::anthropic::Anthropic::new("key")
            .converse(&req)
            .await
            .is_err());
    }
}

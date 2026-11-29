//! Explicit local cassette operations. No provider/client is initialized here.
use super::super::replay::CassetteSnapshot;
use super::super::{ApprovalDecision, Message, RunStore, StopReason};

pub(super) async fn command(
    args: &[String],
    store: Option<&dyn RunStore>,
) -> Result<bool, Box<dyn std::error::Error>> {
    let emit = |value: serde_json::Value| -> Result<(), Box<dyn std::error::Error>> {
        println!("{}", serde_json::to_string_pretty(&value)?);
        Ok(())
    };
    match args[0].as_str() {
        "cassette-inspect" if args.len() == 2 => emit(serde_json::to_value(
            CassetteSnapshot::load(&args[1])?.summary(),
        )?)?,
        "cassette-diff" if args.len() == 3 => {
            let left = CassetteSnapshot::load(&args[1])?;
            let right = CassetteSnapshot::load(&args[2])?;
            emit(serde_json::to_value(left.compare(&right)?)?)?;
        }
        "cassette-branch-plan" if args.len() == 5 => {
            use std::io::Read;
            let mut bytes = vec![];
            std::fs::File::open(&args[4])?
                .take(1024 * 1024 + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() > 1024 * 1024 {
                return Err("branch input exceeds 1 MiB".into());
            }
            let messages: Vec<Message> = serde_json::from_slice(&bytes)?;
            emit(serde_json::to_value(
                CassetteSnapshot::load(&args[1])?.branch(&args[2], messages, &args[3])?,
            )?)?;
        }
        "cassette-replay" | "cassette-resume" | "cassette-approve" if store.is_some() => {
            let approve = args[0] == "cassette-approve";
            if args.len() != if approve { 8 } else { 5 } {
                return Err("cassette-replay/resume FILE NEW_ID SOURCE_SHA PROVIDER_SHA; cassette-approve FILE NEW_ID SOURCE_SHA PROVIDER_SHA TICKET ACTOR NOTE".into());
            }
            let session = CassetteSnapshot::load(&args[1])?.replay(&args[3], &args[4], &args[2])?;
            let store = store.unwrap();
            let state = if approve {
                session
                    .decide(
                        store,
                        &args[5],
                        ApprovalDecision {
                            approved: true,
                            actor: args[6].clone(),
                            note: args[7].clone(),
                        },
                    )
                    .await?
            } else if args[0] == "cassette-replay" {
                session.start(store).await?
            } else {
                session.resume(store).await?
            };
            emit(
                serde_json::json!({"mode":"boundary_cassette_replay","real_model_dispatches":0,"real_tool_dispatches":0,"status":state.status,"stop_reason":state.report.stop_reason,"pending_approval":state.pending_approval(),"consumed_boundaries":session.consumed_boundaries()?,"run_id":state.report.run_id}),
            )?;
            if state.status == super::super::RunStatus::Finished
                && state.report.stop_reason != StopReason::Completed
            {
                return Err(
                    "cassette replay stopped without completion; inspect persisted state".into(),
                );
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

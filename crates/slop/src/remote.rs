use slop_core::api::envelope::{Error, Operation, Reply, Request};
use std::io::{self, Write};
use std::process::ExitCode;

pub fn dispatch() -> ExitCode {
    let request = Request::read(io::stdin().lock());
    let preflight = request
        .as_ref()
        .is_ok_and(|r| r.op() == Operation::Preflight);
    let reply = match request {
        Ok(request) if request.op() == Operation::Board => {
            match serde_json::from_value(request.payload().clone()) {
                Ok(agent) => {
                    let Ok(shape) = serde_json::to_value(&agent) else {
                        return ExitCode::FAILURE;
                    };
                    if request
                        .payload()
                        .as_object()
                        .is_none_or(|fields| fields.keys().any(|key| shape.get(key).is_none()))
                    {
                        Reply::refused(&request, Error::InvalidRequest)
                    } else {
                        match slop_serve::api::board(&agent) {
                            Ok(result) => match serde_json::to_value(result) {
                                Ok(value) => Reply::success(&request, value),
                                Err(_) => Reply::refused(&request, Error::UncertainMutation),
                            },
                            Err(_) => Reply::refused(&request, Error::Unavailable),
                        }
                    }
                }
                Err(_) => Reply::refused(&request, Error::InvalidRequest),
            }
        }
        Ok(request) => slop_session::api::remote(&request, slop_setup::api::workspace_tree),
        Err(reply) => reply,
    };
    let (code, bytes) = if preflight && reply.exit_code() == 1 {
        let body = serde_json::json!({"v":1,"request_id":reply.request_id(),"ok":false,"exit_code":69,"error":"unreachable"});
        (69, Ok(format!("{body}\n").into_bytes()))
    } else {
        (reply.exit_code(), reply.line())
    };
    if bytes
        .and_then(|bytes| io::stdout().lock().write_all(&bytes))
        .is_err()
    {
        return ExitCode::FAILURE;
    }
    ExitCode::from(code)
}

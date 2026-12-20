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
        Ok(request) => match slop_session::api::remote(&request, slop_setup::api::workspace_tree) {
            Ok(reply) => reply,
            Err(reason) => return refused(Some(request.id()), 1, &reason),
        },
        Err(reply) => reply,
    };
    if preflight && reply.exit_code() == 1 {
        return refused(reply.request_id(), 69, "unreachable");
    }
    send(reply.exit_code(), reply.line())
}

fn refused(id: Option<&str>, code: u8, reason: &str) -> ExitCode {
    let body =
        serde_json::json!({"v":1,"request_id":id,"ok":false,"exit_code":code,"error":reason});
    send(code, Ok(format!("{body}\n").into_bytes()))
}

fn send(code: u8, bytes: io::Result<Vec<u8>>) -> ExitCode {
    if bytes
        .and_then(|bytes| io::stdout().lock().write_all(&bytes))
        .is_err()
    {
        return ExitCode::FAILURE;
    }
    ExitCode::from(code)
}

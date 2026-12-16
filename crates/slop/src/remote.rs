use slop_core::api::envelope::{Error, Reply, Request};
use std::io::{self, Write};
use std::process::ExitCode;

pub fn dispatch() -> ExitCode {
    let reply = match Request::read(io::stdin().lock()) {
        Ok(request) => Reply::refused(&request, Error::Unavailable),
        Err(reply) => reply,
    };
    if reply
        .line()
        .and_then(|bytes| io::stdout().lock().write_all(&bytes))
        .is_err()
    {
        return ExitCode::FAILURE;
    }
    ExitCode::from(reply.exit_code())
}

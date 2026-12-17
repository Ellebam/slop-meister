use crate::hex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, value::RawValue};
use std::io::{self, BufRead, ErrorKind, Write};

struct LimitedCounter {
    count: usize,
    limit: usize,
}

impl Write for LimitedCounter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.count = self.count.saturating_add(buf.len());
        if self.count > self.limit {
            return Err(ErrorKind::FileTooLarge.into());
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

const MIB: usize = 1024 * 1024;
const MAX_FRAME: usize = 128 * MIB;
pub const PREFLIGHT_SECONDS: u64 = 45;
pub const PREFLIGHT_EXITS: [u8; 3] = [0, 69, 78];

#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Preflight,
    Launch,
    Slots,
    Claims,
    WorkerStatus,
    Node,
    Board,
    Bloom,
}

impl Operation {
    pub fn limit(self) -> usize {
        match self {
            Self::Board => 6 * MIB,
            Self::Bloom => 64 * MIB,
            _ => MIB,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Error {
    InvalidRequest,
    UnknownOperation,
    PayloadTooLarge,
    Unavailable,
    UncertainMutation,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame<'a> {
    v: u32,
    op: String,
    request_id: String,
    #[serde(borrow)]
    payload: &'a RawValue,
}

#[derive(Debug, Serialize)]
pub struct Request {
    v: u8,
    op: Operation,
    request_id: String,
    payload: Value,
}

impl Request {
    pub fn op(&self) -> Operation {
        self.op
    }
    pub fn payload(&self) -> &Value {
        &self.payload
    }
    pub fn id(&self) -> &str {
        &self.request_id
    }

    pub fn read(input: impl BufRead) -> Result<Self, Reply> {
        let mut line = Vec::new();
        let bad = || Reply::failure(None, Error::InvalidRequest);
        input
            .take(MAX_FRAME as u64 + 1)
            .read_until(b'\n', &mut line)
            .map_err(|_| bad())?;
        if line.len() > MAX_FRAME || line.last() != Some(&b'\n') {
            return Err(bad());
        }
        let frame: Frame = serde_json::from_slice(&line).map_err(|_| bad())?;
        let id = frame.request_id;
        if !hex::is_hex(&id, 32) {
            return Err(bad());
        }
        let refuse = |e| Reply::failure(Some(&id), e);
        if frame.v != 1 {
            return Err(refuse(Error::InvalidRequest));
        }
        let op: Operation = serde_json::from_value(Value::String(frame.op))
            .map_err(|_| refuse(Error::UnknownOperation))?;
        let limit = op.limit();
        if line.len() > limit * 2 {
            return Err(refuse(Error::PayloadTooLarge));
        }
        let payload: Value =
            serde_json::from_str(frame.payload.get()).map_err(|_| refuse(Error::InvalidRequest))?;
        if !payload.is_object()
            || (op == Operation::Node
                && !matches!(payload["op"].as_str(), Some("drain" | "status")))
        {
            return Err(refuse(Error::InvalidRequest));
        }
        let mut counter = LimitedCounter { count: 0, limit };
        if let Err(err) = serde_json::to_writer(&mut counter, &payload) {
            return Err(if err.io_error_kind() == Some(ErrorKind::FileTooLarge) {
                refuse(Error::PayloadTooLarge)
            } else {
                bad()
            });
        }
        Ok(Self {
            v: 1,
            op,
            request_id: id,
            payload,
        })
    }
}

#[derive(Debug, Serialize)]
pub struct Reply {
    v: u8,
    request_id: Option<String>,
    ok: bool,
    exit_code: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<Error>,
}

impl Reply {
    pub fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }
    pub fn error(&self) -> Option<Error> {
        self.error
    }
    pub fn exit_code(&self) -> u8 {
        self.exit_code
    }
    pub fn success(request: &Request, result: Value) -> Self {
        Self {
            v: 1,
            request_id: Some(request.id().to_owned()),
            ok: true,
            exit_code: 0,
            result: Some(result),
            error: None,
        }
    }
    pub fn refused(request: &Request, error: Error) -> Self {
        Self::failure(Some(request.id()), error)
    }
    fn failure(id: Option<&str>, error: Error) -> Self {
        let exit_code = if error == Error::Unavailable { 78 } else { 1 };
        Self {
            v: 1,
            request_id: id.map(str::to_owned),
            ok: false,
            exit_code,
            result: None,
            error: Some(error),
        }
    }
    pub fn line(&self) -> io::Result<Vec<u8>> {
        let mut line = serde_json::to_vec(self)?;
        if line.len() >= MIB {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        line.push(b'\n');
        Ok(line)
    }
}

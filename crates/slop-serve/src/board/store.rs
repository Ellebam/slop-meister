use super::{REPLY, Result, actions, field, post};
use rusqlite::{Connection, OpenFlags, Row, TransactionBehavior, params};
use serde_json::{Value, json};
use slop_core::api::boardwire::{AgentRequest, Operation};

const REMOVED: &str = r#"{"removed": true, "note": ""}"#;

fn public(row: &Row<'_>) -> rusqlite::Result<Value> {
    let answer: Option<String> = row.get("answer")?;
    let mut q = json!({"number":row.get::<_,i64>("number")?,
        "state":match answer.as_deref(){None=>"open",Some(REMOVED)=>"removed",Some(_)=>"answered"},
        "title":row.get::<_,String>("title")?,"context":row.get::<_,String>("context")?,
        "recommendation":row.get::<_,String>("recommendation")?});
    for col in ["options", "details"] {
        let data: Value = serde_json::from_str(&row.get::<_, String>(col)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        if col == "options" {
            q[col] = data
        } else {
            for (key, value) in data.as_object().ok_or(rusqlite::Error::InvalidQuery)? {
                if key != "key" {
                    q[key] = value.clone()
                }
            }
        }
    }
    Ok(q)
}

// Answered questions are outside the open-question cap.
fn bounded(rows: impl Iterator<Item = rusqlite::Result<Value>>) -> Result<Vec<Value>> {
    let mut values = Vec::new();
    let mut size = 0;
    for row in rows {
        let item = row?;
        size += serde_json::to_vec(&item)?.len() + 1;
        if size >= REPLY {
            return Err("oversized reply".into());
        }
        values.push(item);
    }
    Ok(values)
}

pub(super) fn open(config: &Value) -> Result<Connection> {
    Ok(Connection::open_with_flags(
        field(config, "store")?,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?)
}

pub(super) fn request(config: &Value, mut request: Value) -> Result<Value> {
    let op = field(&request, "op")?.to_owned();
    let local = config["mode"] == "local";
    if local && op == "status" {
        return Ok(json!({"board":"local","url":format!("{}/",field(config,"origin")?)}));
    }
    let mut db = open(config)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let result = match op.as_str() {
        "pending" if !local => {
            let mut query = tx.prepare(
                "SELECT number,run,environment,answer=? FROM question
                 WHERE answer IS NOT NULL AND notified=0 ORDER BY number",
            )?;
            let rows = query.query_map([REMOVED], |r| {
                Ok(json!({
                    "number": r.get::<_, i64>(0)?,
                    "run": r.get::<_, String>(1)?,
                    "environment": r.get::<_, String>(2)?,
                    "removed": r.get::<_, i64>(3)?
                }))
            })?;
            json!({"pending":bounded(rows)?})
        }
        "delivered" if !local => {
            let n = request["number"].as_i64().ok_or("number")?;
            tx.execute(
                "UPDATE question SET notified=1 WHERE number=? AND answer IS NOT NULL",
                [n],
            )?;
            json!({"delivered":n})
        }
        _ => {
            if op == "post"
                && let Some(obj) = request["question"].as_object_mut()
            {
                if obj.values().any(Value::is_null) {
                    return Err("invalid post".into());
                }
                if local && config["actions"] != true && obj.contains_key("actions") {
                    return Err("local actions disabled".into());
                }
            }
            let req: AgentRequest = serde_json::from_value(request.take())?;
            actions::owner(&req.run, &req.environment)?;
            let (run, env) = (&req.run, &req.environment);
            match req.operation {
                Operation::Post { question, plot } => {
                    json!({"number":post::insert(&tx,run,env,*question,&plot)?,"url":format!("{}/",field(config,"origin")?)})
                }
                Operation::List => {
                    let mut query = tx.prepare(
                        "SELECT * FROM question WHERE run=? AND environment=? ORDER BY number",
                    )?;
                    let questions = bounded(query.query_map([run, env], public)?)?;
                    json!({"questions":questions})
                }
                operation => {
                    let number = match &operation {
                        Operation::Read { number }
                        | Operation::Take { number, .. }
                        | Operation::Remove { number }
                        | Operation::Withdraw { number } => i64::try_from(number.get())?,
                        _ => unreachable!(),
                    };
                    let owner = params![number, run, env];
                    let (mut q, answer) = tx.query_row(
                        "SELECT * FROM question WHERE number=? AND run=? AND environment=?",
                        owner,
                        |r| Ok((public(r)?, r.get::<_, Option<String>>("answer")?)),
                    )?;
                    let removed = answer.as_deref() == Some(REMOVED);
                    let delete = matches!(
                        operation,
                        Operation::Remove { .. } | Operation::Withdraw { .. }
                    );
                    let take = matches!(operation, Operation::Take { .. });
                    let expect = match &operation {
                        Operation::Take { expect, .. } => expect.as_ref(),
                        _ => None,
                    };
                    let a = answer
                        .as_deref()
                        .map(serde_json::from_str::<Value>)
                        .transpose()?
                        .unwrap_or_default();
                    let review = q.get("actions").is_none()
                        && q["context"]
                            .as_str()
                            .is_some_and(|v| v.starts_with("Review ") && v.contains(". Request "))
                        && (q["options"]
                            == json!([
                                "One more review round",
                                "Abandon this attempt and restart the task"
                            ])
                            || (!local
                                && matches!(a["source"].as_str(), Some("mac" | "phone"))
                                && q["options"]
                                    == json!(["Waive this diff review", "Keep delivery blocked"])))
                        && a["option"] == q["options"][0]
                        && a["choice"] == 1
                        && a["note"] == ""
                        && a.get("type").is_none();
                    let withdraw = matches!(operation, Operation::Withdraw { .. });
                    // Owner withdrawal is explicit. Never discard an in-flight recovery.
                    let now = time::OffsetDateTime::now_utc().unix_timestamp();
                    let recovering = a["taken_at"]
                        .as_i64()
                        .is_some_and(|at| now.saturating_sub(at) < 24 * 60 * 60);
                    if withdraw && answer.is_some() && !removed && (!review || recovering) {
                        return Err("answered".into());
                    }
                    let mut held = false;
                    if review && !withdraw {
                        q["answer"] = a;
                        // Only the owner can release a first take, after syncing the matching receipt.
                        if expect == Some(&json!({"review":q})) {
                            held = true;
                            if q["answer"].get("taken_at").is_none() {
                                q["answer"]["taken_at"] = now.into();
                                tx.execute("UPDATE question SET answer=? WHERE number=? AND run=? AND environment=?",
                                    params![q["answer"].to_string(),number,run,env])?;
                            }
                        } else if delete
                            || (take
                                && (!q["answer"]["taken_at"].is_i64()
                                    || expect != Some(&json!({"review_ack":q}))))
                        {
                            return Err("review needs a matching receipt".into());
                        }
                    } else if !delete && !removed {
                        q["answer"] = actions::checked(&q, a, take, expect)?;
                    }
                    if !held && (delete || removed || (take && answer.is_some())) {
                        tx.execute(
                            "DELETE FROM question WHERE number=? AND run=? AND environment=?",
                            owner,
                        )?;
                    }
                    if delete {
                        json!({"removed":number})
                    } else if removed {
                        json!({"error":format!("question {number} was removed from the board by the operator")})
                    } else {
                        q
                    }
                }
            }
        }
    };
    tx.commit()?;
    Ok(result)
}

pub(super) fn opened(db: &Connection) -> Result<Vec<Value>> {
    let mut rows =
        db.prepare("SELECT * FROM question WHERE answer IS NULL ORDER BY number DESC")?;
    let mut shots = db
        .prepare("SELECT position,type,length(data) FROM image WHERE number=? ORDER BY position")?;
    let items = rows.query_map([], |r| {
        let mut q = public(r)?;
        let id = r.get::<_, i64>("number")?;
        q.as_object_mut().unwrap().remove("state");
        for key in ["token", "run", "environment"] {
            q[key] = json!(r.get::<_, String>(key)?);
        }
        q["posted"] = json!(r.get::<_, i64>("posted")?);
        for (k, v) in [
            ("plot", json!("")),
            ("input", json!({"type":"single"})),
            ("table", Value::Null),
            ("actions", Value::Null),
            ("approve_all", json!(false)),
        ] {
            if q.get(k).is_none() {
                q[k] = v;
            }
        }
        let images = shots.query_map([id], |row| {
            Ok(json!({
                "position": row.get::<_, i64>(0)?,
                "type": row.get::<_, String>(1)?,
                "bytes": row.get::<_, i64>(2)?
            }))
        })?;
        q["images"] = Value::Array(images.collect::<rusqlite::Result<_>>()?);
        // Older writers may have stored the marker as ordinary text.
        if let Some(context) = q["context"].as_str()
            && super::dil::check(
                context,
                &q,
                q["options"].as_array().map_or(0, Vec::len),
                q["images"].as_array().map_or(0, Vec::len),
            )
            .is_err()
        {
            q["context"] = json!(format!("Plain text: {context}"));
        }
        Ok(q)
    })?;
    Ok(items.collect::<rusqlite::Result<_>>()?)
}

pub(super) fn submit(
    db: &mut Connection,
    id: i64,
    remove: bool,
    fields: &super::answers::Fields,
    source: Option<&str>,
) -> Result<Value> {
    use super::answers;
    use rusqlite::OptionalExtension;
    let token = answers::one(fields, "token")?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let row = tx
        .query_row("SELECT * FROM question WHERE number=?", [id], |r| {
            Ok((
                public(r)?,
                r.get::<_, String>("token")?,
                r.get::<_, Option<String>>("answer")?,
            ))
        })
        .optional()?;
    let outcome = if let Some((q, expected, answer)) = row {
        if token.len() != expected.len()
            || token
                .bytes()
                .zip(expected.bytes())
                .fold(0, |acc, (a, b)| acc | (a ^ b))
                != 0
        {
            return Err("invalid form".into());
        }
        match answer.as_deref() {
            Some(REMOVED) => "removed",
            Some(_) => "taken",
            None => {
                let data = if remove {
                    REMOVED.into()
                } else {
                    answers::parse(&q, fields, source)?.to_string()
                };
                tx.execute(
                    "UPDATE question SET answer=? WHERE number=? AND answer IS NULL",
                    params![data, id],
                )?;
                tx.commit()?;
                "stored"
            }
        }
    } else {
        "gone"
    };
    Ok(json!({"number":id,"outcome":outcome}))
}

#[test]
fn review_take_survives_until_exact_owner_ack() {
    for (mode, source, options) in [
        (
            "local",
            "local",
            [
                "One more review round",
                "Abandon this attempt and restart the task",
            ],
        ),
        (
            "remote",
            "phone",
            ["Waive this diff review", "Keep delivery blocked"],
        ),
    ] {
        check_review_take(mode, source, options);
    }
}

#[cfg(test)]
fn check_review_take(mode: &str, source: &str, options: [&str; 2]) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("board");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("schema.sql")).unwrap();
    let config = json!({"store":path,"mode":mode,"origin":"http://localhost"});
    let ask = |op: &str, expect: Value| {
        let mut req = json!({"run":"run_abcdef","environment":"here","op":op,"number":1});
        if !expect.is_null() {
            req["expect"] = expect;
        }
        request(&config, req)
    };
    let q = json!({"title":"Approve diff round 3?","context":"Review diff as support. Request test","options":options});
    let post = json!({"op":"post","run":"run_abcdef","environment":"here","question":q});
    request(&config, post.clone()).unwrap();
    let token: String = db
        .query_row("SELECT token FROM question", [], |row| row.get(0))
        .unwrap();
    submit(
        &mut open(&config).unwrap(),
        1,
        false,
        &vec![("token".into(), token), ("choice".into(), "1".into())],
        Some(source),
    )
    .unwrap();
    let read = ask("read", Value::Null).unwrap();
    let held = ask("take", json!({"review":read})).unwrap();
    assert!(held["answer"]["taken_at"].as_i64().unwrap() > 0);
    assert!(ask("remove", Value::Null).is_err());
    assert!(ask("withdraw", Value::Null).is_err());
    assert!(ask("take", Value::Null).is_err());
    assert!(ask("take", json!({"review_ack":read})).is_err());
    let mut other = json!({"op":"take","run":"run_abcdef","environment":"away","number":1,"expect":{"review_ack":held}});
    assert!(request(&config, other.clone()).is_err());
    other["environment"] = json!("here");
    other["run"] = json!("run_fedcba");
    assert!(request(&config, other).is_err());
    assert_eq!(ask("read", Value::Null).unwrap(), held);
    assert_eq!(ask("take", json!({"review":held})).unwrap(), held);
    assert_eq!(ask("take", json!({"review_ack":held})).unwrap(), held);
    assert!(ask("read", Value::Null).is_err());

    for at in [Value::Null, json!(1)] {
        let mut answer = read["answer"].clone();
        if !at.is_null() {
            answer["taken_at"] = at;
        }
        let n = request(&config, post.clone()).unwrap()["number"].clone();
        db.execute(
            "UPDATE question SET answer=? WHERE answer IS NULL",
            [answer.to_string()],
        )
        .unwrap();
        let mut req = json!({"op":"withdraw","run":"run_fedcba","environment":"here","number":n});
        assert!(request(&config, req.clone()).is_err());
        req["run"] = "run_abcdef".into();
        assert_eq!(request(&config, req).unwrap()["removed"], n);
    }
}

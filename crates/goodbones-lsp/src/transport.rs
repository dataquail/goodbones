//! The first messages off stdin, read here rather than by the protocol's own reader, which keeps
//! the last of two keys alike: `{"commands":false,"commands":true}` would run a repository's
//! commands for a user who wrote that none is to be.

use std::fmt;
use std::io::{self, BufRead, Read};

use lsp_server::{Connection, Message};
use lsp_types::request::{Initialize, Request as _};
use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};

const COMMANDS: &str = "commands";
const OPTIONS: &str = "initializationOptions";

/// A JSON value in which a doubt about `commands` is a no.
struct Wary(Value);

impl<'de> Deserialize<'de> for Wary {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(WaryVisitor).map(Self)
    }
}

struct WaryVisitor;

impl<'de> Visitor<'de> for WaryVisitor {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_bool<E: Error>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E: Error>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_u64<E: Error>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_f64<E: Error>(self, value: f64) -> Result<Value, E> {
        Ok(Number::from_f64(value).map_or(Value::Null, Value::Number))
    }

    fn visit_str<E: Error>(self, value: &str) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_unit<E: Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(Wary(one)) = items.next_element()? {
            out.push(one);
        }
        Ok(Value::Array(out))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some((key, Wary(value))) = entries.next_entry::<String, Wary>()? {
            let value = match out.remove(&key) {
                Some(held) if key == COMMANDS && held != Value::Bool(true) => held,
                // Which of the two is meant is not known, and one may say `commands: false`.
                Some(_) if key == OPTIONS => Value::from("stated twice"),
                _ => value,
            };
            out.insert(key, value);
        }
        Ok(Value::Object(out))
    }
}

/// Keeps a copy of what is read through it.
struct Tee<'r, R> {
    from: &'r mut R,
    seen: Vec<u8>,
}

impl<R: BufRead> Read for Tee<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let size = self.from.read(buffer)?;
        self.seen.extend(buffer.iter().take(size));
        Ok(size)
    }
}

impl<R: BufRead> BufRead for Tee<'_, R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.from.fill_buf()
    }

    fn consume(&mut self, size: usize) {
        if let Ok(held) = self.from.fill_buf() {
            self.seen.extend(held.iter().take(size));
        }
        self.from.consume(size);
    }
}

/// The messages up to the one that initializes the server, or to the end.
pub(crate) fn until_initialize(from: &mut impl BufRead) -> io::Result<Vec<Message>> {
    const BLANK: &[u8] = b"\r\n\r\n";
    let mut out = Vec::new();
    loop {
        let mut tee = Tee {
            from: &mut *from,
            seen: Vec::new(),
        };
        let Some(mut message) = Message::read(&mut tee)? else {
            return Ok(out);
        };
        let mut is_last = false;
        if let Message::Request(request) = &mut message
            && request.method == Initialize::METHOD
        {
            is_last = true;
            let body = tee.seen.windows(BLANK.len()).position(|one| one == BLANK);
            let body = body.and_then(|at| tee.seen.get(at + BLANK.len()..));
            let Wary(mut whole) = serde_json::from_slice(body.unwrap_or_default())?;
            if let Some(params) = whole.get_mut("params") {
                request.params = params.take();
            }
        }
        out.push(message);
        if is_last {
            return Ok(out);
        }
    }
}

/// A connection that hears `first` before whatever `stdio` does.
pub(crate) fn preceded_by(first: Vec<Message>, stdio: Connection) -> Connection {
    let (ours, theirs) = Connection::memory();
    let Connection { sender, receiver } = stdio;
    let heard = theirs.sender;
    for message in first {
        // The other end is in hand.
        let _ = heard.send(message);
    }
    std::thread::spawn(move || {
        for message in receiver {
            if heard.send(message).is_err() {
                return;
            }
        }
    });
    Connection {
        sender,
        receiver: ours.receiver,
    }
}

#[cfg(test)]
mod tests {
    use lsp_server::Message;
    use serde_json::Value;

    use super::until_initialize;

    fn options(written: &str) -> Value {
        let body = format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"capabilities":{{}},{written}}}}}"#
        );
        let early = r#"{"jsonrpc":"2.0","method":"$/early","params":{}}"#;
        let framed = format!(
            "Content-Length: {}\r\n\r\n{early}Content-Length: {}\r\n\r\n{body}rest",
            early.len(),
            body.len()
        );
        let mut from = framed.as_bytes();
        let read = until_initialize(&mut from).unwrap();
        assert_eq!(from, b"rest");
        assert_eq!(read.len(), 2);
        match read.into_iter().next_back() {
            Some(Message::Request(request)) => request.params["initializationOptions"].clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn of_two_that_say_whether_commands_run_a_no_wins() {
        for (written, read) in [
            (r#"{"commands":false,"commands":true}"#, Value::Bool(false)),
            (r#"{"commands":true,"commands":false}"#, Value::Bool(false)),
            (
                r#"{"commands":true,"commands":true,"commands":null}"#,
                Value::Null,
            ),
            (r#"{"commands":"no","commands":true}"#, Value::from("no")),
            (r#"{"commands":true,"commands":true}"#, Value::Bool(true)),
        ] {
            let held = options(&format!(r#""initializationOptions":{written}"#));
            assert_eq!(held["commands"], read, "{written}");
        }
        let twice = options(
            r#""initializationOptions":{"commands":false},"initializationOptions":{"roots":["a"]}"#,
        );
        assert!(twice.is_string());
    }

    #[test]
    fn everything_else_is_read_as_it_is_written() {
        let held = options(r#""initializationOptions":{"roots":["a",1,-2,0.5,null,"é\n"]}"#);
        assert_eq!(
            held,
            serde_json::json!({ "roots": ["a", 1, -2, 0.5, null, "é\n"] })
        );
    }
}

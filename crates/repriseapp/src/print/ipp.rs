//! IPP messages (RFC 8010), as far as a print manager reads and writes them.

pub const OPERATION: u8 = 0x01;
pub const JOB: u8 = 0x02;
const END: u8 = 0x03;
pub const PRINTER: u8 = 0x04;
pub const SUBSCRIPTION: u8 = 0x06;

/// Out-of-band: removes the attribute.
pub const DELETE_ATTR: u8 = 0x16;
const INTEGER: u8 = 0x21;
const BOOLEAN: u8 = 0x22;
const ENUM: u8 = 0x23;
const OCTETS: u8 = 0x30;
const TEXT_LANG: u8 = 0x35;
const NAME_LANG: u8 = 0x36;
pub const TEXT: u8 = 0x41;
pub const NAME: u8 = 0x42;
pub const KEYWORD: u8 = 0x44;
pub const URI: u8 = 0x45;
const CHARSET: u8 = 0x47;
const LANGUAGE: u8 = 0x48;
pub const MIME: u8 = 0x49;

/// The string types keep their tag, so a keyword and a name encode back as what they were.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i32),
    Bool(bool),
    Enum(i32),
    Str(u8, String),
    /// Also each value of a type that has no variant here.
    Octets(Vec<u8>),
    /// no-value, unknown or unsupported: the attribute is there, empty.
    Empty(u8),
}

impl Value {
    pub fn keyword(s: &str) -> Value {
        Value::Str(KEYWORD, s.into())
    }
    pub fn name(s: &str) -> Value {
        Value::Str(NAME, s.into())
    }
    pub fn text(s: &str) -> Value {
        Value::Str(TEXT, s.into())
    }
    pub fn uri(s: &str) -> Value {
        Value::Str(URI, s.into())
    }
    pub fn mime(s: &str) -> Value {
        Value::Str(MIME, s.into())
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(_, s) => Some(s),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i32> {
        match self {
            Value::Int(i) | Value::Enum(i) => Some(*i),
            _ => None,
        }
    }
}

/// A 1setOf has several values.
#[derive(Clone, Debug, PartialEq)]
pub struct Attr {
    pub name: String,
    pub values: Vec<Value>,
}

/// A delimited group: the operation attributes, a printer's, a job's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub tag: u8,
    pub attrs: Vec<Attr>,
}

impl Group {
    pub fn get(&self, name: &str) -> Option<&[Value]> {
        self.attrs.iter().find(|a| a.name == name).map(|a| a.values.as_slice())
    }

    pub fn str(&self, name: &str) -> Option<&str> {
        self.get(name)?.first()?.as_str()
    }

    pub fn string(&self, name: &str) -> String {
        self.str(name).unwrap_or_default().to_string()
    }

    pub fn int(&self, name: &str) -> Option<i32> {
        self.get(name)?.first()?.as_int()
    }

    pub fn bool(&self, name: &str) -> Option<bool> {
        match self.get(name)?.first()? {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn strs(&self, name: &str) -> Vec<String> {
        self.get(name)
            .unwrap_or_default()
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    }
}

/// `data` follows the attributes, such as a test page or a PPD file.
#[derive(Clone, Debug)]
pub struct Request {
    pub op: u16,
    pub groups: Vec<Group>,
    pub data: Vec<u8>,
}

impl Request {
    pub fn new(op: u16) -> Request {
        Request {
            op,
            groups: vec![Group {
                tag: OPERATION,
                attrs: vec![
                    Attr {
                        name: "attributes-charset".into(),
                        values: vec![Value::Str(CHARSET, "utf-8".into())],
                    },
                    Attr {
                        name: "attributes-natural-language".into(),
                        values: vec![Value::Str(LANGUAGE, "en".into())],
                    },
                ],
            }],
            data: Vec::new(),
        }
    }

    /// Opens the group tagged `tag` after the others when it is not there yet.
    pub fn add(mut self, tag: u8, name: &str, values: Vec<Value>) -> Request {
        let attr = Attr { name: name.into(), values };
        match self.groups.iter_mut().find(|g| g.tag == tag) {
            Some(g) => g.attrs.push(attr),
            None => self.groups.push(Group { tag, attrs: vec![attr] }),
        }
        self
    }

    pub fn op_attr(self, name: &str, value: Value) -> Request {
        self.add(OPERATION, name, vec![value])
    }

    pub fn printer_attr(self, name: &str, value: Value) -> Request {
        self.add(PRINTER, name, vec![value])
    }

    pub fn requested(self, names: &[&str]) -> Request {
        self.add(
            OPERATION,
            "requested-attributes",
            names.iter().map(|n| Value::keyword(n)).collect(),
        )
    }

    pub fn with_data(mut self, data: Vec<u8>) -> Request {
        self.data = data;
        self
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = self.encode_head();
        out.extend_from_slice(&self.data);
        out
    }

    /// The message up to the document.
    pub fn encode_head(&self) -> Vec<u8> {
        let mut out = vec![2, 0];
        out.extend_from_slice(&self.op.to_be_bytes());
        out.extend_from_slice(&1i32.to_be_bytes());
        for g in &self.groups {
            out.push(g.tag);
            for a in &g.attrs {
                encode_attr(&mut out, a);
            }
        }
        out.push(END);
        out
    }
}

fn put_str(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(&(s.len().min(u16::MAX as usize) as u16).to_be_bytes());
    out.extend_from_slice(&s[..s.len().min(u16::MAX as usize)]);
}

fn encode_attr(out: &mut Vec<u8>, a: &Attr) {
    for (i, v) in a.values.iter().enumerate() {
        let name = if i == 0 { a.name.as_bytes() } else { b"" };
        encode_value(out, name, v);
    }
}

fn encode_value(out: &mut Vec<u8>, name: &[u8], v: &Value) {
    let (tag, body): (u8, Vec<u8>) = match v {
        Value::Int(i) => (INTEGER, i.to_be_bytes().to_vec()),
        Value::Enum(i) => (ENUM, i.to_be_bytes().to_vec()),
        Value::Bool(b) => (BOOLEAN, vec![u8::from(*b)]),
        Value::Str(t, s) => (*t, s.as_bytes().to_vec()),
        Value::Octets(d) => (OCTETS, d.clone()),
        Value::Empty(t) => (*t, Vec::new()),
    };
    out.push(tag);
    put_str(out, name);
    put_str(out, &body);
}

/// Leaves out a document after the attributes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Response {
    pub status: u16,
    pub groups: Vec<Group>,
}

impl Response {
    pub fn ok(&self) -> bool {
        self.status < 0x0100
    }

    pub fn groups(&self, tag: u8) -> impl Iterator<Item = &Group> {
        self.groups.iter().filter(move |g| g.tag == tag)
    }

    pub fn first(&self, tag: u8) -> Option<&Group> {
        self.groups(tag).next()
    }

    /// status-message, which cupsd fills with why a request failed.
    pub fn message(&self) -> Option<&str> {
        self.first(OPERATION)?.str("status-message")
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ParseError(pub &'static str);

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ParseError> {
        let end = self.at.checked_add(n).ok_or(ParseError("overflow"))?;
        let s = self.b.get(self.at..end).ok_or(ParseError("truncated"))?;
        self.at = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, ParseError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, ParseError> {
        let s = self.take(2)?;
        Ok(u16::from_be_bytes([s[0], s[1]]))
    }
    fn chunk(&mut self) -> Result<&'a [u8], ParseError> {
        let n = self.u16()? as usize;
        self.take(n)
    }
    fn peek(&self) -> Option<u8> {
        self.b.get(self.at).copied()
    }
}

fn i32_of(s: &[u8]) -> Result<i32, ParseError> {
    s.get(..4)
        .map(|b| i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or(ParseError("short integer"))
}

fn utf8(s: &[u8]) -> String {
    String::from_utf8_lossy(s).into_owned()
}

fn decode_value(tag: u8, body: &[u8]) -> Result<Value, ParseError> {
    Ok(match tag {
        INTEGER => Value::Int(i32_of(body)?),
        ENUM => Value::Enum(i32_of(body)?),
        BOOLEAN => Value::Bool(body.first().is_some_and(|b| *b != 0)),
        TEXT_LANG | NAME_LANG => {
            // language length, language, text length, text
            let mut inner = Reader { b: body, at: 0 };
            inner.chunk()?;
            let t = if tag == TEXT_LANG { TEXT } else { NAME };
            Value::Str(t, utf8(inner.chunk()?))
        }
        0x10..=0x1f => Value::Empty(tag),
        0x40..=0x5f => Value::Str(tag, utf8(body)),
        _ => Value::Octets(body.to_vec()),
    })
}

pub fn parse(b: &[u8]) -> Result<Response, ParseError> {
    let mut r = Reader { b, at: 0 };
    r.take(2)?; // version
    let status = r.u16()?;
    r.take(4)?; // request id
    let mut groups: Vec<Group> = Vec::new();
    loop {
        let tag = r.u8()?;
        match tag {
            END => break,
            0x00..=0x0f => groups.push(Group { tag, attrs: Vec::new() }),
            _ => {
                let name = utf8(r.chunk()?);
                let body = r.chunk()?;
                let v = decode_value(tag, body)?;
                let g = groups.last_mut().ok_or(ParseError("attribute before any group"))?;
                if name.is_empty() {
                    // An additional value of the attribute before it, or a part of its collection.
                    match g.attrs.last_mut() {
                        Some(a) => a.values.push(v),
                        None => return Err(ParseError("additional value with no attribute")),
                    }
                } else {
                    g.attrs.push(Attr { name, values: vec![v] });
                }
            }
        }
        if r.peek().is_none() {
            break;
        }
    }
    Ok(Response { status, groups })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(req: &Request) -> Response {
        parse(&req.encode()).expect("parses")
    }

    #[test]
    fn a_request_encodes_its_header_and_groups() {
        let req =
            Request::new(0x400A).op_attr("printer-uri", Value::uri("ipp://localhost/printers/a"));
        let b = req.encode();
        assert_eq!(&b[..8], &[2, 0, 0x40, 0x0A, 0, 0, 0, 1]);
        assert_eq!(b[8], OPERATION);
        // attributes-charset: tag, name length 18, name, value length 5.
        assert_eq!(b[9], CHARSET);
        assert_eq!(&b[10..12], &[0, 18]);
        assert_eq!(&b[12..30], b"attributes-charset");
        assert_eq!(&b[30..32], &[0, 5]);
        assert_eq!(*b.last().unwrap(), END);
    }

    #[test]
    fn values_and_sets_survive_a_round_trip() {
        let req = Request::new(0x000B)
            .requested(&["printer-name", "printer-state"])
            .printer_attr("printer-is-shared", Value::Bool(true))
            .printer_attr("printer-state", Value::Enum(3))
            .printer_attr("job-k-octets", Value::Int(-7))
            .printer_attr("printer-info", Value::text("Front desk"));
        let r = round_trip(&req);
        assert_eq!(r.status, 0x000B);
        let op = r.first(OPERATION).unwrap();
        assert_eq!(op.strs("requested-attributes"), ["printer-name", "printer-state"]);
        let p = r.first(PRINTER).unwrap();
        assert_eq!(p.bool("printer-is-shared"), Some(true));
        assert_eq!(p.int("printer-state"), Some(3));
        assert_eq!(p.int("job-k-octets"), Some(-7));
        assert_eq!(p.str("printer-info"), Some("Front desk"));
        assert_eq!(p.str("missing"), None);
    }

    #[test]
    fn each_printer_is_a_group_of_its_own() {
        let mut req = Request::new(0);
        for name in ["one", "two"] {
            req.groups.push(Group {
                tag: PRINTER,
                attrs: vec![Attr { name: "printer-name".into(), values: vec![Value::name(name)] }],
            });
        }
        let r = round_trip(&req);
        let names: Vec<String> = r.groups(PRINTER).map(|g| g.string("printer-name")).collect();
        assert_eq!(names, ["one", "two"]);
    }

    #[test]
    fn text_with_a_language_reads_as_its_text_behind_a_collection() {
        let mut b = vec![2, 0, 0, 0, 0, 0, 0, 1, PRINTER];
        // media-col { media-size { x-dimension 1 } }
        b.extend_from_slice(b"\x34\0\x09media-col\0\0\x4a\0\0\0\x0amedia-size\x34\0\0\0\0");
        b.extend_from_slice(b"\x4a\0\0\0\x0bx-dimension\x21\0\0\0\x04\0\0\0\x01");
        b.extend_from_slice(b"\x37\0\0\0\0\x37\0\0\0\0");
        // printer-info as textWithLanguage "en" / "Lab".
        b.extend_from_slice(&[TEXT_LANG, 0, 12]);
        b.extend_from_slice(b"printer-info");
        b.extend_from_slice(&[0, 9, 0, 2, b'e', b'n', 0, 3, b'L', b'a', b'b']);
        b.push(END);
        let r = parse(&b).unwrap();
        assert!(r.ok());
        assert_eq!(r.first(PRINTER).unwrap().str("printer-info"), Some("Lab"));
    }

    #[test]
    fn a_short_message_is_an_error_not_a_panic() {
        assert!(parse(&[2, 0, 0]).is_err());
        let mut b = Request::new(0).encode();
        b.truncate(20);
        assert!(parse(&b).is_err());
    }
}

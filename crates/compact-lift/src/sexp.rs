//! Reader for the s-expressions compactc prints with `--trace-passes`.
//!
//! The trace is Chez Scheme's `pretty-print` of each pass's unparsed
//! intermediate language, so the reader covers exactly what that prints:
//! lists (`(...)`, `[...]`), strings, `#t` / `#f`, bytevectors
//! (`#vu8(...)`), and atoms. Atoms include numbers of any size and
//! compiler identifiers, which print as `%name.N` or, for a gensym,
//! `%#{name unique}.N`.

use std::fmt;

/// One printed datum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sexp {
    Atom(String),
    Str(String),
    Bool(bool),
    Bytes(Vec<u8>),
    List(Vec<Sexp>),
}

/// Where and why reading failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadError {
    pub offset: usize,
    pub message: String,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "at byte {}: {}", self.offset, self.message)
    }
}

impl std::error::Error for ReadError {}

impl Sexp {
    #[must_use]
    pub fn as_atom(&self) -> Option<&str> {
        match self {
            Self::Atom(a) => Some(a),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_list(&self) -> Option<&[Sexp]> {
        match self {
            Self::List(items) => Some(items),
            _ => None,
        }
    }

    /// The head atom of a list, `(head ...)`.
    #[must_use]
    pub fn head(&self) -> Option<&str> {
        self.as_list()?.first()?.as_atom()
    }
}

impl fmt::Display for Sexp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Atom(a) => f.write_str(a),
            Self::Str(s) => write!(f, "{s:?}"),
            Self::Bool(b) => f.write_str(if *b { "#t" } else { "#f" }),
            Self::Bytes(b) => {
                f.write_str("#vu8(")?;
                for (i, byte) in b.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" ")?;
                    }
                    write!(f, "{byte}")?;
                }
                f.write_str(")")
            }
            Self::List(items) => {
                f.write_str("(")?;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" ")?;
                    }
                    write!(f, "{item}")?;
                }
                f.write_str(")")
            }
        }
    }
}

/// Read every datum in `text`.
///
/// # Errors
///
/// On unbalanced brackets, an unterminated string, or a malformed
/// bytevector.
pub fn read_all(text: &str) -> Result<Vec<Sexp>, ReadError> {
    let mut reader = Reader {
        src: text.as_bytes(),
        pos: 0,
    };
    let mut out = Vec::new();
    loop {
        reader.skip_space();
        if reader.pos >= reader.src.len() {
            return Ok(out);
        }
        out.push(reader.datum()?);
    }
}

struct Reader<'a> {
    src: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn err<T>(&self, message: impl Into<String>) -> Result<T, ReadError> {
        Err(ReadError {
            offset: self.pos,
            message: message.into(),
        })
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn skip_space(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() {
                self.pos += 1;
            } else if c == b';' {
                while self.peek().is_some_and(|c| c != b'\n') {
                    self.pos += 1;
                }
            } else {
                return;
            }
        }
    }

    fn datum(&mut self) -> Result<Sexp, ReadError> {
        self.skip_space();
        match self.peek() {
            None => self.err("unexpected end of input"),
            Some(b'(' | b'[') => self.list(),
            Some(b')' | b']') => self.err("unbalanced closing bracket"),
            Some(b'"') => self.string(),
            Some(b'#') if self.src[self.pos..].starts_with(b"#vu8") => self.bytevector(),
            Some(_) => Ok(self.atom()),
        }
    }

    fn list(&mut self) -> Result<Sexp, ReadError> {
        let close = if self.peek() == Some(b'(') {
            b')'
        } else {
            b']'
        };
        self.pos += 1;
        let mut items = Vec::new();
        loop {
            self.skip_space();
            match self.peek() {
                None => return self.err("unterminated list"),
                Some(c) if c == close => {
                    self.pos += 1;
                    return Ok(Sexp::List(items));
                }
                Some(b')' | b']') => return self.err("mismatched closing bracket"),
                Some(_) => items.push(self.datum()?),
            }
        }
    }

    fn string(&mut self) -> Result<Sexp, ReadError> {
        self.pos += 1;
        let mut out = Vec::new();
        loop {
            match self.peek() {
                None => return self.err("unterminated string"),
                Some(b'"') => {
                    self.pos += 1;
                    let text = String::from_utf8(out).map_err(|e| ReadError {
                        offset: self.pos,
                        message: format!("string is not UTF-8: {e}"),
                    })?;
                    return Ok(Sexp::Str(text));
                }
                Some(b'\\') => {
                    self.pos += 1;
                    let escaped = match self.peek() {
                        Some(b'n') => b'\n',
                        Some(b't') => b'\t',
                        Some(b'r') => b'\r',
                        Some(b'0') => 0,
                        Some(c @ (b'\\' | b'"')) => c,
                        Some(c) => {
                            return self.err(format!("unknown string escape \\{}", c as char));
                        }
                        None => return self.err("unterminated string escape"),
                    };
                    out.push(escaped);
                    self.pos += 1;
                }
                Some(c) => {
                    out.push(c);
                    self.pos += 1;
                }
            }
        }
    }

    fn bytevector(&mut self) -> Result<Sexp, ReadError> {
        self.pos += "#vu8".len();
        self.skip_space();
        let Sexp::List(items) = self.list()? else {
            return self.err("#vu8 is not followed by a list");
        };
        let bytes = items
            .iter()
            .map(|b| b.as_atom().and_then(|a| a.parse::<u8>().ok()))
            .collect::<Option<Vec<u8>>>();
        match bytes {
            Some(bytes) => Ok(Sexp::Bytes(bytes)),
            None => self.err("#vu8 element is not a byte"),
        }
    }

    fn atom(&mut self) -> Sexp {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c == b'{' {
                // A gensym, `#{name unique}`, may hold a space.
                while self.peek().is_some_and(|c| c != b'}') {
                    self.pos += 1;
                }
                continue;
            }
            if c.is_ascii_whitespace() || matches!(c, b'(' | b')' | b'[' | b']' | b'"') {
                break;
            }
            self.pos += 1;
        }
        let text = String::from_utf8_lossy(&self.src[start..self.pos]).into_owned();
        match text.as_str() {
            "#t" => Sexp::Bool(true),
            "#f" => Sexp::Bool(false),
            _ => Sexp::Atom(text),
        }
    }
}

/// The datum printed under `pass_name:` in a `--trace-passes` transcript.
///
/// # Errors
///
/// When the pass is absent or its datum does not read.
pub fn pass_output(trace: &str, pass_name: &str) -> Result<Sexp, ReadError> {
    let header = format!("{pass_name}:");
    let mut lines = trace.lines();
    let mut offset = 0;
    for line in lines.by_ref() {
        offset += line.len() + 1;
        if line == header {
            break;
        }
    }
    if offset >= trace.len() {
        return Err(ReadError {
            offset: 0,
            message: format!("the trace has no `{header}` section"),
        });
    }
    let body: String = lines
        .take_while(|line| !is_pass_header(line))
        .flat_map(|line| [line, "\n"])
        .collect();
    let mut data = read_all(&body)?;
    match data.len() {
        1 => Ok(data.remove(0)),
        n => Err(ReadError {
            offset,
            message: format!("`{header}` printed {n} data, expected one"),
        }),
    }
}

/// A trace section header: a pass name alone on its line, `name:`.
fn is_pass_header(line: &str) -> bool {
    line.strip_suffix(':').is_some_and(|name| {
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_forms_the_trace_prints() {
        let text = r#"(const (%#{fields mtlyk9-1}.2 (tvector 4 (tfield (field-native))))
                        (default (tvector 4 (tfield (field-native)))))
                      (assert (== %x.3 452312848583266388373324160190187140051835877600158453279131187530910662655) "a \"quoted\" message")
                      [bracket #t #f]
                      (new (tstruct T (a (tbytes 2))) #vu8(106 117))"#;
        let data = read_all(text).unwrap();
        assert_eq!(data.len(), 4);
        assert_eq!(data[0].head(), Some("const"));
        let binding = &data[0].as_list().unwrap()[1].as_list().unwrap()[0];
        assert_eq!(binding.as_atom(), Some("%#{fields mtlyk9-1}.2"));
        let assert_items = data[1].as_list().unwrap();
        assert_eq!(
            assert_items[2],
            Sexp::Str("a \"quoted\" message".to_owned())
        );
        assert_eq!(
            data[2],
            Sexp::List(vec![
                Sexp::Atom("bracket".to_owned()),
                Sexp::Bool(true),
                Sexp::Bool(false)
            ])
        );
        assert_eq!(data[3].as_list().unwrap()[2], Sexp::Bytes(vec![106, 117]));
    }

    #[test]
    fn a_bytevector_may_be_separated_from_its_list() {
        assert_eq!(
            read_all("#vu8 (1 2)").unwrap(),
            vec![Sexp::Bytes(vec![1, 2])]
        );
    }

    #[test]
    fn rejects_unbalanced_input() {
        assert!(read_all("(a (b)").is_err());
        assert!(read_all("(a ]").is_err());
        assert!(read_all("\"open").is_err());
    }

    #[test]
    fn extracts_one_pass_from_a_trace() {
        let trace = "infer-types:\n(program (a))\nprepare-for-typescript:\n(program\n  (b 1))\nprint-typescript:\n(program (c))\n";
        let p = pass_output(trace, "prepare-for-typescript").unwrap();
        assert_eq!(p.to_string(), "(program (b 1))");
        assert!(pass_output(trace, "missing-pass").is_err());
    }
}

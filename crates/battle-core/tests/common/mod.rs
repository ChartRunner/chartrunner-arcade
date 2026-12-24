//! Just enough JSON for the test vectors, so the crate stays without dependencies.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    /// Digits as they stand in the file. No vector has a fraction.
    Num(String),
    Str(String),
    List(Vec<Json>),
    Map(Vec<(String, Json)>),
}
impl Json {
    pub fn parse(text: &str) -> Json {
        let mut at = 0;
        let v = value(text.as_bytes(), &mut at);
        skip(text.as_bytes(), &mut at);
        assert_eq!(at, text.len(), "something stands after the end");
        v
    }
    pub fn get(&self, key: &str) -> &Json {
        self.find(key).unwrap_or_else(|| panic!("{key} is missing"))
    }
    pub fn find(&self, key: &str) -> Option<&Json> {
        let Json::Map(m) = self else {
            panic!("not a map: {self:?}")
        };
        m.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
    pub fn list(&self) -> &[Json] {
        let Json::List(l) = self else {
            panic!("not a list: {self:?}")
        };
        l
    }
    pub fn text(&self) -> &str {
        match self {
            Json::Str(s) | Json::Num(s) => s,
            _ => panic!("no text: {self:?}"),
        }
    }
    pub fn num<T: std::str::FromStr>(&self) -> T {
        self.text()
            .parse()
            .unwrap_or_else(|_| panic!("no such number: {self:?}"))
    }
    pub fn some(&self) -> Option<&Json> {
        (*self != Json::Null).then_some(self)
    }
}

fn skip(b: &[u8], at: &mut usize) {
    while b.get(*at).is_some_and(|c| c.is_ascii_whitespace()) {
        *at += 1;
    }
}
fn eat(b: &[u8], at: &mut usize, c: u8) -> bool {
    skip(b, at);
    let hit = b.get(*at) == Some(&c);
    *at += usize::from(hit);
    hit
}
fn items<T>(
    b: &[u8],
    at: &mut usize,
    end: u8,
    mut one: impl FnMut(&[u8], &mut usize) -> T,
) -> Vec<T> {
    let mut out = vec![];
    if eat(b, at, end) {
        return out;
    }
    loop {
        out.push(one(b, at));
        if eat(b, at, end) {
            return out;
        }
        assert!(eat(b, at, b','), "a comma is missing at {at}");
    }
}
fn string(b: &[u8], at: &mut usize) -> String {
    assert!(eat(b, at, b'"'), "text expected at {at}");
    let from = *at;
    while b[*at] != b'"' {
        assert_ne!(b[*at], b'\\', "no vector has an escaped sign");
        *at += 1;
    }
    *at += 1;
    String::from_utf8(b[from..*at - 1].to_vec()).unwrap()
}
fn value(b: &[u8], at: &mut usize) -> Json {
    skip(b, at);
    match b[*at] {
        b'{' => {
            *at += 1;
            Json::Map(items(b, at, b'}', |b, at| {
                let k = string(b, at);
                assert!(eat(b, at, b':'));
                (k, value(b, at))
            }))
        }
        b'[' => {
            *at += 1;
            Json::List(items(b, at, b']', value))
        }
        b'"' => Json::Str(string(b, at)),
        _ => {
            let from = *at;
            while b
                .get(*at)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'-')
            {
                *at += 1;
            }
            match std::str::from_utf8(&b[from..*at]).unwrap() {
                "null" => Json::Null,
                "true" => Json::Bool(true),
                "false" => Json::Bool(false),
                n => Json::Num(n.into()),
            }
        }
    }
}

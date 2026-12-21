// Shared by the VM and generated native programs.
pub fn json_field(input: &str, key: &str) -> Result<String, String> {
    struct Reader<'a> {
        s: &'a str,
        p: usize,
    }
    impl<'a> Reader<'a> {
        fn ws(&mut self) {
            while self
                .s
                .as_bytes()
                .get(self.p)
                .is_some_and(|b| b" \n\r\t".contains(b))
            {
                self.p += 1;
            }
        }
        fn eat(&mut self, c: u8) -> bool {
            self.ws();
            if self.s.as_bytes().get(self.p) == Some(&c) {
                self.p += 1;
                true
            } else {
                false
            }
        }
        fn string(&mut self) -> Result<String, String> {
            if !self.eat(b'"') {
                return Err("Expected JSON text".into());
            }
            let mut out = String::new();
            loop {
                let c = self.s[self.p..]
                    .chars()
                    .next()
                    .ok_or("kapanmamis JSON metni")?;
                self.p += c.len_utf8();
                match c {
                    '"' => return Ok(out),
                    '\\' => {
                        let e = self.s[self.p..]
                            .chars()
                            .next()
                            .ok_or("Invalid JSON escape")?;
                        self.p += e.len_utf8();
                        out.push(match e {
                            '"' => '"',
                            '\\' => '\\',
                            '/' => '/',
                            'b' => '\u{8}',
                            'f' => '\u{c}',
                            'n' => '\n',
                            'r' => '\r',
                            't' => '\t',
                            'u' => {
                                let first = self.hex4()?;
                                let code = if (0xd800..=0xdbff).contains(&first) {
                                    if !self.s[self.p..].starts_with("\\u") {
                                        return Err("Invalid JSON surrogate".into());
                                    }
                                    self.p += 2;
                                    let second = self.hex4()?;
                                    if !(0xdc00..=0xdfff).contains(&second) {
                                        return Err("Invalid JSON surrogate".into());
                                    }
                                    0x10000 + ((first - 0xd800) << 10) + second - 0xdc00
                                } else {
                                    first
                                };
                                char::from_u32(code).ok_or("Invalid JSON Unicode")?
                            }
                            _ => return Err("Invalid JSON escape".into()),
                        });
                    }
                    c if c < ' ' => return Err("JSON kontrol karakteri".into()),
                    _ => out.push(c),
                }
            }
        }
        fn hex4(&mut self) -> Result<u32, String> {
            let end = self.p + 4;
            let digits = self.s.get(self.p..end).ok_or("Invalid JSON Unicode")?;
            let value = u32::from_str_radix(digits, 16).map_err(|_| "Invalid JSON Unicode")?;
            self.p = end;
            Ok(value)
        }
        fn value(&mut self, depth: usize) -> Result<(usize, usize, Option<String>), String> {
            if depth > 128 {
                return Err("JSON nesting limit exceeded".into());
            }
            self.ws();
            let start = self.p;
            let mut decoded = None;
            match self.s.as_bytes().get(self.p).copied() {
                Some(b'"') => decoded = Some(self.string()?),
                Some(b'{') => {
                    self.p += 1;
                    if !self.eat(b'}') {
                        loop {
                            self.string()?;
                            if !self.eat(b':') {
                                return Err("Expected ':' in JSON".into());
                            }
                            self.value(depth + 1)?;
                            if self.eat(b'}') {
                                break;
                            }
                            if !self.eat(b',') {
                                return Err("Expected ',' in JSON".into());
                            }
                        }
                    }
                }
                Some(b'[') => {
                    self.p += 1;
                    if !self.eat(b']') {
                        loop {
                            self.value(depth + 1)?;
                            if self.eat(b']') {
                                break;
                            }
                            if !self.eat(b',') {
                                return Err("Expected ',' in JSON".into());
                            }
                        }
                    }
                }
                _ => {
                    while self
                        .s
                        .as_bytes()
                        .get(self.p)
                        .is_some_and(|b| !b" \n\r\t,]}".contains(b))
                    {
                        self.p += 1;
                    }
                    let atom = &self.s[start..self.p];
                    if atom != "true" && atom != "false" && atom != "null" && !valid_number(atom) {
                        return Err("Invalid JSON value".into());
                    }
                }
            }
            Ok((start, self.p, decoded))
        }
    }
    fn valid_number(s: &str) -> bool {
        let b = s.as_bytes();
        let mut i = usize::from(b.first() == Some(&b'-'));
        if b.get(i) == Some(&b'0') {
            i += 1;
        } else {
            let start = i;
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            if i == start {
                return false;
            }
        }
        if b.get(i) == Some(&b'.') {
            i += 1;
            let start = i;
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            if i == start {
                return false;
            }
        }
        if matches!(b.get(i), Some(b'e' | b'E')) {
            i += 1;
            if matches!(b.get(i), Some(b'+' | b'-')) {
                i += 1;
            }
            let start = i;
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            if i == start {
                return false;
            }
        }
        i == b.len()
    }
    let mut r = Reader { s: input, p: 0 };
    if !r.eat(b'{') {
        return Err("Expected a JSON object".into());
    }
    let mut found = None;
    if !r.eat(b'}') {
        loop {
            let name = r.string()?;
            if !r.eat(b':') {
                return Err("Expected ':' in JSON".into());
            }
            let (start, end, decoded) = r.value(0)?;
            if name == key {
                found = Some(decoded.unwrap_or_else(|| input[start..end].to_string()));
            }
            if r.eat(b'}') {
                break;
            }
            if !r.eat(b',') {
                return Err("Expected ',' in JSON".into());
            }
        }
    }
    r.ws();
    if r.p != input.len() {
        return Err("Unexpected data after JSON".into());
    }
    found.ok_or_else(|| format!("JSON key not found: {}", key))
}

//! Valve's text key-value format: libraryfolders.vdf, appmanifest_*.acf, toolmanifest.vdf. Quoted or bare tokens,
//! nested `{ }` blocks, `//` comments. Never fails on a damaged file: it gives what it could read up to there.

use std::path::Path;

/// Nothing Steam writes in this format is near this size (the largest seen was under 100 KB).
const MAX_FILE: u64 = 4 << 20;
/// Blocks nested deeper than this are skipped (the deepest real file has about six levels).
const MAX_DEPTH: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Str(String),
    Block(Vec<(String, Val)>),
}

impl Val {
    /// The pairs of a block, in file order; none for a string.
    pub fn pairs(&self) -> &[(String, Val)] {
        match self {
            Val::Block(pairs) => pairs,
            Val::Str(_) => &[],
        }
    }

    /// The first value under `key`. Keys compare without case: clients have written both "Universe" and "universe".
    pub fn get(&self, key: &str) -> Option<&Val> {
        self.pairs().iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v)
    }

    /// The string under `key`, if it is one.
    pub fn str(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Val::Str(s) => Some(s),
            Val::Block(_) => None,
        }
    }
}

enum Token {
    Open,
    Close,
    /// A string, and whether it was quoted (a bare `[$WIN32]` is a condition, a quoted one is text).
    Text(String, bool),
}

fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {}
            '{' => out.push(Token::Open),
            '}' => out.push(Token::Close),
            '/' if chars.peek() == Some(&'/') => while chars.next().is_some_and(|c| c != '\n') {},
            '"' => {
                let mut s = String::new();
                // a quote that never closes takes the rest of the file: what came before it still counts
                while let Some(c) = chars.next().filter(|c| *c != '"') {
                    match (c, chars.peek().copied()) {
                        ('\\', Some(e @ ('\\' | '"'))) => {
                            s.push(e);
                            chars.next();
                        }
                        ('\\', Some(e @ ('n' | 't'))) => {
                            s.push(if e == 'n' { '\n' } else { '\t' });
                            chars.next();
                        }
                        // an escape Steam doesn't have keeps both characters
                        _ => s.push(c),
                    }
                }
                out.push(Token::Text(s, true));
            }
            c => {
                let mut s = String::from(c);
                while let Some(c) = chars.next_if(|c| !c.is_whitespace() && !matches!(c, '{' | '}' | '"')) {
                    s.push(c);
                }
                out.push(Token::Text(s, false));
            }
        }
    }
    out
}

/// The pairs from `at` to the block's closing brace (or the end of the file), moving `at` past it.
fn block(tokens: &[Token], at: &mut usize, depth: usize) -> Vec<(String, Val)> {
    let mut out = Vec::new();
    while let Some(token) = tokens.get(*at) {
        *at += 1;
        let key = match token {
            Token::Close => break,
            Token::Open => continue, // a block without a key: its pairs join this one
            Token::Text(s, quoted) if !quoted && s.starts_with('[') => continue, // a platform condition
            Token::Text(s, _) => s.clone(),
        };
        match tokens.get(*at) {
            Some(Token::Open) => {
                *at += 1;
                if depth < MAX_DEPTH {
                    out.push((key, Val::Block(block(tokens, at, depth + 1))));
                } else {
                    // too deep to be a real file: step over it without recursing
                    let mut open = 1;
                    while open > 0 && *at < tokens.len() {
                        open += match tokens[*at] {
                            Token::Open => 1,
                            Token::Close => -1,
                            Token::Text(..) => 0,
                        };
                        *at += 1;
                    }
                }
            }
            Some(Token::Text(value, _)) => {
                *at += 1;
                out.push((key, Val::Str(value.clone())));
            }
            // a key with nothing after it
            Some(Token::Close) | None => {}
        }
    }
    out
}

/// The file's top-level pairs as one block.
pub fn parse(text: &str) -> Val {
    Val::Block(block(&tokens(text), &mut 0, 0))
}

/// Reads and parses a file; the error says why it couldn't be read.
pub fn read(path: &Path) -> Result<Val, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_FILE {
        return Err(format!("it is {} MB, far larger than Steam writes", size >> 20));
    }
    Ok(parse(&String::from_utf8_lossy(&std::fs::read(path).map_err(|e| e.to_string())?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_files_parse() {
        // tabs, nesting, an empty block, an escaped quote and backslashes, a name with a trademark sign
        let acf = "\"AppState\"\n{\n\t\"appid\"\t\t\"1234560\"\n\t\"Universe\"\t\t\"1\"\n\t\"name\"\t\t\"Example \\\"Quest\\\"™\"\n\t\"installdir\"\t\t\"Example Quest\"\n\t\"InstalledDepots\"\n\t{\n\t\t\"1234561\"\n\t\t{\n\t\t\t\"manifest\"\t\t\"1111\"\n\t\t}\n\t}\n\t\"UserConfig\"\n\t{\n\t}\n\t\"InstallScripts\"\n\t{\n\t\t\"1234561\"\t\t\"_CommonRedist\\\\vcredist\\\\installscript.vdf\"\n\t}\n}\n";
        let v = parse(acf);
        let app = v.get("appstate").expect("keys compare without case");
        assert_eq!((app.str("appid"), app.str("universe"), app.str("name")), (Some("1234560"), Some("1"), Some("Example \"Quest\"™")));
        assert_eq!(app.get("InstalledDepots").and_then(|d| d.get("1234561")).and_then(|d| d.str("manifest")), Some("1111"));
        assert_eq!(app.get("UserConfig"), Some(&Val::Block(vec![])));
        assert_eq!(app.get("InstallScripts").and_then(|s| s.str("1234561")), Some("_CommonRedist\\vcredist\\installscript.vdf"));
        assert_eq!((app.str("InstalledDepots"), app.str("missing")), (None, None), "a block is not a string");
    }

    #[test]
    fn the_edge_cases_parse() {
        // a byte-order mark, CRLF, comments, two-space indents, bare tokens, a platform condition, unknown escapes
        let v = parse("\u{feff}// Generated file, do not edit\r\n\"manifest\"\r\n{\r\n  \"version\" \"2\" // trailing\r\n  commandline \"/proton %verb%\"\r\n  \"only\" \"windows\" [$WIN32]\r\n  \"path\" \"D:\\\\Steam\\xLibrary\\n\"\r\n  \"dup\" \"first\"\r\n  \"dup\" \"second\"\r\n}\r\n");
        let m = v.get("manifest").unwrap();
        assert_eq!((m.str("version"), m.str("commandline"), m.str("only")), (Some("2"), Some("/proton %verb%"), Some("windows")));
        assert_eq!(m.str("path"), Some("D:\\Steam\\xLibrary\n"), "an unknown escape keeps both characters");
        assert_eq!(m.str("dup"), Some("first"), "the first of two equal keys wins");
        assert_eq!(m.pairs().len(), 6, "the condition is not a pair: {m:?}");
    }

    #[test]
    fn damaged_files_give_what_was_read() {
        // cut off inside a block, inside a quote, after a key; stray braces; nothing at all
        let cut = parse("\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"/home/alex/.local/share/Steam\"\n\t\t\"label\"\t\t\"unfin");
        assert_eq!(cut.get("libraryfolders").and_then(|l| l.get("0")).and_then(|l| l.str("path")), Some("/home/alex/.local/share/Steam"));
        assert_eq!(parse("\"a\" \"1\" \"b\"").pairs().len(), 1);
        assert_eq!(parse("} } \"a\" \"1\"").pairs().len(), 0, "a stray brace ends the file's block");
        assert_eq!(parse("{ \"a\" \"1\" }").str("a"), Some("1"));
        for empty in ["", "\u{feff}", "// only a comment", "\"", "{{{{"] {
            assert_eq!(parse(empty).pairs().len(), 0, "{empty:?}");
        }
        // nesting far deeper than any real file doesn't overflow the stack, and what follows it is still read
        let deep = format!("{}\"x\" \"1\"{} \"after\" \"2\"", "\"k\" { ".repeat(5000), " }".repeat(5000));
        assert_eq!(parse(&deep).str("after"), Some("2"));
        assert_eq!(parse(&"\"k\" { ".repeat(100_000)).pairs().len(), 1);
    }
}

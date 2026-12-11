//! A small regular-expression engine, implemented with only the standard
//! library. It covers the everyday patterns needed by scripts: literals, `.`,
//! character classes, anchors, groups, alternation and the usual quantifiers.
//!
//! The API is `test(pattern, text[, flags])`, `match(pattern, text[, flags])`
//! and `replace(pattern, text, replacement[, flags])`. Flags are a string of
//! `i` (case-insensitive), `m` (anchors match line boundaries) and `g` (accepted
//! for familiarity; `match` and `replace` always return/replace every match).
//! `match` returns an array of matched strings; capture groups can be used in
//! the replacement as `$1` ... `$9` (`$0` is the whole match).

#[cfg(test)]
use crate::modules::support::call_native;
use crate::runtime::native;
use crate::value::Value;
use std::collections::{BTreeMap, HashSet};

const MAX_PATTERN_CHARS: usize = 2_048;
const MAX_TEXT_CHARS: usize = 100_000;
const STEP_BUDGET: usize = 1_000_000;
const MAX_MATCHES: usize = 10_000;

#[derive(Clone, Debug)]
enum ClassItem {
    Char(char),
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
}

#[derive(Clone, Debug)]
struct CharClass {
    negated: bool,
    items: Vec<ClassItem>,
}

#[derive(Clone, Debug)]
enum Ast {
    Empty,
    Literal(char),
    Any,
    Start,
    End,
    Class(CharClass),
    Group(usize, Box<Ast>),
    Sequence(Vec<Ast>),
    Alternate(Vec<Ast>),
    // node, minimum, maximum, greedy
    Repeat(Box<Ast>, usize, Option<usize>, bool),
}

#[derive(Clone, Copy, Default)]
struct Flags {
    ignore_case: bool,
    global: bool,
    multiline: bool,
}

#[derive(Clone, Debug)]
enum Inst {
    Char(char),
    Any,
    Class(CharClass),
    Start,
    End,
    Save(usize),
    Split(usize, usize),
    Jump(usize),
    Match,
}

struct Program {
    insts: Vec<Inst>,
    slots: usize,
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    groups: usize,
}

impl Parser {
    fn new(pattern: &str) -> Result<Self, String> {
        let chars: Vec<char> = pattern.chars().collect();
        if chars.len() > MAX_PATTERN_CHARS {
            return Err("regex pattern is too long".to_string());
        }
        Ok(Self {
            chars,
            pos: 0,
            groups: 0,
        })
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn parse(mut self) -> Result<(Program, usize), String> {
        let ast = self.alternation()?;
        if let Some(ch) = self.peek() {
            return Err(format!("regex has an unmatched '{ch}'"));
        }
        let mut compiler = Compiler::default();
        // Slots 0 and 1 always hold the extent of the whole match; capture
        // groups start at slot 2.
        compiler.insts.push(Inst::Save(0));
        compiler.emit(&ast);
        compiler.insts.push(Inst::Save(1));
        compiler.slots = compiler.slots.max(2);
        compiler.insts.push(Inst::Match);
        Ok((
            Program {
                insts: compiler.insts,
                slots: compiler.slots,
            },
            self.groups,
        ))
    }

    fn alternation(&mut self) -> Result<Ast, String> {
        let mut branches = vec![self.sequence()?];
        while self.peek() == Some('|') {
            self.pos += 1;
            branches.push(self.sequence()?);
        }
        if branches.len() == 1 {
            Ok(branches.pop().unwrap())
        } else {
            Ok(Ast::Alternate(branches))
        }
    }

    fn sequence(&mut self) -> Result<Ast, String> {
        let mut nodes = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ')' || ch == '|' {
                break;
            }
            let atom = self.atom()?;
            nodes.push(self.quantifier(atom)?);
        }
        match nodes.len() {
            0 => Ok(Ast::Empty),
            1 => Ok(nodes.pop().unwrap()),
            _ => Ok(Ast::Sequence(nodes)),
        }
    }

    fn atom(&mut self) -> Result<Ast, String> {
        match self.next() {
            Some('(') => {
                self.groups += 1;
                let index = self.groups;
                let inner = self.alternation()?;
                if self.next() != Some(')') {
                    return Err("regex has an unclosed '('".to_string());
                }
                Ok(Ast::Group(index, Box::new(inner)))
            }
            Some('[') => self.char_class(),
            Some('.') => Ok(Ast::Any),
            Some('^') => Ok(Ast::Start),
            Some('$') => Ok(Ast::End),
            Some('\\') => self.escape(),
            Some('*') | Some('+') | Some('?') => Err(format!(
                "regex quantifier '{}' has nothing to repeat",
                self.chars[self.pos - 1]
            )),
            Some(ch) => Ok(Ast::Literal(ch)),
            None => Ok(Ast::Empty),
        }
    }

    fn escape(&mut self) -> Result<Ast, String> {
        let ch = self
            .next()
            .ok_or_else(|| "regex ends with a trailing backslash".to_string())?;
        Ok(match ch {
            'd' => Ast::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Digit(true)],
            }),
            'D' => Ast::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Digit(false)],
            }),
            'w' => Ast::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Word(true)],
            }),
            'W' => Ast::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Word(false)],
            }),
            's' => Ast::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Space(true)],
            }),
            'S' => Ast::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Space(false)],
            }),
            'n' => Ast::Literal('\n'),
            't' => Ast::Literal('\t'),
            'r' => Ast::Literal('\r'),
            other => Ast::Literal(other),
        })
    }

    fn char_class(&mut self) -> Result<Ast, String> {
        let negated = self.peek() == Some('^');
        if negated {
            self.pos += 1;
        }
        let mut items = Vec::new();
        let mut first = true;
        loop {
            match self.next() {
                Some(']') if !first => break,
                Some('\\') => {
                    let ch = self
                        .next()
                        .ok_or_else(|| "regex ends inside a character class".to_string())?;
                    let item = match ch {
                        'd' => ClassItem::Digit(true),
                        'D' => ClassItem::Digit(false),
                        'w' => ClassItem::Word(true),
                        'W' => ClassItem::Word(false),
                        's' => ClassItem::Space(true),
                        'S' => ClassItem::Space(false),
                        'n' => ClassItem::Char('\n'),
                        't' => ClassItem::Char('\t'),
                        'r' => ClassItem::Char('\r'),
                        other => ClassItem::Char(other),
                    };
                    items.push(item);
                }
                Some(ch) => {
                    if self.peek() == Some('-')
                        && self.chars.get(self.pos + 1).copied() != Some(']')
                    {
                        self.pos += 1;
                        let end = self
                            .next()
                            .ok_or_else(|| "regex ends inside a character range".to_string())?;
                        if end < ch {
                            return Err("regex character range is backwards".to_string());
                        }
                        items.push(ClassItem::Range(ch, end));
                    } else {
                        items.push(ClassItem::Char(ch));
                    }
                }
                None => return Err("regex has an unclosed character class".to_string()),
            }
            first = false;
        }
        if items.is_empty() {
            return Err("regex character class is empty".to_string());
        }
        Ok(Ast::Class(CharClass { negated, items }))
    }

    fn quantifier(&mut self, atom: Ast) -> Result<Ast, String> {
        let (min, max) = match self.peek() {
            Some('*') => {
                self.pos += 1;
                (0, None)
            }
            Some('+') => {
                self.pos += 1;
                (1, None)
            }
            Some('?') => {
                self.pos += 1;
                (0, Some(1))
            }
            Some('{') => match self.braced_count()? {
                Some(bounds) => bounds,
                None => return Ok(atom),
            },
            _ => return Ok(atom),
        };
        if max.is_some_and(|upper| min > upper) || min > 1_000 || max.is_some_and(|n| n > 1_000) {
            return Err("regex repetition count is out of range".to_string());
        }
        let greedy = if self.peek() == Some('?') {
            self.pos += 1;
            false
        } else {
            true
        };
        Ok(Ast::Repeat(Box::new(atom), min, max, greedy))
    }

    /// Parse `{n}`, `{n,}` or `{n,m}`. A brace group that is not a valid
    /// quantifier is left alone so `{` can still be used as a literal.
    fn braced_count(&mut self) -> Result<Option<(usize, Option<usize>)>, String> {
        let start = self.pos;
        self.pos += 1;
        let read_number = |parser: &mut Self| -> Option<usize> {
            let from = parser.pos;
            while parser.peek().is_some_and(|c| c.is_ascii_digit()) {
                parser.pos += 1;
            }
            if from == parser.pos {
                None
            } else {
                parser.chars[from..parser.pos]
                    .iter()
                    .collect::<String>()
                    .parse()
                    .ok()
            }
        };
        let Some(min) = read_number(self) else {
            self.pos = start;
            return Ok(None);
        };
        let max = if self.peek() == Some(',') {
            self.pos += 1;
            if self.peek() == Some('}') {
                None
            } else {
                match read_number(self) {
                    Some(n) => Some(n),
                    None => {
                        self.pos = start;
                        return Ok(None);
                    }
                }
            }
        } else {
            Some(min)
        };
        if self.next() != Some('}') {
            self.pos = start;
            return Ok(None);
        }
        Ok(Some((min, max)))
    }
}

#[derive(Default)]
struct Compiler {
    insts: Vec<Inst>,
    slots: usize,
}

impl Compiler {
    fn emit(&mut self, ast: &Ast) {
        match ast {
            Ast::Empty => {}
            Ast::Literal(ch) => self.insts.push(Inst::Char(*ch)),
            Ast::Any => self.insts.push(Inst::Any),
            Ast::Start => self.insts.push(Inst::Start),
            Ast::End => self.insts.push(Inst::End),
            Ast::Class(class) => self.insts.push(Inst::Class(class.clone())),
            Ast::Group(index, inner) => {
                let slot = index * 2;
                self.slots = self.slots.max(slot + 2);
                self.insts.push(Inst::Save(slot));
                self.emit(inner);
                self.insts.push(Inst::Save(slot + 1));
            }
            Ast::Sequence(nodes) => {
                for node in nodes {
                    self.emit(node);
                }
            }
            Ast::Alternate(branches) => {
                let mut jumps = Vec::new();
                for (index, branch) in branches.iter().enumerate() {
                    if index + 1 < branches.len() {
                        let split = self.insts.len();
                        self.insts.push(Inst::Split(split + 1, usize::MAX));
                        self.emit(branch);
                        jumps.push(self.insts.len());
                        self.insts.push(Inst::Jump(usize::MAX));
                        self.patch(split, 1, self.insts.len());
                    } else {
                        self.emit(branch);
                    }
                }
                let end = self.insts.len();
                for jump in jumps {
                    if let Inst::Jump(target) = &mut self.insts[jump] {
                        *target = end;
                    }
                }
            }
            Ast::Repeat(node, min, max, greedy) => {
                for _ in 0..*min {
                    self.emit(node);
                }
                match max {
                    Some(upper) => {
                        let mut patches = Vec::new();
                        for _ in *min..*upper {
                            let split = self.insts.len();
                            self.insts.push(if *greedy {
                                Inst::Split(split + 1, usize::MAX)
                            } else {
                                Inst::Split(usize::MAX, split + 1)
                            });
                            if *greedy {
                                patches.push((split, 1));
                            } else {
                                patches.push((split, 0));
                            }
                            self.emit(node);
                        }
                        for (split, field) in patches {
                            self.patch(split, field, self.insts.len());
                        }
                    }
                    None => {
                        let split = self.insts.len();
                        self.insts.push(if *greedy {
                            Inst::Split(split + 1, usize::MAX)
                        } else {
                            Inst::Split(usize::MAX, split + 1)
                        });
                        self.emit(node);
                        self.insts.push(Inst::Jump(split));
                        let field = if *greedy { 1 } else { 0 };
                        self.patch(split, field, self.insts.len());
                    }
                }
            }
        }
    }

    fn patch(&mut self, index: usize, field: usize, target: usize) {
        if let Inst::Split(first, second) = &mut self.insts[index] {
            if field == 0 {
                *first = target;
            } else {
                *second = target;
            }
        }
    }
}

struct Matched {
    start: usize,
    end: usize,
    captures: Vec<Option<usize>>,
}

fn char_matches(expected: char, actual: char, flags: Flags) -> bool {
    expected == actual
        || (flags.ignore_case && expected.to_ascii_lowercase() == actual.to_ascii_lowercase())
}

fn item_matches(item: &ClassItem, ch: char, flags: Flags) -> bool {
    let folded = if flags.ignore_case {
        ch.to_ascii_lowercase()
    } else {
        ch
    };
    match item {
        ClassItem::Char(expected) => {
            char_matches(*expected, ch, flags)
                || (flags.ignore_case && expected.to_ascii_lowercase() == folded)
        }
        ClassItem::Range(left, right) => {
            if folded >= *left && folded <= *right {
                true
            } else if flags.ignore_case {
                let lo = left.to_ascii_lowercase();
                let hi = right.to_ascii_lowercase();
                folded >= lo && folded <= hi
            } else {
                false
            }
        }
        ClassItem::Digit(positive) => ch.is_ascii_digit() == *positive,
        ClassItem::Word(positive) => (ch.is_ascii_alphanumeric() || ch == '_') == *positive,
        ClassItem::Space(positive) => ch.is_whitespace() == *positive,
    }
}

fn class_matches(class: &CharClass, ch: char, flags: Flags) -> bool {
    let found = class.items.iter().any(|item| item_matches(item, ch, flags));
    if class.negated {
        !found
    } else {
        found
    }
}

/// Backtracking matcher over the compiled instruction list. `seen` prevents a
/// zero-width repetition (such as `(a*)*`) from spinning forever.
fn run(
    program: &Program,
    chars: &[char],
    start: usize,
    flags: Flags,
    budget: &mut usize,
) -> Result<Option<Vec<Option<usize>>>, String> {
    let mut stack: Vec<(usize, usize, Vec<Option<usize>>)> =
        vec![(0, start, vec![None; program.slots])];
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    while let Some((pc, pos, captures)) = stack.pop() {
        if *budget == 0 {
            return Err("regex pattern is too complex to evaluate".to_string());
        }
        *budget -= 1;
        if !seen.insert((pc, pos)) {
            continue;
        }
        match &program.insts[pc] {
            Inst::Char(expected) => {
                if chars
                    .get(pos)
                    .is_some_and(|ch| char_matches(*expected, *ch, flags))
                {
                    stack.push((pc + 1, pos + 1, captures));
                }
            }
            Inst::Any => {
                if chars.get(pos).is_some_and(|ch| *ch != '\n') {
                    stack.push((pc + 1, pos + 1, captures));
                }
            }
            Inst::Class(class) => {
                if chars
                    .get(pos)
                    .is_some_and(|ch| class_matches(class, *ch, flags))
                {
                    stack.push((pc + 1, pos + 1, captures));
                }
            }
            Inst::Start => {
                if pos == 0 || (flags.multiline && chars.get(pos.wrapping_sub(1)) == Some(&'\n')) {
                    stack.push((pc + 1, pos, captures));
                }
            }
            Inst::End => {
                if pos == chars.len() || (flags.multiline && chars.get(pos) == Some(&'\n')) {
                    stack.push((pc + 1, pos, captures));
                }
            }
            Inst::Save(slot) => {
                let mut next = captures;
                if *slot < next.len() {
                    next[*slot] = Some(pos);
                }
                stack.push((pc + 1, pos, next));
            }
            Inst::Split(first, second) => {
                stack.push((*second, pos, captures.clone()));
                stack.push((*first, pos, captures));
            }
            Inst::Jump(target) => stack.push((*target, pos, captures)),
            Inst::Match => return Ok(Some(captures)),
        }
    }
    Ok(None)
}

fn find_all(pattern: &str, text: &str, flags: Flags) -> Result<Vec<Matched>, String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > MAX_TEXT_CHARS {
        return Err("regex input text is too long".to_string());
    }
    let (program, _groups) = Parser::new(pattern)?.parse()?;
    let mut budget = STEP_BUDGET;
    let mut results = Vec::new();
    let mut pos = 0;
    while pos <= chars.len() {
        let Some(captures) = run(&program, &chars, pos, flags, &mut budget)? else {
            pos += 1;
            continue;
        };
        let start = captures.first().copied().flatten().unwrap_or(pos);
        let end = captures.get(1).copied().flatten().unwrap_or(pos);
        results.push(Matched {
            start: start.min(chars.len()),
            end: end.max(start).min(chars.len()),
            captures,
        });
        pos = if end > start { end } else { start + 1 };
        if results.len() >= MAX_MATCHES {
            break;
        }
    }
    Ok(results)
}

fn slice(chars: &[char], start: usize, end: usize) -> String {
    chars[start.min(chars.len())..end.max(start).min(chars.len())]
        .iter()
        .collect()
}

fn parse_flags(value: Option<&Value>) -> Result<Flags, String> {
    let text = match value {
        None => "",
        Some(Value::String(text)) => text.as_str(),
        Some(other) => {
            return Err(format!(
                "Type mismatch: expected a string as regex flags, found {}",
                other.type_name()
            ))
        }
    };
    let mut flags = Flags::default();
    for ch in text.chars() {
        match ch {
            'i' => flags.ignore_case = true,
            'g' => flags.global = true,
            'm' => flags.multiline = true,
            other => return Err(format!("Unknown regex flag '{other}'")),
        }
    }
    Ok(flags)
}

fn text_arg(args: &[Value], index: usize, function: &str) -> Result<String, String> {
    match args.get(index) {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(other) => Err(format!(
            "Type mismatch: expected a string as argument {} for {function}, found {}",
            index + 1,
            other.type_name()
        )),
        None => Err(format!(
            "{function} expects argument {} (a string)",
            index + 1
        )),
    }
}

fn expand_replacement(template: &str, chars: &[char], matched: &Matched) -> String {
    let bytes = template.as_bytes();
    let mut out = String::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'$' {
            let ch = template[index..].chars().next().unwrap();
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }
        if index + 1 < bytes.len() && bytes[index + 1] == b'$' {
            out.push('$');
            index += 2;
            continue;
        }
        if let Some(digit) = bytes.get(index + 1).copied().filter(|b| b.is_ascii_digit()) {
            let group = (digit - b'0') as usize;
            let start = matched.captures.get(group * 2).copied().flatten();
            let end = matched.captures.get(group * 2 + 1).copied().flatten();
            if let (Some(start), Some(end)) = (start, end) {
                out.push_str(&slice(chars, start, end));
            }
            index += 2;
            continue;
        }
        out.push('$');
        index += 1;
    }
    out
}

pub fn module() -> Value {
    let mut fields = BTreeMap::new();

    fields.insert(
        "test".to_string(),
        native("regex.test", |args| {
            let pattern = text_arg(args, 0, "regex.test")?;
            let text = text_arg(args, 1, "regex.test")?;
            let flags = parse_flags(args.get(2))?;
            Ok(Value::Bool(!find_all(&pattern, &text, flags)?.is_empty()))
        }),
    );

    fields.insert(
        "match".to_string(),
        native("regex.match", |args| {
            let pattern = text_arg(args, 0, "regex.match")?;
            let text = text_arg(args, 1, "regex.match")?;
            let flags = parse_flags(args.get(2))?;
            let chars: Vec<char> = text.chars().collect();
            let matches = find_all(&pattern, &text, flags)?
                .iter()
                .map(|found| Value::String(slice(&chars, found.start, found.end)))
                .collect();
            Ok(Value::new_array(matches))
        }),
    );

    fields.insert(
        "replace".to_string(),
        native("regex.replace", |args| {
            let pattern = text_arg(args, 0, "regex.replace")?;
            let text = text_arg(args, 1, "regex.replace")?;
            let replacement = text_arg(args, 2, "regex.replace")?;
            let flags = parse_flags(args.get(3))?;
            let chars: Vec<char> = text.chars().collect();
            let matches = find_all(&pattern, &text, flags)?;
            let mut out = String::new();
            let mut cursor = 0;
            for found in matches {
                out.extend(chars[cursor..found.start.min(chars.len())].iter());
                out.push_str(&expand_replacement(&replacement, &chars, &found));
                cursor = found.end;
            }
            out.extend(chars[cursor.min(chars.len())..].iter());
            Ok(Value::String(out))
        }),
    );

    fields.insert(
        "groups".to_string(),
        native("regex.groups", |args| {
            let pattern = text_arg(args, 0, "regex.groups")?;
            let text = text_arg(args, 1, "regex.groups")?;
            let flags = parse_flags(args.get(2))?;
            let chars: Vec<char> = text.chars().collect();
            let matches = find_all(&pattern, &text, flags)?;
            let Some(first) = matches.first() else {
                return Ok(Value::Null);
            };
            // Index 0 is the whole match, then one entry per capture group;
            // a group that did not take part in the match is null.
            let mut groups = vec![Value::String(slice(&chars, first.start, first.end))];
            for pair in first.captures.chunks(2).skip(1) {
                groups.push(
                    match (
                        pair.first().copied().flatten(),
                        pair.get(1).copied().flatten(),
                    ) {
                        (Some(start), Some(end)) => Value::String(slice(&chars, start, end)),
                        _ => Value::Null,
                    },
                );
            }
            Ok(Value::new_array(groups))
        }),
    );

    fields.insert(
        "split".to_string(),
        native("regex.split", |args| {
            let pattern = text_arg(args, 0, "regex.split")?;
            let text = text_arg(args, 1, "regex.split")?;
            let flags = parse_flags(args.get(2))?;
            let chars: Vec<char> = text.chars().collect();
            let mut pieces = Vec::new();
            let mut cursor = 0;
            for found in find_all(&pattern, &text, flags)? {
                // An empty match at either end would only add empty pieces.
                if found.start == found.end && (found.start == 0 || found.start >= chars.len()) {
                    continue;
                }
                pieces.push(Value::String(slice(&chars, cursor, found.start)));
                cursor = found.end;
            }
            pieces.push(Value::String(slice(&chars, cursor, chars.len())));
            Ok(Value::new_array(pieces))
        }),
    );

    fields.insert(
        "escape".to_string(),
        native("regex.escape", |args| {
            let text = text_arg(args, 0, "regex.escape")?;
            let mut out = String::with_capacity(text.len());
            for ch in text.chars() {
                if "\\.^$|?*+()[]{}".contains(ch) {
                    out.push('\\');
                }
                out.push(ch);
            }
            Ok(Value::String(out))
        }),
    );

    Value::new_object(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, args: &[Value]) -> Result<Value, String> {
        call_native(&module(), name, args)
    }

    fn text(s: &str) -> Value {
        Value::String(s.to_string())
    }

    #[test]
    fn test_supports_classes_anchors_and_quantifiers() {
        assert_eq!(
            call("test", &[text("^[a-z]+$"), text("hello")])
                .unwrap()
                .display(),
            "true"
        );
        assert_eq!(
            call("test", &[text("^[a-z]+$"), text("hello1")])
                .unwrap()
                .display(),
            "false"
        );
        assert_eq!(
            call("test", &[text("a.*c"), text("abbbc")])
                .unwrap()
                .display(),
            "true"
        );
        assert_eq!(
            call("test", &[text("gr(a|e)y"), text("grey")])
                .unwrap()
                .display(),
            "true"
        );
        assert_eq!(
            call("test", &[text("\\d{3}-\\d{2}"), text("123-45")])
                .unwrap()
                .display(),
            "true"
        );
        assert_eq!(
            call("test", &[text("^b"), text("a\nb"), text("m")])
                .unwrap()
                .display(),
            "true"
        );
    }

    #[test]
    fn match_returns_all_matches_and_honours_case_flag() {
        let found = call("match", &[text("[aeiou]"), text("hello world")])
            .unwrap()
            .display();
        assert_eq!(found, "[\"e\", \"o\", \"o\"]");
        let found = call("match", &[text("a."), text("Aa ab"), text("i")])
            .unwrap()
            .display();
        assert_eq!(found, "[\"Aa\", \"ab\"]");
        assert_eq!(
            call("match", &[text("z"), text("abc")]).unwrap().display(),
            "[]"
        );
    }

    #[test]
    fn replace_expands_capture_groups() {
        let result = call(
            "replace",
            &[
                text("(\\w+)@(\\w+)"),
                text("mail bob@example now"),
                text("$2 says $1"),
            ],
        )
        .unwrap();
        assert_eq!(result.display(), "mail example says bob now");
        let result = call("replace", &[text("cat"), text("cat cat"), text("dog")]).unwrap();
        assert_eq!(result.display(), "dog dog");
        let result = call("replace", &[text("a"), text("aaa"), text("$$")]).unwrap();
        assert_eq!(result.display(), "$$$");
    }

    #[test]
    fn groups_split_and_escape() {
        assert_eq!(
            call(
                "groups",
                &[text("(\\d+)-(\\d+)(x)?"), text("a 12-34 b 5-6")]
            )
            .unwrap()
            .display(),
            r#"["12-34", "12", "34", null]"#
        );
        assert!(matches!(
            call("groups", &[text("z"), text("abc")]),
            Ok(Value::Null)
        ));
        assert_eq!(
            call("split", &[text(",\\s*"), text("a, b,c,  d")])
                .unwrap()
                .display(),
            r#"["a", "b", "c", "d"]"#
        );
        assert_eq!(
            call("split", &[text(""), text("abc")]).unwrap().display(),
            r#"["a", "b", "c"]"#
        );
        assert_eq!(
            call("split", &[text("x"), text("")]).unwrap().display(),
            r#"[""]"#
        );
        let escaped = call("escape", &[text("a.b*(c)")]).unwrap().display();
        assert_eq!(escaped, "a\\.b\\*\\(c\\)");
        assert_eq!(
            call("test", &[text(&escaped), text("xa.b*(c)y")])
                .unwrap()
                .display(),
            "true"
        );
        assert!(call("split", &[text("("), text("a")]).is_err());
    }

    #[test]
    fn invalid_patterns_and_flags_are_errors() {
        assert!(call("test", &[text("("), text("x")]).is_err());
        assert!(call("test", &[text("[abc"), text("x")]).is_err());
        assert!(call("test", &[text("*x"), text("x")]).is_err());
        assert!(call("test", &[text("a"), text("x"), text("q")]).is_err());
        assert!(call("test", &[text("a"), Value::Number(1.0)]).is_err());
        assert!(call("test", &[text("a")]).is_err());
    }

    #[test]
    fn zero_width_repetitions_terminate() {
        assert_eq!(
            call("test", &[text("(a*)*b"), text("ab")])
                .unwrap()
                .display(),
            "true"
        );
    }
}

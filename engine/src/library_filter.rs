use sqlx::{QueryBuilder, Sqlite};
use std::{iter::Peekable, vec::IntoIter};

const MAX_LENGTH: usize = 512;
const MAX_CONDITIONS: usize = 64;
const MAX_DEPTH: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Comparison {
    Equal,
    Contains,
    Greater,
    GreaterEqual,
    Less,
    LessEqual,
}

enum TokenKind {
    Word(String),
    Quoted(String),
    Comparison(Comparison),
    Left,
    Right,
    And,
    Or,
    Not,
}

struct Token {
    kind: TokenKind,
    position: usize,
}

fn invalid(position: usize, reason: &str) -> String {
    format!("筛选表达式第 {position} 个字符：{reason}")
}

fn separator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '(' | '（' | ')' | '）' | ':' | '：' | '=' | '~' | '<' | '>' | '"'
        )
}

fn tokenize(input: &str) -> Result<Vec<Token>, String> {
    let mut chars = input.chars().enumerate().peekable();
    let mut tokens = Vec::new();
    while let Some((index, c)) = chars.next() {
        let position = index + 1;
        let kind = match c {
            c if c.is_whitespace() => continue,
            '(' | '（' => TokenKind::Left,
            ')' | '）' => TokenKind::Right,
            ':' | '：' | '=' => TokenKind::Comparison(Comparison::Equal),
            '~' => TokenKind::Comparison(Comparison::Contains),
            '<' | '>' => {
                let equal = chars.next_if(|&(_, next)| next == '=').is_some();
                TokenKind::Comparison(match (c, equal) {
                    ('<', false) => Comparison::Less,
                    ('<', true) => Comparison::LessEqual,
                    (_, false) => Comparison::Greater,
                    (_, true) => Comparison::GreaterEqual,
                })
            }
            '"' => {
                let mut value = String::new();
                loop {
                    match chars.next() {
                        Some((_, '"')) => break,
                        Some((escape, '\\')) => match chars.next() {
                            Some((_, c @ ('"' | '\\'))) => value.push(c),
                            _ => return Err(invalid(escape + 1, "这里只能转义双引号或反斜杠")),
                        },
                        Some((_, c)) => value.push(c),
                        None => return Err(invalid(position, "双引号未闭合")),
                    }
                }
                TokenKind::Quoted(value)
            }
            c => {
                let mut word = c.to_string();
                while let Some((_, next)) = chars.next_if(|&(_, next)| !separator(next)) {
                    word.push(next);
                }
                match word.to_ascii_lowercase().as_str() {
                    "且" | "and" => TokenKind::And,
                    "或" | "or" => TokenKind::Or,
                    "非" | "not" => TokenKind::Not,
                    _ => TokenKind::Word(word),
                }
            }
        };
        tokens.push(Token { kind, position });
    }
    Ok(tokens)
}

enum Field {
    Text(&'static str),
    Facet(&'static str),
    List(&'static str),
    Year,
    Number(&'static str),
    Date,
}

impl Field {
    fn named(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "标题" | "title" => Self::Text("m.title"),
            "原标题" | "originaltitle" => Self::Text("m.original_title"),
            "番号" | "identifier" => Self::Text("m.identifier"),
            "年份" | "year" => Self::Year,
            "发行日期" | "premiered" => Self::Date,
            "演员" | "actor" => Self::List("$.actress"),
            "导演" | "director" => Self::List("$.director"),
            "类型" | "类别" | "genre" => Self::List("$.genre"),
            "标签" | "tag" => Self::List("$.output_tags"),
            "系列" | "set" => Self::Facet("$.serial"),
            "片商" | "studio" => Self::Facet("$.producer"),
            "发行商" | "publisher" => Self::Facet("$.publisher"),
            "评分" | "rating" => Self::Number("json_extract(m.metadata,'$.score')"),
            "时长" | "runtime" => Self::Number("json_extract(m.metadata,'$.runtime')"),
            "简介" | "plot" => Self::Text("json_extract(m.metadata,'$.plot')"),
            _ => return None,
        })
    }

    fn operand(
        &self,
        comparison: Comparison,
        text: String,
        position: usize,
    ) -> Result<Value, String> {
        match self {
            Self::Text(_) | Self::Facet(_) | Self::List(_) => {
                if !matches!(comparison, Comparison::Equal | Comparison::Contains) {
                    return Err(invalid(position, "文字字段使用冒号、等号或 ~ 比较"));
                }
                Ok(Value::Text(text))
            }
            _ if comparison == Comparison::Contains => {
                Err(invalid(position, "数值和日期字段不支持 ~"))
            }
            Self::Year => {
                if text.len() == 4 && text.bytes().all(|b| b.is_ascii_digit()) {
                    return Ok(Value::Year(text.parse().expect("four digits fit in i64")));
                }
                Err(invalid(position, "年份应为四位数字"))
            }
            Self::Number(_) => {
                if text.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                    && let Ok(number) = text.parse::<f64>()
                    && number.is_finite()
                {
                    return Ok(Value::Number(number));
                }
                Err(invalid(position, "请输入非负数字"))
            }
            Self::Date if valid_date(&text) => Ok(Value::Date(text)),
            Self::Date => Err(invalid(
                position,
                "请输入有效日期（YYYY、YYYY-MM 或 YYYY-MM-DD）",
            )),
        }
    }

    fn sql(&self, condition: &Condition) -> String {
        const DATE: &str = "trim(json_extract(m.metadata,'$.publish_date'))";
        match self {
            Self::Text(column) => format!("NULLIF(trim({column}), '')"),
            Self::Facet(path) => format!("NULLIF(trim(json_extract(m.metadata,'{path}')), '')"),
            Self::List(_) => "NULLIF(trim(field_value.value), '')".into(),
            Self::Year => {
                let year = format!("substr({DATE},1,4)");
                format!(
                    "CASE WHEN {year} GLOB '[0-9][0-9][0-9][0-9]' THEN CAST({year} AS INTEGER) END"
                )
            }
            Self::Date => {
                let precision = match condition {
                    Condition::Compare(_, Value::Date(text)) => text.len(),
                    _ => 4,
                };
                format!(
                    "CASE
                       WHEN {precision}=4 AND {DATE} GLOB '[0-9][0-9][0-9][0-9]' THEN {DATE}
                       WHEN {precision}<=7 AND length({DATE})=7 AND date({DATE}||'-01','+0 days')={DATE}||'-01'
                            THEN substr({DATE},1,{precision})
                       WHEN length({DATE})=10 AND date({DATE},'+0 days')={DATE}
                            THEN substr({DATE},1,{precision})
                     END"
                )
            }
            Self::Number(column) => {
                // NFO values are usually strings. Reject malformed text before SQLite can cast it to 0.
                let value = format!("trim({column})");
                format!(
                    "CASE WHEN {value} GLOB '*[0-9]*' AND {value} NOT GLOB '*[^0-9.]*' AND {value} NOT GLOB '*.*.*' AND CAST({value} AS REAL) <= 1.7976931348623157e308 THEN CAST({value} AS REAL) END"
                )
            }
        }
    }
}

pub(super) fn suggestion_path(field: &str) -> Option<&'static str> {
    match Field::named(field)? {
        Field::Facet(path) | Field::List(path) => Some(path),
        _ => None,
    }
}

fn valid_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    if !matches!(bytes.len(), 4 | 7 | 10)
        || !bytes.iter().enumerate().all(|(i, b)| match i {
            4 | 7 => *b == b'-',
            _ => b.is_ascii_digit(),
        })
    {
        return false;
    }
    if bytes.len() == 4 {
        return true;
    }
    let year: u32 = text[..4].parse().unwrap();
    let month: u32 = text[5..7].parse().unwrap();
    if bytes.len() == 7 {
        return (1..=12).contains(&month);
    }
    let day: u32 = text[8..].parse().unwrap();
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let last = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + u32::from(leap),
        _ => return false,
    };
    (1..=last).contains(&day)
}

enum Value {
    Text(String),
    Date(String),
    Year(i64),
    Number(f64),
}

enum Condition {
    Present,
    Compare(Comparison, Value),
}

enum Expression {
    Predicate(Field, Condition),
    Not(Box<Expression>),
    And(Vec<Expression>),
    Or(Vec<Expression>),
}

pub(super) struct LibraryFilter(Expression);

impl LibraryFilter {
    pub(super) fn parse(input: Option<&str>) -> Result<Option<Self>, String> {
        let Some(input) = input else { return Ok(None) };
        let len = input.chars().take(MAX_LENGTH + 1).count();
        if len > MAX_LENGTH {
            return Err(invalid(MAX_LENGTH + 1, "表达式最多 512 个字符"));
        }
        let tokens = tokenize(input)?;
        if tokens.is_empty() {
            return Ok(None);
        }
        let mut parser = Parser {
            tokens: tokens.into_iter().peekable(),
            end: len + 1,
            conditions: 0,
        };
        let expression = parser.or(0)?;
        if let Some(token) = parser.tokens.next() {
            return Err(invalid(token.position, "应为且、或，或表达式结束"));
        }
        Ok(Some(Self(expression)))
    }

    pub(super) fn push_sql(&self, query: &mut QueryBuilder<'_, Sqlite>) {
        self.0.push_sql(query);
    }
}

struct Parser {
    tokens: Peekable<IntoIter<Token>>,
    end: usize,
    conditions: usize,
}

impl Parser {
    fn or(&mut self, depth: usize) -> Result<Expression, String> {
        let first = self.and(depth)?;
        if !matches!(self.tokens.peek().map(|t| &t.kind), Some(TokenKind::Or)) {
            return Ok(first);
        }
        let mut branches = vec![first];
        while self
            .tokens
            .next_if(|t| matches!(t.kind, TokenKind::Or))
            .is_some()
        {
            branches.push(self.and(depth)?);
        }
        Ok(Expression::Or(branches))
    }

    fn and(&mut self, depth: usize) -> Result<Expression, String> {
        let first = self.unary(depth)?;
        if !matches!(self.tokens.peek().map(|t| &t.kind), Some(TokenKind::And)) {
            return Ok(first);
        }
        let mut branches = vec![first];
        while self
            .tokens
            .next_if(|t| matches!(t.kind, TokenKind::And))
            .is_some()
        {
            branches.push(self.unary(depth)?);
        }
        Ok(Expression::And(branches))
    }

    fn next(&mut self, expected: &str) -> Result<Token, String> {
        self.tokens
            .next()
            .ok_or_else(|| invalid(self.end, expected))
    }

    fn unary(&mut self, depth: usize) -> Result<Expression, String> {
        let field = self.next("需要字段、非或左括号")?;
        if depth == MAX_DEPTH && matches!(field.kind, TokenKind::Not | TokenKind::Left) {
            return Err(invalid(field.position, "最多允许 16 层括号或否定"));
        }
        match field.kind {
            TokenKind::Not => Ok(Expression::Not(Box::new(self.unary(depth + 1)?))),
            TokenKind::Left => {
                let inner = self.or(depth + 1)?;
                let closing = self.next("缺少右括号")?;
                if !matches!(closing.kind, TokenKind::Right) {
                    return Err(invalid(closing.position, "需要右括号或逻辑运算符"));
                }
                Ok(inner)
            }
            TokenKind::Word(name) => self.predicate(name, field.position),
            _ => Err(invalid(field.position, "需要字段、非或左括号")),
        }
    }

    fn predicate(&mut self, name: String, position: usize) -> Result<Expression, String> {
        self.conditions += 1;
        if self.conditions > MAX_CONDITIONS {
            return Err(invalid(position, "最多允许 64 个条件"));
        }
        let field = Field::named(&name).ok_or_else(|| invalid(position, "未知字段，见语法帮助"))?;
        let op = self.next("缺少比较运算符")?;
        let TokenKind::Comparison(comparison) = op.kind else {
            return Err(invalid(op.position, "需要比较运算符"));
        };
        let value = self.next("缺少比较值")?;
        let text = match value.kind {
            TokenKind::Word(text) if text == "?" => {
                if comparison != Comparison::Equal {
                    return Err(invalid(value.position, "使用「字段:?」检查字段是否有值"));
                }
                return Ok(Expression::Predicate(field, Condition::Present));
            }
            TokenKind::Word(text) | TokenKind::Quoted(text) if !text.trim().is_empty() => text,
            _ => {
                return Err(invalid(
                    value.position,
                    "需要比较值，含空格或运算符的值请加双引号",
                ));
            }
        };
        let operand = field.operand(comparison, text, value.position)?;
        Ok(Expression::Predicate(
            field,
            Condition::Compare(comparison, operand),
        ))
    }
}

impl Expression {
    fn push_sql(&self, query: &mut QueryBuilder<'_, Sqlite>) {
        match self {
            Self::Predicate(field, condition) => {
                if let Field::List(path) = field {
                    query
                        .push("EXISTS (SELECT 1 FROM json_each(m.metadata,")
                        .push_bind(*path)
                        .push(") AS field_value WHERE field_value.type='text' AND ");
                    condition.push_sql(query, field.sql(condition));
                    query.push(")");
                } else {
                    condition.push_sql(query, field.sql(condition));
                }
            }
            Self::Not(inner) => {
                query.push("(NOT ");
                inner.push_sql(query);
                query.push(")");
            }
            Self::And(branches) | Self::Or(branches) => {
                let separator = if matches!(self, Self::And(_)) {
                    " AND "
                } else {
                    " OR "
                };
                query.push("(");
                for (index, branch) in branches.iter().enumerate() {
                    if index != 0 {
                        query.push(separator);
                    }
                    branch.push_sql(query);
                }
                query.push(")");
            }
        }
    }
}

impl Condition {
    fn push_sql(&self, query: &mut QueryBuilder<'_, Sqlite>, value_sql: String) {
        match self {
            Self::Present => {
                query.push("(").push(value_sql).push(" IS NOT NULL)");
            }
            Self::Compare(Comparison::Contains, Value::Text(text)) => {
                query
                    .push("COALESCE(instr(lower(")
                    .push(value_sql)
                    .push("),lower(")
                    .push_bind(text.clone())
                    .push("))>0,0)");
            }
            Self::Compare(comparison, value) => {
                query.push("COALESCE(").push(value_sql);
                if matches!(value, Value::Text(_)) {
                    query.push(" COLLATE NOCASE");
                }
                query.push(match comparison {
                    Comparison::Equal => " = ",
                    Comparison::Greater => " > ",
                    Comparison::GreaterEqual => " >= ",
                    Comparison::Less => " < ",
                    Comparison::LessEqual => " <= ",
                    Comparison::Contains => unreachable!("contains is a text comparison"),
                });
                match value {
                    Value::Text(text) | Value::Date(text) => query.push_bind(text.clone()),
                    Value::Year(year) => query.push_bind(*year),
                    Value::Number(number) => query.push_bind(*number),
                };
                query.push(",0)");
            }
        }
    }
}

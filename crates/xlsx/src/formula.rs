//! Independent Excel Formula Lexer, Recursive-Descent Parser, Dependency Evaluator,
//! Cycle Detector, Shared-Formula Shifter, 3D Cross-Sheet Ranges, Structured Table
//! References, Dynamic Array Spill (`#SPILL!`), and 180+ Built-in Spreadsheet Functions.

use crate::model::{
    CellCoord, CellRange, CellRawValue, CellRecord, CellView, FormulaCell, FormulaKind, Workbook,
    col_to_letters, format_cell_ref, letters_to_col, parse_cell_ref,
};
use crate::numfmt::{excel_serial_to_ymd, format_cell_value, format_number, ymd_to_excel_serial};
use std::collections::{HashMap, HashSet, VecDeque};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{SystemTime, UNIX_EPOCH};

/// Runtime formula evaluation value.
#[derive(Debug, Clone, PartialEq)]
pub enum FormulaValue {
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
    Error(String),
    Array(Vec<Vec<FormulaValue>>),
}

impl FormulaValue {
    pub fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }

    pub fn to_cell_raw(&self) -> CellRawValue {
        match self {
            Self::Empty => CellRawValue::Empty,
            Self::Number(n) => {
                if n.is_finite() {
                    CellRawValue::Number(*n)
                } else {
                    CellRawValue::Error("#NUM!".to_string())
                }
            }
            Self::Text(s) => CellRawValue::InlineString(s.clone()),
            Self::Bool(b) => CellRawValue::Bool(*b),
            Self::Error(e) => CellRawValue::Error(e.clone()),
            Self::Array(rows) => rows
                .first()
                .and_then(|r| r.first())
                .map_or(CellRawValue::Empty, Self::to_cell_raw),
        }
    }

    pub fn scalar(self) -> Self {
        match self {
            Self::Array(rows) => rows
                .into_iter()
                .next()
                .and_then(|r| r.into_iter().next())
                .unwrap_or(Self::Empty),
            other => other,
        }
    }

    pub fn as_number(&self) -> Result<f64, String> {
        match self {
            Self::Empty => Ok(0.0),
            Self::Number(n) => Ok(*n),
            Self::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
            Self::Text(s) => s.trim().parse::<f64>().map_err(|_| "#VALUE!".to_string()),
            Self::Error(e) => Err(e.clone()),
            Self::Array(rows) => rows
                .first()
                .and_then(|r| r.first())
                .map_or(Ok(0.0), Self::as_number),
        }
    }

    pub fn as_bool(&self) -> Result<bool, String> {
        match self {
            Self::Empty => Ok(false),
            Self::Bool(b) => Ok(*b),
            Self::Number(n) => Ok(n.abs() > 1e-15),
            Self::Text(s) => {
                if s.eq_ignore_ascii_case("TRUE") {
                    Ok(true)
                } else if s.eq_ignore_ascii_case("FALSE") {
                    Ok(false)
                } else {
                    Err("#VALUE!".to_string())
                }
            }
            Self::Error(e) => Err(e.clone()),
            Self::Array(rows) => rows
                .first()
                .and_then(|r| r.first())
                .map_or(Ok(false), Self::as_bool),
        }
    }

    pub fn as_text(&self) -> Result<String, String> {
        match self {
            Self::Empty => Ok(String::new()),
            Self::Text(s) => Ok(s.clone()),
            Self::Number(n) => Ok(crate::numfmt::format_general(*n)),
            Self::Bool(b) => Ok(if *b {
                "TRUE".to_string()
            } else {
                "FALSE".to_string()
            }),
            Self::Error(e) => Err(e.clone()),
            Self::Array(rows) => rows
                .first()
                .and_then(|r| r.first())
                .map_or(Ok(String::new()), Self::as_text),
        }
    }
}

/// Shift relative cell references in a formula expression by `(d_row, d_col)` for shared formulas
/// and conditional formatting expressions. Absolute (`$`) coordinates stay anchored.
pub fn shift_formula_refs(expr: &str, d_row: i64, d_col: i64) -> String {
    if d_row == 0 && d_col == 0 {
        return expr.to_string();
    }
    let bytes = expr.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + 8);
    let mut i = 0usize;

    while i < len {
        let b = bytes[i];
        // Double-quoted string literal
        if b == b'"' {
            out.push('"');
            i += 1;
            while i < len {
                let c = bytes[i] as char;
                out.push(c);
                i += 1;
                if c == '"' {
                    if i < len && bytes[i] == b'"' {
                        out.push('"');
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            continue;
        }
        // Single-quoted sheet name
        if b == b'\'' {
            out.push('\'');
            i += 1;
            while i < len {
                let c = bytes[i] as char;
                out.push(c);
                i += 1;
                if c == '\'' {
                    if i < len && bytes[i] == b'\'' {
                        out.push('\'');
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
            continue;
        }

        // Structured table reference `[...]` — never shift column names like `[@Q1]`
        if b == b'[' {
            let mut depth = 0usize;
            while i < len {
                let c = bytes[i] as char;
                out.push(c);
                i += 1;
                if c == '[' {
                    depth += 1;
                } else if c == ']' {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
            }
            continue;
        }

        // Potential cell reference: optional `$`, 1..=3 ASCII letters, optional `$`, digits
        let prev_is_ident = i > 0
            && (bytes[i - 1].is_ascii_alphanumeric()
                || bytes[i - 1] == b'_'
                || bytes[i - 1] == b'.');
        if !prev_is_ident && (b == b'$' || b.is_ascii_alphabetic()) {
            let start = i;
            let mut j = i;
            let col_abs = if j < len && bytes[j] == b'$' {
                j += 1;
                true
            } else {
                false
            };
            let col_s = j;
            while j < len && bytes[j].is_ascii_alphabetic() {
                j += 1;
            }
            let col_len = j - col_s;
            if (1..=3).contains(&col_len) {
                let row_abs = if j < len && bytes[j] == b'$' {
                    j += 1;
                    true
                } else {
                    false
                };
                let row_s = j;
                while j < len && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                let row_len = j - row_s;
                let next_is_ident_or_paren = j < len
                    && (bytes[j].is_ascii_alphabetic()
                        || bytes[j] == b'_'
                        || bytes[j] == b'('
                        || bytes[j] == b'!'
                        || bytes[j] == b'[');
                if row_len > 0 && !next_is_ident_or_paren {
                    let cand = &expr[start..j];
                    if let Some((coord, _, _)) = parse_cell_ref(cand) {
                        let new_r = if row_abs {
                            i64::from(coord.row)
                        } else {
                            i64::from(coord.row) + d_row
                        };
                        let new_c = if col_abs {
                            i64::from(coord.col)
                        } else {
                            i64::from(coord.col) + d_col
                        };
                        if !(0..1_048_576).contains(&new_r) || !(0..16_384).contains(&new_c) {
                            out.push_str("#REF!");
                        } else {
                            out.push_str(&format_cell_ref(
                                CellCoord::new(new_r as u32, new_c as u32),
                                col_abs,
                                row_abs,
                            ));
                        }
                        i = j;
                        continue;
                    }
                }
            }
        }

        // Copy UTF-8 character safely
        if let Some(ch) = expr[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

// ============================================================================
// Lexer & AST
// ============================================================================

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    String(String),
    Bool(bool),
    Error(String),
    Ident(String),
    QuotedSheet(String),
    StructuredRef { table: Option<String>, spec: String },
    Bang,
    Colon,
    Space,
    Comma,
    Semicolon,
    LParen,
    RParen,
    LBrace,
    RBrace,
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    Percent,
    Amp,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

fn read_balanced_brackets(chars: &[char], start: usize) -> Option<(String, usize)> {
    if chars.get(start) != Some(&'[') {
        return None;
    }
    let mut depth = 0usize;
    let mut i = start;
    while i < chars.len() {
        match chars[i] {
            '[' => depth += 1,
            ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let spec: String = chars[start..=i].iter().collect();
                    return Some((spec, i + 1));
                }
            }
            '\'' => {
                // Skip escaped character in structured ref (e.g. `'[` or `']`)
                if i + 1 < chars.len() {
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn tokenize(input: &str) -> Result<Vec<Token>, String> {
    let s = input.trim().trim_start_matches('=');
    let chars: Vec<char> = s.chars().collect();
    let len = chars.len();
    let mut i = 0usize;
    let mut tokens = Vec::new();

    while i < len {
        let ch = chars[i];
        if ch.is_whitespace() {
            while i < len && chars[i].is_whitespace() {
                i += 1;
            }
            // Emit Space intersection operator only between two reference-like tokens
            let prev_can_end_ref = matches!(
                tokens.last(),
                Some(Token::Ident(_)) | Some(Token::RParen) | Some(Token::StructuredRef { .. })
            );
            let next_can_start_ref = i < len
                && (chars[i].is_alphabetic()
                    || chars[i] == '$'
                    || chars[i] == '\''
                    || chars[i] == '_'
                    || chars[i] == '[');
            if prev_can_end_ref && next_can_start_ref {
                tokens.push(Token::Space);
            }
            continue;
        }
        match ch {
            '"' => {
                i += 1;
                let mut lit = String::new();
                while i < len {
                    if chars[i] == '"' {
                        if i + 1 < len && chars[i + 1] == '"' {
                            lit.push('"');
                            i += 2;
                        } else {
                            i += 1;
                            break;
                        }
                    } else {
                        lit.push(chars[i]);
                        i += 1;
                    }
                }
                tokens.push(Token::String(lit));
            }
            '\'' => {
                i += 1;
                let mut sheet = String::new();
                while i < len {
                    if chars[i] == '\'' {
                        if i + 1 < len && chars[i + 1] == '\'' {
                            sheet.push('\'');
                            i += 2;
                        } else {
                            i += 1;
                            break;
                        }
                    } else {
                        sheet.push(chars[i]);
                        i += 1;
                    }
                }
                tokens.push(Token::QuotedSheet(sheet));
            }
            '[' => {
                if let Some((spec, next_i)) = read_balanced_brackets(&chars, i) {
                    tokens.push(Token::StructuredRef { table: None, spec });
                    i = next_i;
                } else {
                    return Err("#NAME?".to_string());
                }
            }
            '#' => {
                let start = i;
                i += 1;
                while i < len
                    && (chars[i].is_ascii_alphanumeric()
                        || matches!(chars[i], '/' | '!' | '?' | '_'))
                {
                    let c = chars[i];
                    i += 1;
                    if c == '!' || c == '?' {
                        break;
                    }
                }
                let err: String = chars[start..i].iter().collect();
                tokens.push(Token::Error(err));
            }
            '!' => {
                tokens.push(Token::Bang);
                i += 1;
            }
            ':' => {
                tokens.push(Token::Colon);
                i += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            ';' => {
                tokens.push(Token::Semicolon);
                i += 1;
            }
            '(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            '{' => {
                tokens.push(Token::LBrace);
                i += 1;
            }
            '}' => {
                tokens.push(Token::RBrace);
                i += 1;
            }
            '+' => {
                tokens.push(Token::Plus);
                i += 1;
            }
            '-' => {
                tokens.push(Token::Minus);
                i += 1;
            }
            '*' => {
                tokens.push(Token::Star);
                i += 1;
            }
            '/' => {
                tokens.push(Token::Slash);
                i += 1;
            }
            '^' => {
                tokens.push(Token::Caret);
                i += 1;
            }
            '%' => {
                tokens.push(Token::Percent);
                i += 1;
            }
            '&' => {
                tokens.push(Token::Amp);
                i += 1;
            }
            '=' => {
                tokens.push(Token::Eq);
                i += 1;
            }
            '<' => {
                if i + 1 < len && chars[i + 1] == '=' {
                    tokens.push(Token::Le);
                    i += 2;
                } else if i + 1 < len && chars[i + 1] == '>' {
                    tokens.push(Token::Ne);
                    i += 2;
                } else {
                    tokens.push(Token::Lt);
                    i += 1;
                }
            }
            '>' => {
                if i + 1 < len && chars[i + 1] == '=' {
                    tokens.push(Token::Ge);
                    i += 2;
                } else {
                    tokens.push(Token::Gt);
                    i += 1;
                }
            }
            c if c.is_ascii_digit()
                || (c == '.' && i + 1 < len && chars[i + 1].is_ascii_digit()) =>
            {
                let start = i;
                while i < len && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    i += 1;
                }
                if i < len && (chars[i] == 'e' || chars[i] == 'E') {
                    let save = i;
                    i += 1;
                    if i < len && (chars[i] == '+' || chars[i] == '-') {
                        i += 1;
                    }
                    let exp_start = i;
                    while i < len && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                    if i == exp_start {
                        i = save;
                    }
                }
                let num_s: String = chars[start..i].iter().collect();
                let v = num_s.parse::<f64>().map_err(|_| "#VALUE!".to_string())?;
                tokens.push(Token::Number(v));
            }
            '@' => {
                // Implicit intersection operator in dynamic-array formulas: skip cleanly
                i += 1;
            }
            c if c.is_alphabetic() || c == '$' || c == '_' => {
                let start = i;
                i += 1;
                while i < len && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '$' | '.'))
                {
                    i += 1;
                }
                let ident: String = chars[start..i].iter().collect();
                // Structured table reference: `TableName[ColumnName]`
                if i < len && chars[i] == '[' {
                    if let Some((spec, next_i)) = read_balanced_brackets(&chars, i) {
                        tokens.push(Token::StructuredRef {
                            table: Some(ident),
                            spec,
                        });
                        i = next_i;
                        continue;
                    }
                    return Err("#NAME?".to_string());
                }
                let next_is_paren = i < len && chars[i] == '(';
                let next_is_bang = i < len && chars[i] == '!';
                if !next_is_paren && !next_is_bang && ident.eq_ignore_ascii_case("TRUE") {
                    tokens.push(Token::Bool(true));
                } else if !next_is_paren && !next_is_bang && ident.eq_ignore_ascii_case("FALSE") {
                    tokens.push(Token::Bool(false));
                } else {
                    tokens.push(Token::Ident(ident));
                }
            }
            _ => return Err("#NAME?".to_string()),
        }
    }
    Ok(tokens)
}

#[derive(Debug, Clone)]
enum SheetSpec {
    Current,
    Single(String),
    Span(String, String),
}

#[derive(Debug, Clone)]
enum Expr {
    Literal(FormulaValue),
    CellRef {
        sheet: SheetSpec,
        coord: CellCoord,
    },
    RangeRef {
        sheet: SheetSpec,
        range: CellRange,
    },
    WholeColRange {
        sheet: SheetSpec,
        c1: u32,
        c2: u32,
    },
    WholeRowRange {
        sheet: SheetSpec,
        r1: u32,
        r2: u32,
    },
    StructuredRef {
        table: Option<String>,
        spec: String,
    },
    Intersect(Box<Expr>, Box<Expr>),
    Name(String),
    ArrayLiteral(Vec<Vec<Expr>>),
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Percent(Box<Expr>),
    Binary {
        op: BinOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Call {
        name: String,
        args: Vec<Expr>,
    },
}

#[derive(Debug, Clone, Copy)]
enum UnaryOp {
    Plus,
    Minus,
}

#[derive(Debug, Clone, Copy)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

fn strip_xl_prefixes(ident: &str) -> String {
    let mut s = ident;
    loop {
        if s.len() >= 6
            && (s[..6].eq_ignore_ascii_case("_xlfn.") || s[..6].eq_ignore_ascii_case("_xlws."))
        {
            s = &s[6..];
        } else {
            break;
        }
    }
    s.to_ascii_uppercase()
}

/// Maximum recursion depth for formula parsing and AST/name evaluation (prevents stack overflow
/// on adversarial formulas like deeply nested `((((...))))`, `----...1`, or cyclic defined names).
const MAX_FORMULA_DEPTH: usize = 64;

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            pos: 0,
            depth: 0,
        }
    }

    fn enter_depth(&mut self) -> Result<(), String> {
        if self.depth >= MAX_FORMULA_DEPTH {
            return Err("#VALUE!".to_string());
        }
        self.depth += 1;
        Ok(())
    }

    fn leave_depth(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn peek_at(&self, offset: usize) -> Option<&Token> {
        self.tokens.get(self.pos + offset)
    }

    fn next(&mut self) -> Option<Token> {
        if self.pos < self.tokens.len() {
            let t = self.tokens[self.pos].clone();
            self.pos += 1;
            Some(t)
        } else {
            None
        }
    }

    fn parse_expr(&mut self) -> Result<Expr, String> {
        self.enter_depth()?;
        let res = self.parse_cmp();
        self.leave_depth();
        res
    }

    fn parse_cmp(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_concat()?;
        while let Some(tok) = self.peek() {
            let op = match tok {
                Token::Eq => BinOp::Eq,
                Token::Ne => BinOp::Ne,
                Token::Lt => BinOp::Lt,
                Token::Le => BinOp::Le,
                Token::Gt => BinOp::Gt,
                Token::Ge => BinOp::Ge,
                _ => break,
            };
            self.next();
            let right = self.parse_concat()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_concat(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_add()?;
        while matches!(self.peek(), Some(Token::Amp)) {
            self.next();
            let right = self.parse_add()?;
            left = Expr::Binary {
                op: BinOp::Concat,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_add(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_mul()?;
        while let Some(tok) = self.peek() {
            let op = match tok {
                Token::Plus => BinOp::Add,
                Token::Minus => BinOp::Sub,
                _ => break,
            };
            self.next();
            let right = self.parse_mul()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_mul(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_pow()?;
        while let Some(tok) = self.peek() {
            let op = match tok {
                Token::Star => BinOp::Mul,
                Token::Slash => BinOp::Div,
                _ => break,
            };
            self.next();
            let right = self.parse_pow()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_pow(&mut self) -> Result<Expr, String> {
        // In Excel/SpreadsheetML, unary minus binds tighter than `^` (`-2^2 = 4`)
        // and `^` is left-associative (`2^3^2 = 64`).
        let mut left = self.parse_percent()?;
        while matches!(self.peek(), Some(Token::Caret)) {
            self.next();
            let right = self.parse_percent()?;
            left = Expr::Binary {
                op: BinOp::Pow,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_percent(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_unary()?;
        while matches!(self.peek(), Some(Token::Percent)) {
            self.next();
            expr = Expr::Percent(Box::new(expr));
        }
        Ok(expr)
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        let mut ops = Vec::new();
        while let Some(tok) = self.peek() {
            match tok {
                Token::Plus => {
                    self.next();
                    ops.push(UnaryOp::Plus);
                }
                Token::Minus => {
                    self.next();
                    ops.push(UnaryOp::Minus);
                }
                _ => break,
            }
            if ops.len() > MAX_FORMULA_DEPTH {
                return Err("#VALUE!".to_string());
            }
        }
        let mut expr = self.parse_intersect()?;
        for op in ops.into_iter().rev() {
            expr = Expr::Unary {
                op,
                expr: Box::new(expr),
            };
        }
        Ok(expr)
    }

    fn parse_intersect(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_primary()?;
        while matches!(self.peek(), Some(Token::Space)) {
            self.next();
            let right = self.parse_primary()?;
            left = Expr::Intersect(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        let Some(tok) = self.peek().cloned() else {
            return Ok(Expr::Literal(FormulaValue::Empty));
        };
        match tok {
            Token::Number(n) => {
                // Check whole-row range like `1:5`
                if matches!(self.peek_at(1), Some(Token::Colon))
                    && let Some(Token::Number(n2)) = self.peek_at(2).cloned()
                    && n >= 1.0
                    && n2 >= 1.0
                    && n.fract() == 0.0
                    && n2.fract() == 0.0
                {
                    self.next();
                    self.next();
                    self.next();
                    let r1 = (n as u32) - 1;
                    let r2 = (n2 as u32) - 1;
                    return Ok(Expr::WholeRowRange {
                        sheet: SheetSpec::Current,
                        r1: r1.min(r2),
                        r2: r1.max(r2),
                    });
                }
                self.next();
                Ok(Expr::Literal(FormulaValue::Number(n)))
            }
            Token::String(s) => {
                self.next();
                Ok(Expr::Literal(FormulaValue::Text(s)))
            }
            Token::Bool(b) => {
                self.next();
                Ok(Expr::Literal(FormulaValue::Bool(b)))
            }
            Token::Error(e) => {
                self.next();
                Ok(Expr::Literal(FormulaValue::Error(e)))
            }
            Token::StructuredRef { table, spec } => {
                self.next();
                Ok(Expr::StructuredRef { table, spec })
            }
            Token::LParen => {
                self.next();
                let inner = self.parse_expr()?;
                if matches!(self.peek(), Some(Token::RParen)) {
                    self.next();
                }
                Ok(inner)
            }
            Token::LBrace => {
                self.next();
                let mut rows = Vec::new();
                let mut cur_row = Vec::new();
                while let Some(t) = self.peek() {
                    if matches!(t, Token::RBrace) {
                        self.next();
                        break;
                    }
                    cur_row.push(self.parse_expr()?);
                    match self.peek() {
                        Some(Token::Comma) => {
                            self.next();
                        }
                        Some(Token::Semicolon) => {
                            self.next();
                            rows.push(std::mem::take(&mut cur_row));
                        }
                        Some(Token::RBrace) => {
                            self.next();
                            break;
                        }
                        _ => break,
                    }
                }
                if !cur_row.is_empty() {
                    rows.push(cur_row);
                }
                Ok(Expr::ArrayLiteral(rows))
            }
            Token::QuotedSheet(sheet) => {
                // 3D span: `'Sheet 1':'Sheet 3'!A1`
                if matches!(self.peek_at(1), Some(Token::Colon))
                    && matches!(self.peek_at(3), Some(Token::Bang))
                {
                    let end_sheet = match self.peek_at(2) {
                        Some(Token::QuotedSheet(s2)) | Some(Token::Ident(s2)) => Some(s2.clone()),
                        _ => None,
                    };
                    if let Some(s2) = end_sheet {
                        self.next();
                        self.next();
                        self.next();
                        self.next();
                        return self.parse_ref_after_sheet(SheetSpec::Span(sheet, s2));
                    }
                }
                self.next();
                if matches!(self.peek(), Some(Token::Bang)) {
                    self.next();
                    // 3D span inside single quotes: `'Sheet 1:Sheet 3'!A1`
                    let spec = if let Some((a, b)) = sheet.split_once(':') {
                        SheetSpec::Span(a.to_string(), b.to_string())
                    } else {
                        SheetSpec::Single(sheet)
                    };
                    self.parse_ref_after_sheet(spec)
                } else {
                    Err("#REF!".to_string())
                }
            }
            Token::Ident(ident) => {
                // 3D sheet span `Sheet1:Sheet3!A1:B5`
                if matches!(self.peek_at(1), Some(Token::Colon))
                    && matches!(self.peek_at(3), Some(Token::Bang))
                {
                    let end_sheet = match self.peek_at(2) {
                        Some(Token::Ident(s2)) | Some(Token::QuotedSheet(s2)) => Some(s2.clone()),
                        _ => None,
                    };
                    if let Some(s2) = end_sheet {
                        self.next();
                        self.next();
                        self.next();
                        self.next();
                        return self.parse_ref_after_sheet(SheetSpec::Span(ident, s2));
                    }
                }
                // Sheet prefix `Sheet2!A1`
                if matches!(self.peek_at(1), Some(Token::Bang)) {
                    self.next();
                    self.next();
                    return self.parse_ref_after_sheet(SheetSpec::Single(ident));
                }
                // Function call `SUM(...)`
                if matches!(self.peek_at(1), Some(Token::LParen)) {
                    self.next();
                    self.next();
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Token::RParen)) {
                        loop {
                            if matches!(self.peek(), Some(Token::Comma)) {
                                args.push(Expr::Literal(FormulaValue::Empty));
                                self.next();
                                continue;
                            }
                            if matches!(self.peek(), Some(Token::RParen)) {
                                args.push(Expr::Literal(FormulaValue::Empty));
                                break;
                            }
                            args.push(self.parse_expr()?);
                            if matches!(self.peek(), Some(Token::Comma)) {
                                self.next();
                            } else {
                                break;
                            }
                        }
                    }
                    if matches!(self.peek(), Some(Token::RParen)) {
                        self.next();
                    }
                    return Ok(Expr::Call {
                        name: strip_xl_prefixes(&ident),
                        args,
                    });
                }
                self.parse_ref_after_sheet(SheetSpec::Current)
            }
            _ => Err("#VALUE!".to_string()),
        }
    }

    fn parse_ref_after_sheet(&mut self, sheet: SheetSpec) -> Result<Expr, String> {
        // Handle `$1:$5` whole-row ref after sheet prefix
        if let Some(Token::Ident(tok_s)) = self.peek().cloned()
            && let Some(stripped) = tok_s.strip_prefix('$')
            && let Ok(r1_1) = stripped.parse::<u32>()
            && r1_1 > 0
            && matches!(self.peek_at(1), Some(Token::Colon))
        {
            self.next();
            self.next();
            let r2_1 = match self.next() {
                Some(Token::Number(n)) if n >= 1.0 => n as u32,
                Some(Token::Ident(s2)) => s2
                    .trim_start_matches('$')
                    .parse::<u32>()
                    .map_err(|_| "#REF!".to_string())?,
                _ => return Err("#REF!".to_string()),
            };
            let r1 = r1_1 - 1;
            let r2 = r2_1.saturating_sub(1);
            return Ok(Expr::WholeRowRange {
                sheet,
                r1: r1.min(r2),
                r2: r1.max(r2),
            });
        }
        if let Some(Token::Number(n1)) = self.peek().cloned()
            && n1 >= 1.0
            && matches!(self.peek_at(1), Some(Token::Colon))
        {
            self.next();
            self.next();
            let r2_1 = match self.next() {
                Some(Token::Number(n2)) if n2 >= 1.0 => n2 as u32,
                Some(Token::Ident(s2)) => s2
                    .trim_start_matches('$')
                    .parse::<u32>()
                    .map_err(|_| "#REF!".to_string())?,
                _ => return Err("#REF!".to_string()),
            };
            let r1 = (n1 as u32) - 1;
            let r2 = r2_1.saturating_sub(1);
            return Ok(Expr::WholeRowRange {
                sheet,
                r1: r1.min(r2),
                r2: r1.max(r2),
            });
        }

        let Some(Token::Ident(first)) = self.next() else {
            return Err("#REF!".to_string());
        };

        if let Some((c1, _, _)) = parse_cell_ref(&first) {
            if matches!(self.peek(), Some(Token::Colon)) {
                self.next();
                let Some(Token::Ident(second)) = self.next() else {
                    return Err("#REF!".to_string());
                };
                let Some((c2, _, _)) = parse_cell_ref(&second) else {
                    return Err("#REF!".to_string());
                };
                return Ok(Expr::RangeRef {
                    sheet,
                    range: CellRange::new(c1, c2),
                });
            }
            return Ok(Expr::CellRef { sheet, coord: c1 });
        }

        // Check whole-column range `A:C` or `$A:$C`
        if matches!(self.peek(), Some(Token::Colon))
            && let Some(col1) = letters_to_col(first.trim_start_matches('$'))
        {
            self.next();
            if let Some(Token::Ident(second)) = self.next()
                && let Some(col2) = letters_to_col(second.trim_start_matches('$'))
            {
                return Ok(Expr::WholeColRange {
                    sheet,
                    c1: col1.min(col2),
                    c2: col1.max(col2),
                });
            }
            return Err("#REF!".to_string());
        }

        if !matches!(sheet, SheetSpec::Current) {
            return Err("#REF!".to_string());
        }
        Ok(Expr::Name(first))
    }
}

// ============================================================================
// Evaluator Context with Dependency Cycle Detection, Memoization & LET Scope
// ============================================================================

struct EvalContext<'a> {
    wb: &'a Workbook,
    recalc_all: bool,
    memo: HashMap<(usize, u32, u32), FormulaValue>,
    visiting: HashSet<(usize, u32, u32)>,
    /// Active defined-name expansions for cycle detection (keyed by `(local_sheet_id, uppercase_name)`).
    visiting_names: HashSet<(Option<usize>, String)>,
    /// Current AST / expression evaluation nesting depth.
    eval_depth: usize,
    /// Previous-iteration values during OOXML iterative calculation (`<calcPr iterate="1"/>`).
    iter_prev: Option<HashMap<(usize, u32, u32), FormulaValue>>,
    let_bindings: Vec<(String, FormulaValue)>,
    rng_state: u64,
}

impl<'a> EvalContext<'a> {
    fn new(wb: &'a Workbook, recalc_all: bool) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15);
        #[cfg(target_arch = "wasm32")]
        let seed: u64 = 0x9E37_79B9_7F4A_7C15;
        Self {
            wb,
            recalc_all,
            memo: HashMap::new(),
            visiting: HashSet::new(),
            visiting_names: HashSet::new(),
            eval_depth: 0,
            iter_prev: None,
            let_bindings: Vec::new(),
            rng_state: seed ^ 0xA076_1D64_78BD_642F,
        }
    }

    fn next_rand_unit(&mut self) -> f64 {
        // SplitMix64 PRNG -> uniform double in [0, 1)
        self.rng_state = self.rng_state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng_state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        ((z >> 11) as f64) / ((1u64 << 53) as f64)
    }

    fn resolve_sheets(&self, current: usize, spec: &SheetSpec) -> Result<Vec<usize>, String> {
        match spec {
            SheetSpec::Current => Ok(vec![current]),
            SheetSpec::Single(n) => self
                .wb
                .sheet_index_by_name(n)
                .map(|i| vec![i])
                .ok_or_else(|| "#REF!".to_string()),
            SheetSpec::Span(a, b) => {
                let ia = self
                    .wb
                    .sheet_index_by_name(a)
                    .ok_or_else(|| "#REF!".to_string())?;
                let ib = self
                    .wb
                    .sheet_index_by_name(b)
                    .ok_or_else(|| "#REF!".to_string())?;
                let lo = ia.min(ib);
                let hi = ia.max(ib);
                Ok((lo..=hi).collect())
            }
        }
    }

    fn raw_to_formula_val(&self, raw: &CellRawValue) -> FormulaValue {
        match raw {
            CellRawValue::Empty => FormulaValue::Empty,
            CellRawValue::Number(n) => FormulaValue::Number(*n),
            CellRawValue::SharedString(idx) => {
                let s = self
                    .wb
                    .shared_strings
                    .get(*idx)
                    .map(|item| item.plain.clone())
                    .unwrap_or_default();
                FormulaValue::Text(s)
            }
            CellRawValue::InlineString(s) => FormulaValue::Text(s.clone()),
            CellRawValue::RichText(runs) => {
                let s: String = runs.iter().map(|r| r.text.as_str()).collect();
                FormulaValue::Text(s)
            }
            CellRawValue::Bool(b) => FormulaValue::Bool(*b),
            CellRawValue::Error(e) => FormulaValue::Error(e.clone()),
        }
    }

    fn eval_cell(&mut self, sheet_idx: usize, coord: CellCoord) -> FormulaValue {
        let key = (sheet_idx, coord.row, coord.col);
        if let Some(cached) = self.memo.get(&key) {
            return cached.clone();
        }
        if self.visiting.contains(&key) {
            if let Some(ref prev) = self.iter_prev {
                return prev.get(&key).cloned().unwrap_or(FormulaValue::Number(0.0));
            }
            return FormulaValue::Error("#CYCLE!".to_string());
        }
        if let Some(ref prev) = self.iter_prev
            && let Some(val) = prev.get(&key)
        {
            return val.clone();
        }

        let Some(ws) = self.wb.sheets.get(sheet_idx) else {
            return FormulaValue::Error("#REF!".to_string());
        };
        let rec = match ws.cells.get_val_fast(coord.row, coord.col) {
            None => return FormulaValue::Empty,
            Some(CellView::Compact { raw_value, .. }) => {
                return self.raw_to_formula_val(&raw_value);
            }
            Some(CellView::Record(rec)) => rec,
        };

        if let Some(ref f) = rec.formula {
            if !self.recalc_all {
                if let Some(ref ev) = f.evaluated_value {
                    let v = self.raw_to_formula_val(ev);
                    self.memo.insert(key, v.clone());
                    return v;
                }
                if let Some(ref cv) = f.cached_value {
                    let v = self.raw_to_formula_val(cv);
                    self.memo.insert(key, v.clone());
                    return v;
                }
            }
            self.visiting.insert(key);
            let expr_str = f.expr.clone();
            let val = self.eval_expr_str(sheet_idx, coord, &expr_str);
            self.visiting.remove(&key);
            self.memo.insert(key, val.clone());
            val
        } else {
            self.raw_to_formula_val(&rec.raw_value)
        }
    }

    fn eval_expr_str(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        expr_str: &str,
    ) -> FormulaValue {
        let tokens = match tokenize(expr_str) {
            Ok(t) => t,
            Err(e) => return FormulaValue::Error(e),
        };
        if tokens.is_empty() {
            return FormulaValue::Empty;
        }
        let mut parser = Parser::new(tokens);
        let ast = match parser.parse_expr() {
            Ok(a) => a,
            Err(e) => return FormulaValue::Error(e),
        };
        self.eval_ast(sheet_idx, origin, &ast)
    }

    fn eval_range_matrix(&mut self, sheet_idx: usize, range: CellRange) -> Vec<Vec<FormulaValue>> {
        const MAX_FORMULA_RANGE_CELLS: u64 = 2_000_000;
        let cell_count = u64::from(range.height_rows()).checked_mul(u64::from(range.width_cols()));
        if cell_count.is_none_or(|n| n > MAX_FORMULA_RANGE_CELLS) {
            return vec![vec![FormulaValue::Error("#NUM!".to_string())]];
        }
        let mut rows = Vec::with_capacity(range.height_rows() as usize);
        for r in range.start.row..=range.end.row {
            let mut row_vals = Vec::with_capacity(range.width_cols() as usize);
            for c in range.start.col..=range.end.col {
                row_vals.push(self.eval_cell(sheet_idx, CellCoord::new(r, c)).scalar());
            }
            rows.push(row_vals);
        }
        rows
    }

    fn eval_3d_range_matrix(
        &mut self,
        sheets: &[usize],
        range_fn: impl Fn(usize) -> CellRange,
    ) -> Vec<Vec<FormulaValue>> {
        const MAX_FORMULA_RANGE_CELLS: u64 = 2_000_000;
        let mut total_cells: u64 = 0;
        let mut all_rows = Vec::new();
        for &si in sheets {
            let range = range_fn(si);
            let cells =
                u64::from(range.height_rows()).saturating_mul(u64::from(range.width_cols()));
            total_cells = total_cells.saturating_add(cells);
            if total_cells > MAX_FORMULA_RANGE_CELLS {
                return vec![vec![FormulaValue::Error("#NUM!".to_string())]];
            }
            let mut mat = self.eval_range_matrix(si, range);
            all_rows.append(&mut mat);
        }
        all_rows
    }

    fn resolve_structured_ref_range(
        &self,
        sheet_idx: usize,
        origin: CellCoord,
        table: Option<&str>,
        spec: &str,
    ) -> Result<(usize, CellRange), String> {
        // Parse structured ref spec like `[Amount]`, `[@Amount]`, `[@[Unit Price]]`,
        // `[[#All],[Amount]]`, `[[#This Row],[Amount]]`, `[[#Headers],[Amount]]`
        let inner = spec
            .trim()
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(spec)
            .trim();

        let mut this_row = false;
        let mut headers_only = false;
        let mut include_headers = false;
        let mut col_name = String::new();

        if let Some(rest) = inner.strip_prefix('@') {
            this_row = true;
            let cleaned = rest
                .trim()
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .unwrap_or(rest.trim());
            col_name = cleaned.to_string();
        } else if inner.contains("],[") {
            // Split top-level `[...],[...]` tokens
            let mut parts = Vec::new();
            let mut cur = String::new();
            let mut depth = 0usize;
            for ch in inner.chars() {
                match ch {
                    '[' => {
                        if depth > 0 {
                            cur.push(ch);
                        }
                        depth += 1;
                    }
                    ']' => {
                        depth = depth.saturating_sub(1);
                        if depth > 0 {
                            cur.push(ch);
                        } else {
                            parts.push(std::mem::take(&mut cur));
                        }
                    }
                    ',' if depth == 0 => {}
                    _ => cur.push(ch),
                }
            }
            for p in parts {
                let low = p.trim().to_ascii_lowercase();
                if low == "#this row" {
                    this_row = true;
                } else if low == "#headers" {
                    headers_only = true;
                } else if low == "#all" {
                    include_headers = true;
                } else if low != "#data" && low != "#totals" {
                    col_name = p.trim().to_string();
                }
            }
        } else {
            col_name = inner
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .unwrap_or(inner)
                .trim()
                .to_string();
        }

        if col_name.is_empty() {
            return Err("#REF!".to_string());
        }

        // Search current sheet first, then other sheets if a table name was specified
        let mut candidate_sheets = vec![sheet_idx];
        if table.is_some() {
            for si in 0..self.wb.sheets.len() {
                if si != sheet_idx {
                    candidate_sheets.push(si);
                }
            }
        }

        for si in candidate_sheets {
            let Some(ws) = self.wb.sheets.get(si) else {
                continue;
            };
            // First check explicit `ws.tables` metadata (exact range, handles headerRowCount=0 & multi-table sheets)
            for tbl in &ws.tables {
                let matched = match table {
                    None => si == sheet_idx && tbl.range.contains(origin),
                    Some(tname) => {
                        tbl.name.eq_ignore_ascii_case(tname)
                            || tbl.display_name.eq_ignore_ascii_case(tname)
                    }
                };
                if !matched {
                    continue;
                }
                if let Some(ci) = tbl
                    .columns
                    .iter()
                    .position(|c| c.trim().eq_ignore_ascii_case(&col_name))
                {
                    let col = tbl.range.start.col + (ci as u32);
                    if headers_only {
                        let c = CellCoord::new(tbl.range.start.row, col);
                        return Ok((si, CellRange::new(c, c)));
                    }
                    if this_row {
                        let c = CellCoord::new(origin.row, col);
                        return Ok((si, CellRange::new(c, c)));
                    }
                    let start_r = if include_headers {
                        tbl.range.start.row
                    } else {
                        tbl.range.start.row.saturating_add(tbl.header_row_count)
                    };
                    let end_r = if include_headers {
                        tbl.range.end.row
                    } else {
                        tbl.range.end.row.saturating_sub(tbl.totals_row_count)
                    };
                    return Ok((
                        si,
                        CellRange::new(
                            CellCoord::new(start_r, col),
                            CellCoord::new(end_r.max(start_r), col),
                        ),
                    ));
                }
            }
            // Fallback: scan cells for header matching `col_name` (case-insensitive)
            let mut found_header: Option<CellCoord> = None;
            for (coord, rec) in ws.cells.iter() {
                let val = self.raw_to_formula_val(rec.effective_value());
                if let FormulaValue::Text(ref s) = val
                    && s.trim().eq_ignore_ascii_case(&col_name)
                {
                    found_header = Some(coord);
                    break;
                }
            }
            if let Some(hdr) = found_header {
                if headers_only {
                    return Ok((si, CellRange::new(hdr, hdr)));
                }
                if this_row {
                    let target = CellCoord::new(origin.row, hdr.col);
                    return Ok((si, CellRange::new(target, target)));
                }
                let start_r = if include_headers {
                    hdr.row
                } else {
                    hdr.row + 1
                };
                let max_r = ws.cells.max_row();
                let mut end_r = start_r;
                let mut found_any = false;
                for r in (hdr.row + 1)..=max_r {
                    let row_has_data = ws
                        .cells
                        .row(r)
                        .is_some_and(|rm| rm.values().any(|c| !c.is_effectively_empty()));
                    if row_has_data {
                        end_r = r;
                        found_any = true;
                    } else if found_any {
                        break;
                    }
                }
                return Ok((
                    si,
                    CellRange::new(
                        CellCoord::new(start_r, hdr.col),
                        CellCoord::new(end_r, hdr.col),
                    ),
                ));
            }
        }

        Err("#REF!".to_string())
    }

    fn resolve_expr_range(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        expr: &Expr,
    ) -> Result<(usize, CellRange), String> {
        match expr {
            Expr::CellRef { sheet, coord } => {
                let sheets = self.resolve_sheets(sheet_idx, sheet)?;
                if sheets.len() != 1 {
                    return Err("#VALUE!".to_string());
                }
                Ok((sheets[0], CellRange::new(*coord, *coord)))
            }
            Expr::RangeRef { sheet, range } => {
                let sheets = self.resolve_sheets(sheet_idx, sheet)?;
                if sheets.len() != 1 {
                    return Err("#VALUE!".to_string());
                }
                Ok((sheets[0], *range))
            }
            Expr::WholeColRange { sheet, c1, c2 } => {
                let sheets = self.resolve_sheets(sheet_idx, sheet)?;
                if sheets.len() != 1 {
                    return Err("#VALUE!".to_string());
                }
                let si = sheets[0];
                let max_r = self
                    .wb
                    .sheets
                    .get(si)
                    .map(|ws| ws.cells.max_row())
                    .unwrap_or(0);
                Ok((
                    si,
                    CellRange::new(CellCoord::new(0, *c1), CellCoord::new(max_r, *c2)),
                ))
            }
            Expr::WholeRowRange { sheet, r1, r2 } => {
                let sheets = self.resolve_sheets(sheet_idx, sheet)?;
                if sheets.len() != 1 {
                    return Err("#VALUE!".to_string());
                }
                let si = sheets[0];
                let max_c = self
                    .wb
                    .sheets
                    .get(si)
                    .map(|ws| ws.cells.max_col())
                    .unwrap_or(0);
                Ok((
                    si,
                    CellRange::new(CellCoord::new(*r1, 0), CellCoord::new(*r2, max_c)),
                ))
            }
            Expr::StructuredRef { table, spec } => {
                self.resolve_structured_ref_range(sheet_idx, origin, table.as_deref(), spec)
            }
            Expr::Intersect(a, b) => {
                let (si_a, ra) = self.resolve_expr_range(sheet_idx, origin, a)?;
                let (si_b, rb) = self.resolve_expr_range(sheet_idx, origin, b)?;
                if si_a != si_b {
                    return Err("#VALUE!".to_string());
                }
                let r0 = ra.start.row.max(rb.start.row);
                let r1 = ra.end.row.min(rb.end.row);
                let c0 = ra.start.col.max(rb.start.col);
                let c1 = ra.end.col.min(rb.end.col);
                if r0 > r1 || c0 > c1 {
                    return Err("#NULL!".to_string());
                }
                Ok((
                    si_a,
                    CellRange::new(CellCoord::new(r0, c0), CellCoord::new(r1, c1)),
                ))
            }
            Expr::Call { name, args } if name == "OFFSET" => {
                self.resolve_offset_range(sheet_idx, origin, args)
            }
            Expr::Call { name, args } if name == "INDIRECT" => {
                self.resolve_indirect_range(sheet_idx, origin, args)
            }
            Expr::Name(name) => {
                // Check if defined name points to a range expression
                let found = self
                    .wb
                    .defined_names
                    .iter()
                    .find(|dn| {
                        dn.local_sheet_id == Some(sheet_idx) && dn.name.eq_ignore_ascii_case(name)
                    })
                    .or_else(|| {
                        self.wb.defined_names.iter().find(|dn| {
                            dn.local_sheet_id.is_none() && dn.name.eq_ignore_ascii_case(name)
                        })
                    });
                if let Some(dn) = found {
                    let tokens = tokenize(&dn.expr)?;
                    let mut parser = Parser::new(tokens);
                    let ast = parser.parse_expr()?;
                    self.resolve_expr_range(sheet_idx, origin, &ast)
                } else {
                    Err("#NAME?".to_string())
                }
            }
            _ => Err("#VALUE!".to_string()),
        }
    }

    fn resolve_offset_range(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        args: &[Expr],
    ) -> Result<(usize, CellRange), String> {
        if args.len() < 3 {
            return Err("#VALUE!".to_string());
        }
        let (si, base) = self.resolve_expr_range(sheet_idx, origin, &args[0])?;
        let d_rows = self
            .eval_ast(sheet_idx, origin, &args[1])
            .scalar()
            .as_number()?
            .trunc() as i64;
        let d_cols = self
            .eval_ast(sheet_idx, origin, &args[2])
            .scalar()
            .as_number()?
            .trunc() as i64;
        let height = if args.len() >= 4 && !matches!(args[3], Expr::Literal(FormulaValue::Empty)) {
            self.eval_ast(sheet_idx, origin, &args[3])
                .scalar()
                .as_number()?
                .trunc() as i64
        } else {
            i64::from(base.height_rows())
        };
        let width = if args.len() >= 5 && !matches!(args[4], Expr::Literal(FormulaValue::Empty)) {
            self.eval_ast(sheet_idx, origin, &args[4])
                .scalar()
                .as_number()?
                .trunc() as i64
        } else {
            i64::from(base.width_cols())
        };

        if height <= 0 || width <= 0 {
            return Err("#VALUE!".to_string());
        }
        let r0 = i64::from(base.start.row) + d_rows;
        let c0 = i64::from(base.start.col) + d_cols;
        let r1 = r0 + height - 1;
        let c1 = c0 + width - 1;
        if r0 < 0 || c0 < 0 || r1 >= 1_048_576 || c1 >= 16_384 {
            return Err("#REF!".to_string());
        }
        Ok((
            si,
            CellRange::new(
                CellCoord::new(r0 as u32, c0 as u32),
                CellCoord::new(r1 as u32, c1 as u32),
            ),
        ))
    }

    fn resolve_indirect_range(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        args: &[Expr],
    ) -> Result<(usize, CellRange), String> {
        if args.is_empty() {
            return Err("#VALUE!".to_string());
        }
        let ref_text = self
            .eval_ast(sheet_idx, origin, &args[0])
            .scalar()
            .as_text()?;
        let a1 = if args.len() >= 2 && !matches!(args[1], Expr::Literal(FormulaValue::Empty)) {
            self.eval_ast(sheet_idx, origin, &args[1])
                .scalar()
                .as_bool()?
        } else {
            true
        };
        let trimmed = ref_text.trim();
        if trimmed.is_empty() {
            return Err("#REF!".to_string());
        }
        if !a1 {
            return self.parse_r1c1_ref(sheet_idx, origin, trimmed);
        }
        let tokens = tokenize(trimmed).map_err(|_| "#REF!".to_string())?;
        if tokens.is_empty() {
            return Err("#REF!".to_string());
        }
        let mut parser = Parser::new(tokens);
        let ast = parser.parse_expr().map_err(|_| "#REF!".to_string())?;
        self.resolve_expr_range(sheet_idx, origin, &ast)
            .map_err(|_| "#REF!".to_string())
    }

    fn parse_r1c1_ref(
        &self,
        sheet_idx: usize,
        origin: CellCoord,
        text: &str,
    ) -> Result<(usize, CellRange), String> {
        let (target_si, body) = if let Some((sh, rest)) = text.rsplit_once('!') {
            let clean_sh = sh.trim().trim_matches('\'').replace("''", "'");
            let si = self
                .wb
                .sheet_index_by_name(&clean_sh)
                .ok_or_else(|| "#REF!".to_string())?;
            (si, rest.trim())
        } else {
            (sheet_idx, text)
        };

        if let Some((lhs, rhs)) = body.split_once(':') {
            let c1 = parse_single_r1c1(lhs.trim(), origin)?;
            let c2 = parse_single_r1c1(rhs.trim(), origin)?;
            Ok((target_si, CellRange::new(c1, c2)))
        } else {
            let c1 = parse_single_r1c1(body, origin)?;
            Ok((target_si, CellRange::new(c1, c1)))
        }
    }

    fn eval_ast(&mut self, sheet_idx: usize, origin: CellCoord, expr: &Expr) -> FormulaValue {
        if self.eval_depth >= MAX_FORMULA_DEPTH {
            return FormulaValue::Error("#VALUE!".to_string());
        }
        self.eval_depth += 1;
        let result = self.eval_ast_inner(sheet_idx, origin, expr);
        self.eval_depth = self.eval_depth.saturating_sub(1);
        result
    }

    fn eval_ast_inner(&mut self, sheet_idx: usize, origin: CellCoord, expr: &Expr) -> FormulaValue {
        match expr {
            Expr::Literal(v) => v.clone(),
            Expr::CellRef { sheet, coord } => match self.resolve_sheets(sheet_idx, sheet) {
                Ok(sheets) if sheets.len() == 1 => self.eval_cell(sheets[0], *coord),
                Ok(sheets) => {
                    let rows =
                        self.eval_3d_range_matrix(&sheets, |_| CellRange::new(*coord, *coord));
                    FormulaValue::Array(rows)
                }
                Err(e) => FormulaValue::Error(e),
            },
            Expr::RangeRef { sheet, range } => match self.resolve_sheets(sheet_idx, sheet) {
                Ok(sheets) if sheets.len() == 1 => {
                    FormulaValue::Array(self.eval_range_matrix(sheets[0], *range))
                }
                Ok(sheets) => FormulaValue::Array(self.eval_3d_range_matrix(&sheets, |_| *range)),
                Err(e) => FormulaValue::Error(e),
            },
            Expr::WholeColRange { sheet, c1, c2 } => match self.resolve_sheets(sheet_idx, sheet) {
                Ok(sheets) => {
                    let mut all_rows = Vec::new();
                    for si in sheets {
                        let max_r = self
                            .wb
                            .sheets
                            .get(si)
                            .map(|ws| ws.cells.max_row())
                            .unwrap_or(0);
                        let range =
                            CellRange::new(CellCoord::new(0, *c1), CellCoord::new(max_r, *c2));
                        all_rows.append(&mut self.eval_range_matrix(si, range));
                    }
                    FormulaValue::Array(all_rows)
                }
                Err(e) => FormulaValue::Error(e),
            },
            Expr::WholeRowRange { sheet, r1, r2 } => match self.resolve_sheets(sheet_idx, sheet) {
                Ok(sheets) => {
                    let mut all_rows = Vec::new();
                    for si in sheets {
                        let max_c = self
                            .wb
                            .sheets
                            .get(si)
                            .map(|ws| ws.cells.max_col())
                            .unwrap_or(0);
                        let range =
                            CellRange::new(CellCoord::new(*r1, 0), CellCoord::new(*r2, max_c));
                        all_rows.append(&mut self.eval_range_matrix(si, range));
                    }
                    FormulaValue::Array(all_rows)
                }
                Err(e) => FormulaValue::Error(e),
            },
            Expr::StructuredRef { table, spec } => {
                // First check if defined name matches `Table[Col]`
                if let Some(tname) = table {
                    let full = format!("{tname}{spec}");
                    if let Some(dn) = self
                        .wb
                        .defined_names
                        .iter()
                        .find(|d| d.name.eq_ignore_ascii_case(&full))
                    {
                        let dn_key = (dn.local_sheet_id, dn.name.to_ascii_uppercase());
                        if !self.visiting_names.insert(dn_key.clone()) {
                            return FormulaValue::Error("#REF!".to_string());
                        }
                        let dn_expr = dn.expr.clone();
                        let val = self.eval_expr_str(sheet_idx, origin, &dn_expr);
                        self.visiting_names.remove(&dn_key);
                        return val;
                    }
                }
                match self.resolve_structured_ref_range(sheet_idx, origin, table.as_deref(), spec) {
                    Ok((si, range)) => {
                        if range.start == range.end {
                            self.eval_cell(si, range.start)
                        } else {
                            FormulaValue::Array(self.eval_range_matrix(si, range))
                        }
                    }
                    Err(e) => FormulaValue::Error(e),
                }
            }
            Expr::Intersect(a, b) => match self.resolve_expr_range(sheet_idx, origin, a) {
                Err(e) => FormulaValue::Error(e),
                Ok((si_a, ra)) => match self.resolve_expr_range(sheet_idx, origin, b) {
                    Err(e) => FormulaValue::Error(e),
                    Ok((si_b, rb)) => {
                        if si_a != si_b {
                            return FormulaValue::Error("#VALUE!".to_string());
                        }
                        let r0 = ra.start.row.max(rb.start.row);
                        let r1 = ra.end.row.min(rb.end.row);
                        let c0 = ra.start.col.max(rb.start.col);
                        let c1 = ra.end.col.min(rb.end.col);
                        if r0 > r1 || c0 > c1 {
                            FormulaValue::Error("#NULL!".to_string())
                        } else if r0 == r1 && c0 == c1 {
                            self.eval_cell(si_a, CellCoord::new(r0, c0))
                        } else {
                            FormulaValue::Array(self.eval_range_matrix(
                                si_a,
                                CellRange::new(CellCoord::new(r0, c0), CellCoord::new(r1, c1)),
                            ))
                        }
                    }
                },
            },
            Expr::Name(name) => {
                // Lexical LET variable bindings take highest precedence
                if let Some((_, val)) = self
                    .let_bindings
                    .iter()
                    .rev()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                {
                    return val.clone();
                }
                // Local sheet defined name takes precedence over workbook global defined name
                let found = self
                    .wb
                    .defined_names
                    .iter()
                    .find(|dn| {
                        dn.local_sheet_id == Some(sheet_idx) && dn.name.eq_ignore_ascii_case(name)
                    })
                    .or_else(|| {
                        self.wb.defined_names.iter().find(|dn| {
                            dn.local_sheet_id.is_none() && dn.name.eq_ignore_ascii_case(name)
                        })
                    });
                if let Some(dn) = found {
                    let dn_key = (dn.local_sheet_id, dn.name.to_ascii_uppercase());
                    if !self.visiting_names.insert(dn_key.clone()) {
                        return FormulaValue::Error("#REF!".to_string());
                    }
                    let dn_expr = dn.expr.clone();
                    let val = self.eval_expr_str(sheet_idx, origin, &dn_expr);
                    self.visiting_names.remove(&dn_key);
                    val
                } else {
                    FormulaValue::Error("#NAME?".to_string())
                }
            }
            Expr::ArrayLiteral(rows) => {
                let mut out = Vec::with_capacity(rows.len());
                for row in rows {
                    let mut r_vals = Vec::with_capacity(row.len());
                    for item in row {
                        r_vals.push(self.eval_ast(sheet_idx, origin, item).scalar());
                    }
                    out.push(r_vals);
                }
                FormulaValue::Array(out)
            }
            Expr::Unary { op, expr } => {
                let v = self.eval_ast(sheet_idx, origin, expr).scalar();
                match v.as_number() {
                    Ok(n) => FormulaValue::Number(match op {
                        UnaryOp::Plus => n,
                        UnaryOp::Minus => -n,
                    }),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            Expr::Percent(inner) => {
                let v = self.eval_ast(sheet_idx, origin, inner).scalar();
                match v.as_number() {
                    Ok(n) => FormulaValue::Number(n / 100.0),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            Expr::Binary { op, left, right } => {
                let lv = self.eval_ast(sheet_idx, origin, left).scalar();
                let rv = self.eval_ast(sheet_idx, origin, right).scalar();
                eval_binary_scalar(*op, &lv, &rv)
            }
            Expr::Call { name, args } => self.eval_function(sheet_idx, origin, name, args),
        }
    }

    fn flatten_arg_values(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        args: &[Expr],
    ) -> Vec<FormulaValue> {
        let mut out = Vec::new();
        for arg in args {
            let v = self.eval_ast(sheet_idx, origin, arg);
            match v {
                FormulaValue::Array(rows) => {
                    for row in rows {
                        out.extend(row);
                    }
                }
                other => out.push(other),
            }
        }
        out
    }

    /// Collect numeric values from args (ignoring non-numeric cells in ranges, coercing scalar literals).
    fn collect_numbers(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        args: &[Expr],
    ) -> Result<Vec<f64>, String> {
        let mut nums = Vec::new();
        for arg in args {
            let is_ref = matches!(
                arg,
                Expr::CellRef { .. }
                    | Expr::RangeRef { .. }
                    | Expr::WholeColRange { .. }
                    | Expr::WholeRowRange { .. }
                    | Expr::StructuredRef { .. }
                    | Expr::Name(_)
            );
            let v = self.eval_ast(sheet_idx, origin, arg);
            match v {
                FormulaValue::Error(e) => return Err(e),
                FormulaValue::Array(rows) => {
                    for row in rows {
                        for cell in row {
                            match cell {
                                FormulaValue::Error(e) => return Err(e),
                                FormulaValue::Number(n) => nums.push(n),
                                _ => {}
                            }
                        }
                    }
                }
                FormulaValue::Number(n) => nums.push(n),
                FormulaValue::Bool(b) if !is_ref => nums.push(if b { 1.0 } else { 0.0 }),
                FormulaValue::Text(s) if !is_ref => {
                    let n = s.trim().parse::<f64>().map_err(|_| "#VALUE!".to_string())?;
                    nums.push(n);
                }
                _ => {}
            }
        }
        Ok(nums)
    }

    /// Collect numeric values including text (as 0) and bools (TRUE=1, FALSE=0) for AVERAGEA/MINA/MAXA.
    fn collect_numbers_all(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        args: &[Expr],
    ) -> Result<Vec<f64>, String> {
        let mut nums = Vec::new();
        for arg in args {
            let v = self.eval_ast(sheet_idx, origin, arg);
            match v {
                FormulaValue::Error(e) => return Err(e),
                FormulaValue::Array(rows) => {
                    for row in rows {
                        for cell in row {
                            match cell {
                                FormulaValue::Error(e) => return Err(e),
                                FormulaValue::Number(n) => nums.push(n),
                                FormulaValue::Bool(b) => nums.push(if b { 1.0 } else { 0.0 }),
                                FormulaValue::Text(_) => nums.push(0.0),
                                FormulaValue::Empty | FormulaValue::Array(_) => {}
                            }
                        }
                    }
                }
                FormulaValue::Number(n) => nums.push(n),
                FormulaValue::Bool(b) => nums.push(if b { 1.0 } else { 0.0 }),
                FormulaValue::Text(s) => {
                    if let Ok(n) = s.trim().parse::<f64>() {
                        nums.push(n);
                    } else {
                        nums.push(0.0);
                    }
                }
                FormulaValue::Empty => {}
            }
        }
        Ok(nums)
    }

    fn eval_as_matrix(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        expr: &Expr,
    ) -> Result<Vec<Vec<FormulaValue>>, String> {
        let v = self.eval_ast(sheet_idx, origin, expr);
        match v {
            FormulaValue::Error(e) => Err(e),
            FormulaValue::Array(rows) => Ok(rows),
            other => Ok(vec![vec![other]]),
        }
    }

    /// Evaluate an array expression (supporting element-wise binary & unary ops with broadcasting)
    /// for `FILTER`, `SUMPRODUCT`, etc.
    fn eval_array_expr(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        expr: &Expr,
    ) -> Result<Vec<Vec<FormulaValue>>, String> {
        match expr {
            Expr::Unary { op, expr: inner } => {
                let mat = self.eval_array_expr(sheet_idx, origin, inner)?;
                let mut out = Vec::with_capacity(mat.len());
                for row in mat {
                    let mut out_row = Vec::with_capacity(row.len());
                    for cell in row {
                        let v = match cell.as_number() {
                            Ok(n) => FormulaValue::Number(match op {
                                UnaryOp::Plus => n,
                                UnaryOp::Minus => -n,
                            }),
                            Err(e) => FormulaValue::Error(e),
                        };
                        out_row.push(v);
                    }
                    out.push(out_row);
                }
                Ok(out)
            }
            Expr::Percent(inner) => {
                let mat = self.eval_array_expr(sheet_idx, origin, inner)?;
                let mut out = Vec::with_capacity(mat.len());
                for row in mat {
                    let mut out_row = Vec::with_capacity(row.len());
                    for cell in row {
                        let v = match cell.as_number() {
                            Ok(n) => FormulaValue::Number(n / 100.0),
                            Err(e) => FormulaValue::Error(e),
                        };
                        out_row.push(v);
                    }
                    out.push(out_row);
                }
                Ok(out)
            }
            Expr::Binary { op, left, right } => {
                let lm = self.eval_array_expr(sheet_idx, origin, left)?;
                let rm = self.eval_array_expr(sheet_idx, origin, right)?;
                if lm.is_empty() || rm.is_empty() {
                    return Ok(Vec::new());
                }
                let nrows = lm.len().max(rm.len());
                let ncols = lm
                    .first()
                    .map(|r| r.len())
                    .unwrap_or(1)
                    .max(rm.first().map(|r| r.len()).unwrap_or(1));
                let mut out = Vec::with_capacity(nrows);
                for r in 0..nrows {
                    let mut row = Vec::with_capacity(ncols);
                    for c in 0..ncols {
                        let lv = broadcast_cell(&lm, r, c);
                        let rv = broadcast_cell(&rm, r, c);
                        row.push(eval_binary_scalar(*op, lv, rv));
                    }
                    out.push(row);
                }
                Ok(out)
            }
            _ => self.eval_as_matrix(sheet_idx, origin, expr),
        }
    }

    fn eval_num_arg(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        args: &[Expr],
        idx: usize,
    ) -> Result<f64, String> {
        let Some(expr) = args.get(idx) else {
            return Err("#VALUE!".to_string());
        };
        self.eval_ast(sheet_idx, origin, expr).scalar().as_number()
    }

    fn eval_opt_num_arg(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        args: &[Expr],
        idx: usize,
        default: f64,
    ) -> Result<f64, String> {
        match args.get(idx) {
            None | Some(Expr::Literal(FormulaValue::Empty)) => Ok(default),
            Some(expr) => self.eval_ast(sheet_idx, origin, expr).scalar().as_number(),
        }
    }

    fn eval_text_arg(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        args: &[Expr],
        idx: usize,
    ) -> Result<String, String> {
        let Some(expr) = args.get(idx) else {
            return Err("#VALUE!".to_string());
        };
        self.eval_ast(sheet_idx, origin, expr).scalar().as_text()
    }

    fn eval_function(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        name: &str,
        args: &[Expr],
    ) -> FormulaValue {
        let clean = strip_xl_prefixes(name);
        let n = clean.as_str();
        if let Some(res) = self.eval_lookup_ref(sheet_idx, origin, n, args) {
            return res;
        }
        if let Some(res) = self.eval_math_trig(sheet_idx, origin, n, args) {
            return res;
        }
        if let Some(res) = self.eval_statistical(sheet_idx, origin, n, args) {
            return res;
        }
        if let Some(res) = self.eval_logical_info(sheet_idx, origin, n, args) {
            return res;
        }
        if let Some(res) = self.eval_text(sheet_idx, origin, n, args) {
            return res;
        }
        if let Some(res) = self.eval_date_time(sheet_idx, origin, n, args) {
            return res;
        }
        if let Some(res) = self.eval_financial(sheet_idx, origin, n, args) {
            return res;
        }
        if let Some(res) = self.eval_dynamic_array(sheet_idx, origin, n, args) {
            return res;
        }
        FormulaValue::Error("#NAME?".to_string())
    }

    // ========================================================================
    // Category 1: Lookup & Reference Functions
    // ========================================================================

    fn eval_lookup_ref(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        name: &str,
        args: &[Expr],
    ) -> Option<FormulaValue> {
        let res = match name {
            "VLOOKUP" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let needle = self.eval_ast(sheet_idx, origin, &args[0]).scalar();
                if needle.is_error() {
                    return Some(needle);
                }
                let table = match self.eval_as_matrix(sheet_idx, origin, &args[1]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let col_idx = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(n) if n >= 1.0 => (n.floor() as usize) - 1,
                    Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let approx =
                    if args.len() >= 4 && !matches!(args[3], Expr::Literal(FormulaValue::Empty)) {
                        match self
                            .eval_ast(sheet_idx, origin, &args[3])
                            .scalar()
                            .as_bool()
                        {
                            Ok(b) => b,
                            Err(e) => return Some(FormulaValue::Error(e)),
                        }
                    } else {
                        true
                    };
                if table.is_empty() || col_idx >= table[0].len() {
                    return Some(FormulaValue::Error("#REF!".to_string()));
                }
                if !approx {
                    for row in &table {
                        if let Some(first) = row.first()
                            && exact_lookup_match(first, &needle)
                        {
                            return Some(row.get(col_idx).cloned().unwrap_or(FormulaValue::Empty));
                        }
                    }
                    FormulaValue::Error("#N/A".to_string())
                } else {
                    let mut best: Option<usize> = None;
                    for (idx, row) in table.iter().enumerate() {
                        if let Some(first) = row.first() {
                            if !same_lookup_type(first, &needle) {
                                continue;
                            }
                            let ord = compare_values(first, &needle);
                            if ord != std::cmp::Ordering::Greater {
                                best = Some(idx);
                            } else {
                                break;
                            }
                        }
                    }
                    match best {
                        Some(r) => table[r]
                            .get(col_idx)
                            .cloned()
                            .unwrap_or(FormulaValue::Empty),
                        None => FormulaValue::Error("#N/A".to_string()),
                    }
                }
            }
            "HLOOKUP" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let needle = self.eval_ast(sheet_idx, origin, &args[0]).scalar();
                if needle.is_error() {
                    return Some(needle);
                }
                let table = match self.eval_as_matrix(sheet_idx, origin, &args[1]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let row_idx = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(n) if n >= 1.0 => (n.floor() as usize) - 1,
                    Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let approx =
                    if args.len() >= 4 && !matches!(args[3], Expr::Literal(FormulaValue::Empty)) {
                        match self
                            .eval_ast(sheet_idx, origin, &args[3])
                            .scalar()
                            .as_bool()
                        {
                            Ok(b) => b,
                            Err(e) => return Some(FormulaValue::Error(e)),
                        }
                    } else {
                        true
                    };
                if row_idx >= table.len() || table.is_empty() {
                    return Some(FormulaValue::Error("#REF!".to_string()));
                }
                let first_row = &table[0];
                if !approx {
                    for (c, cell) in first_row.iter().enumerate() {
                        if exact_lookup_match(cell, &needle) {
                            return Some(
                                table[row_idx]
                                    .get(c)
                                    .cloned()
                                    .unwrap_or(FormulaValue::Empty),
                            );
                        }
                    }
                    FormulaValue::Error("#N/A".to_string())
                } else {
                    let mut best: Option<usize> = None;
                    for (c, cell) in first_row.iter().enumerate() {
                        if !same_lookup_type(cell, &needle) {
                            continue;
                        }
                        if compare_values(cell, &needle) != std::cmp::Ordering::Greater {
                            best = Some(c);
                        } else {
                            break;
                        }
                    }
                    match best {
                        Some(c) => table[row_idx]
                            .get(c)
                            .cloned()
                            .unwrap_or(FormulaValue::Empty),
                        None => FormulaValue::Error("#N/A".to_string()),
                    }
                }
            }
            "LOOKUP" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let needle = self.eval_ast(sheet_idx, origin, &args[0]).scalar();
                if needle.is_error() {
                    return Some(needle);
                }
                let m1 = match self.eval_as_matrix(sheet_idx, origin, &args[1]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if m1.is_empty() {
                    return Some(FormulaValue::Error("#N/A".to_string()));
                }
                let (lookup_vec, result_vec) = if args.len() >= 3 {
                    let m2 = match self.eval_as_matrix(sheet_idx, origin, &args[2]) {
                        Ok(m) => m,
                        Err(e) => return Some(FormulaValue::Error(e)),
                    };
                    (flatten_vector(&m1), flatten_vector(&m2))
                } else {
                    // Array form: if wider than tall, search top row & return bottom row
                    let rows = m1.len();
                    let cols = m1[0].len();
                    if cols > rows {
                        (m1[0].clone(), m1[rows - 1].clone())
                    } else {
                        let first_col: Vec<FormulaValue> = m1
                            .iter()
                            .map(|r| r.first().cloned().unwrap_or(FormulaValue::Empty))
                            .collect();
                        let last_col: Vec<FormulaValue> = m1
                            .iter()
                            .map(|r| r.last().cloned().unwrap_or(FormulaValue::Empty))
                            .collect();
                        (first_col, last_col)
                    }
                };
                let mut best: Option<usize> = None;
                for (i, cell) in lookup_vec.iter().enumerate() {
                    if !same_lookup_type(cell, &needle) {
                        continue;
                    }
                    if compare_values(cell, &needle) != std::cmp::Ordering::Greater {
                        best = Some(i);
                    } else {
                        break;
                    }
                }
                match best {
                    Some(i) => result_vec
                        .get(i)
                        .cloned()
                        .unwrap_or_else(|| FormulaValue::Error("#N/A".to_string())),
                    None => FormulaValue::Error("#N/A".to_string()),
                }
            }
            "XLOOKUP" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let needle = self.eval_ast(sheet_idx, origin, &args[0]).scalar();
                if needle.is_error() {
                    return Some(needle);
                }
                let lookup_mat = match self.eval_as_matrix(sheet_idx, origin, &args[1]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let ret_mat = match self.eval_as_matrix(sheet_idx, origin, &args[2]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let not_found =
                    if args.len() >= 4 && !matches!(args[3], Expr::Literal(FormulaValue::Empty)) {
                        Some(self.eval_ast(sheet_idx, origin, &args[3]))
                    } else {
                        None
                    };
                let match_mode = self
                    .eval_opt_num_arg(sheet_idx, origin, args, 4, 0.0)
                    .unwrap_or(0.0) as i32;
                let search_mode = self
                    .eval_opt_num_arg(sheet_idx, origin, args, 5, 1.0)
                    .unwrap_or(1.0) as i32;

                let is_horizontal = lookup_mat.len() == 1 && lookup_mat[0].len() > 1;
                let flat_lookup = flatten_vector(&lookup_mat);
                let found_idx = xmatch_find(&flat_lookup, &needle, match_mode, search_mode);

                match found_idx {
                    Some(idx) => {
                        if is_horizontal {
                            if ret_mat.len() == 1 {
                                ret_mat[0].get(idx).cloned().unwrap_or(FormulaValue::Empty)
                            } else {
                                let col_vec: Vec<Vec<FormulaValue>> = ret_mat
                                    .iter()
                                    .map(|r| {
                                        vec![r.get(idx).cloned().unwrap_or(FormulaValue::Empty)]
                                    })
                                    .collect();
                                FormulaValue::Array(col_vec)
                            }
                        } else if let Some(row) = ret_mat.get(idx) {
                            if row.len() == 1 {
                                row[0].clone()
                            } else {
                                FormulaValue::Array(vec![row.clone()])
                            }
                        } else {
                            FormulaValue::Error("#REF!".to_string())
                        }
                    }
                    None => not_found.unwrap_or_else(|| FormulaValue::Error("#N/A".to_string())),
                }
            }
            "XMATCH" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let needle = self.eval_ast(sheet_idx, origin, &args[0]).scalar();
                if needle.is_error() {
                    return Some(needle);
                }
                let lookup_mat = match self.eval_as_matrix(sheet_idx, origin, &args[1]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let match_mode = self
                    .eval_opt_num_arg(sheet_idx, origin, args, 2, 0.0)
                    .unwrap_or(0.0) as i32;
                let search_mode = self
                    .eval_opt_num_arg(sheet_idx, origin, args, 3, 1.0)
                    .unwrap_or(1.0) as i32;
                let flat = flatten_vector(&lookup_mat);
                match xmatch_find(&flat, &needle, match_mode, search_mode) {
                    Some(idx) => FormulaValue::Number((idx + 1) as f64),
                    None => FormulaValue::Error("#N/A".to_string()),
                }
            }
            "INDEX" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let row_n = if matches!(args[1], Expr::Literal(FormulaValue::Empty)) {
                    0isize
                } else {
                    match self.eval_num_arg(sheet_idx, origin, args, 1) {
                        Ok(n) => n.floor() as isize,
                        Err(e) => return Some(FormulaValue::Error(e)),
                    }
                };
                let col_n =
                    if args.len() >= 3 && !matches!(args[2], Expr::Literal(FormulaValue::Empty)) {
                        match self.eval_num_arg(sheet_idx, origin, args, 2) {
                            Ok(n) => n.floor() as isize,
                            Err(e) => return Some(FormulaValue::Error(e)),
                        }
                    } else if mat.len() == 1 && mat[0].len() > 1 {
                        return Some(if row_n >= 1 && (row_n as usize) <= mat[0].len() {
                            mat[0][(row_n as usize) - 1].clone()
                        } else {
                            FormulaValue::Error("#REF!".to_string())
                        });
                    } else if args.len() >= 3 {
                        0
                    } else {
                        1
                    };

                if row_n == 0 && col_n >= 1 {
                    let ci = (col_n as usize) - 1;
                    let col: Vec<Vec<FormulaValue>> = mat
                        .iter()
                        .map(|r| vec![r.get(ci).cloned().unwrap_or(FormulaValue::Empty)])
                        .collect();
                    return Some(FormulaValue::Array(col));
                }
                if col_n == 0 && row_n >= 1 {
                    let ri = (row_n as usize) - 1;
                    return Some(match mat.get(ri) {
                        Some(r) => FormulaValue::Array(vec![r.clone()]),
                        None => FormulaValue::Error("#REF!".to_string()),
                    });
                }
                if row_n == 0 && col_n == 0 {
                    return Some(FormulaValue::Array(mat));
                }
                if row_n < 1 || col_n < 1 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                mat.get((row_n as usize) - 1)
                    .and_then(|r| r.get((col_n as usize) - 1))
                    .cloned()
                    .unwrap_or_else(|| FormulaValue::Error("#REF!".to_string()))
            }
            "MATCH" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let needle = self.eval_ast(sheet_idx, origin, &args[0]).scalar();
                if needle.is_error() {
                    return Some(needle);
                }
                let mat = match self.eval_as_matrix(sheet_idx, origin, &args[1]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let match_type = self
                    .eval_opt_num_arg(sheet_idx, origin, args, 2, 1.0)
                    .unwrap_or(1.0) as i32;
                let flat = flatten_vector(&mat);
                match match_type {
                    0 => {
                        for (idx, cell) in flat.iter().enumerate() {
                            if exact_lookup_match(cell, &needle) {
                                return Some(FormulaValue::Number((idx + 1) as f64));
                            }
                        }
                        FormulaValue::Error("#N/A".to_string())
                    }
                    1 => {
                        let mut best: Option<usize> = None;
                        for (idx, cell) in flat.iter().enumerate() {
                            if !same_lookup_type(cell, &needle) {
                                continue;
                            }
                            if compare_values(cell, &needle) != std::cmp::Ordering::Greater {
                                best = Some(idx);
                            } else {
                                break;
                            }
                        }
                        match best {
                            Some(i) => FormulaValue::Number((i + 1) as f64),
                            None => FormulaValue::Error("#N/A".to_string()),
                        }
                    }
                    -1 => {
                        let mut best: Option<usize> = None;
                        for (idx, cell) in flat.iter().enumerate() {
                            if !same_lookup_type(cell, &needle) {
                                continue;
                            }
                            if compare_values(cell, &needle) != std::cmp::Ordering::Less {
                                best = Some(idx);
                            } else {
                                break;
                            }
                        }
                        match best {
                            Some(i) => FormulaValue::Number((i + 1) as f64),
                            None => FormulaValue::Error("#N/A".to_string()),
                        }
                    }
                    _ => FormulaValue::Error("#N/A".to_string()),
                }
            }
            "OFFSET" => match self.resolve_offset_range(sheet_idx, origin, args) {
                Ok((si, range)) => {
                    if range.start == range.end {
                        self.eval_cell(si, range.start)
                    } else {
                        FormulaValue::Array(self.eval_range_matrix(si, range))
                    }
                }
                Err(e) => FormulaValue::Error(e),
            },
            "INDIRECT" => match self.resolve_indirect_range(sheet_idx, origin, args) {
                Ok((si, range)) => {
                    if range.start == range.end {
                        self.eval_cell(si, range.start)
                    } else {
                        FormulaValue::Array(self.eval_range_matrix(si, range))
                    }
                }
                Err(e) => FormulaValue::Error(e),
            },
            "CHOOSE" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let idx = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(n) if n >= 1.0 => n.trunc() as usize,
                    Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if idx >= args.len() {
                    FormulaValue::Error("#VALUE!".to_string())
                } else {
                    self.eval_ast(sheet_idx, origin, &args[idx])
                }
            }
            "ROW" => {
                if args.is_empty() {
                    FormulaValue::Number(f64::from(origin.row + 1))
                } else {
                    match self.resolve_expr_range(sheet_idx, origin, &args[0]) {
                        Ok((_, range)) => {
                            if range.start.row == range.end.row {
                                FormulaValue::Number(f64::from(range.start.row + 1))
                            } else {
                                let rows: Vec<Vec<FormulaValue>> = (range.start.row
                                    ..=range.end.row)
                                    .map(|r| vec![FormulaValue::Number(f64::from(r + 1))])
                                    .collect();
                                FormulaValue::Array(rows)
                            }
                        }
                        Err(e) => FormulaValue::Error(e),
                    }
                }
            }
            "ROWS" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                if let Ok((_, range)) = self.resolve_expr_range(sheet_idx, origin, &args[0]) {
                    FormulaValue::Number(f64::from(range.height_rows()))
                } else {
                    match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                        Ok(m) => FormulaValue::Number(m.len() as f64),
                        Err(e) => FormulaValue::Error(e),
                    }
                }
            }
            "COLUMN" => {
                if args.is_empty() {
                    FormulaValue::Number(f64::from(origin.col + 1))
                } else {
                    match self.resolve_expr_range(sheet_idx, origin, &args[0]) {
                        Ok((_, range)) => {
                            if range.start.col == range.end.col {
                                FormulaValue::Number(f64::from(range.start.col + 1))
                            } else {
                                let row: Vec<FormulaValue> = (range.start.col..=range.end.col)
                                    .map(|c| FormulaValue::Number(f64::from(c + 1)))
                                    .collect();
                                FormulaValue::Array(vec![row])
                            }
                        }
                        Err(e) => FormulaValue::Error(e),
                    }
                }
            }
            "COLUMNS" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                if let Ok((_, range)) = self.resolve_expr_range(sheet_idx, origin, &args[0]) {
                    FormulaValue::Number(f64::from(range.width_cols()))
                } else {
                    match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                        Ok(m) => FormulaValue::Number(m.first().map_or(0, Vec::len) as f64),
                        Err(e) => FormulaValue::Error(e),
                    }
                }
            }
            "ADDRESS" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let row_1 = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(n) if (1.0..=1_048_576.0).contains(&n) => n.trunc() as u32,
                    Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let col_1 = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(n) if (1.0..=16_384.0).contains(&n) => n.trunc() as u32,
                    Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let abs_num = match self.eval_opt_num_arg(sheet_idx, origin, args, 2, 1.0) {
                    Ok(n) => n.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let a1 =
                    if args.len() >= 4 && !matches!(args[3], Expr::Literal(FormulaValue::Empty)) {
                        match self
                            .eval_ast(sheet_idx, origin, &args[3])
                            .scalar()
                            .as_bool()
                        {
                            Ok(b) => b,
                            Err(e) => return Some(FormulaValue::Error(e)),
                        }
                    } else {
                        true
                    };
                let sheet_text =
                    if args.len() >= 5 && !matches!(args[4], Expr::Literal(FormulaValue::Empty)) {
                        match self.eval_text_arg(sheet_idx, origin, args, 4) {
                            Ok(s) => Some(s),
                            Err(e) => return Some(FormulaValue::Error(e)),
                        }
                    } else {
                        None
                    };

                let (row_abs, col_abs) = match abs_num {
                    1 => (true, true),
                    2 => (true, false),
                    3 => (false, true),
                    4 => (false, false),
                    _ => return Some(FormulaValue::Error("#VALUE!".to_string())),
                };
                let core = if a1 {
                    format_cell_ref(CellCoord::new(row_1 - 1, col_1 - 1), col_abs, row_abs)
                } else {
                    let r_part = if row_abs {
                        format!("R{row_1}")
                    } else {
                        format!("R[{row_1}]")
                    };
                    let c_part = if col_abs {
                        format!("C{col_1}")
                    } else {
                        format!("C[{col_1}]")
                    };
                    format!("{r_part}{c_part}")
                };
                let out = match sheet_text {
                    Some(s) if !s.is_empty() => {
                        let needs_quote = s.contains(' ')
                            || s.contains('\'')
                            || s.contains('-')
                            || s.contains('!');
                        if needs_quote {
                            format!("'{}'!{core}", s.replace('\'', "''"))
                        } else {
                            format!("{s}!{core}")
                        }
                    }
                    _ => core,
                };
                FormulaValue::Text(out)
            }
            "TRANSPOSE" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if mat.is_empty() {
                    return Some(FormulaValue::Array(Vec::new()));
                }
                let nrows = mat.len();
                let ncols = mat.iter().map(Vec::len).max().unwrap_or(0);
                let mut out = vec![vec![FormulaValue::Empty; nrows]; ncols];
                for (r, row) in mat.into_iter().enumerate() {
                    for (c, val) in row.into_iter().enumerate() {
                        out[c][r] = val;
                    }
                }
                FormulaValue::Array(out)
            }
            "HYPERLINK" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                if args.len() >= 2 && !matches!(args[1], Expr::Literal(FormulaValue::Empty)) {
                    self.eval_ast(sheet_idx, origin, &args[1]).scalar()
                } else {
                    match self.eval_text_arg(sheet_idx, origin, args, 0) {
                        Ok(s) => FormulaValue::Text(s),
                        Err(e) => FormulaValue::Error(e),
                    }
                }
            }
            "FORMULATEXT" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                match self.resolve_expr_range(sheet_idx, origin, &args[0]) {
                    Ok((si, range)) => {
                        let c = range.start;
                        if let Some(rec) = self
                            .wb
                            .sheets
                            .get(si)
                            .and_then(|ws| ws.cells.get(c.row, c.col))
                            && let Some(ref f) = rec.formula
                        {
                            let expr = f.expr.trim();
                            let txt = if expr.starts_with('=') {
                                expr.to_string()
                            } else {
                                format!("={expr}")
                            };
                            FormulaValue::Text(txt)
                        } else {
                            FormulaValue::Error("#N/A".to_string())
                        }
                    }
                    Err(_) => FormulaValue::Error("#N/A".to_string()),
                }
            }
            "AREAS" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                match self.resolve_expr_range(sheet_idx, origin, &args[0]) {
                    Ok(_) => FormulaValue::Number(1.0),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            _ => return None,
        };
        Some(res)
    }

    // ========================================================================
    // Category 2: Math & Trigonometry Functions
    // ========================================================================

    fn eval_math_trig(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        name: &str,
        args: &[Expr],
    ) -> Option<FormulaValue> {
        let res = match name {
            "SUM" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) => FormulaValue::Number(nums.iter().sum()),
                Err(e) => FormulaValue::Error(e),
            },
            "SUMIF" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let crit_mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let crit_val = self.eval_ast(sheet_idx, origin, &args[1]).scalar();
                let sum_mat = if args.len() >= 3 {
                    // Excel anchors sum_range at its top-left with crit_range dimensions when it is a range ref
                    if let Ok((sum_si, sum_rng)) =
                        self.resolve_expr_range(sheet_idx, origin, &args[2])
                    {
                        let h = crit_mat.len().max(1) as u32;
                        let w = crit_mat.first().map_or(1, Vec::len).max(1) as u32;
                        let aligned = CellRange::new(
                            sum_rng.start,
                            CellCoord::new(
                                sum_rng.start.row.saturating_add(h - 1),
                                sum_rng.start.col.saturating_add(w - 1),
                            ),
                        );
                        self.eval_range_matrix(sum_si, aligned)
                    } else {
                        match self.eval_as_matrix(sheet_idx, origin, &args[2]) {
                            Ok(m) => m,
                            Err(e) => return Some(FormulaValue::Error(e)),
                        }
                    }
                } else {
                    crit_mat.clone()
                };
                let crit = Criteria::parse(&crit_val);
                let mut sum = 0.0;
                for (r, row) in crit_mat.iter().enumerate() {
                    for (c, cell) in row.iter().enumerate() {
                        if crit.matches(cell)
                            && let Some(FormulaValue::Number(n)) =
                                sum_mat.get(r).and_then(|sr| sr.get(c))
                        {
                            sum += *n;
                        }
                    }
                }
                FormulaValue::Number(sum)
            }
            "SUMIFS" => {
                if args.len() < 3 || !(args.len() - 1).is_multiple_of(2) {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let sum_mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pairs = match self.eval_criteria_pairs(sheet_idx, origin, &args[1..]) {
                    Ok(p) => p,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mut sum = 0.0;
                for (r, row) in sum_mat.iter().enumerate() {
                    for (c, cell) in row.iter().enumerate() {
                        if all_criteria_match(&pairs, r, c)
                            && let FormulaValue::Number(n) = cell
                        {
                            sum += *n;
                        }
                    }
                }
                FormulaValue::Number(sum)
            }
            "SUMPRODUCT" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mut mats = Vec::with_capacity(args.len());
                for a in args {
                    match self.eval_array_expr(sheet_idx, origin, a) {
                        Ok(m) => mats.push(m),
                        Err(e) => return Some(FormulaValue::Error(e)),
                    }
                }
                let nrows = mats[0].len();
                let ncols = mats[0].first().map_or(0, Vec::len);
                // Excel requires all arrays in SUMPRODUCT to have identical dimensions
                for m in &mats[1..] {
                    if m.len() != nrows || m.first().map_or(0, Vec::len) != ncols {
                        return Some(FormulaValue::Error("#VALUE!".to_string()));
                    }
                }
                let mut total = 0.0;
                for r in 0..nrows {
                    for c in 0..ncols {
                        let mut prod = 1.0;
                        for m in &mats {
                            let v = m
                                .get(r)
                                .and_then(|row| row.get(c))
                                .unwrap_or(&FormulaValue::Empty);
                            match v {
                                FormulaValue::Number(n) => prod *= *n,
                                FormulaValue::Bool(b) => prod *= if *b { 1.0 } else { 0.0 },
                                FormulaValue::Error(e) => {
                                    return Some(FormulaValue::Error(e.clone()));
                                }
                                _ => prod = 0.0,
                            }
                        }
                        total += prod;
                    }
                }
                FormulaValue::Number(total)
            }
            "SUBTOTAL" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let func_num = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(n) => n.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let (base_fn, skip_hidden) = if (1..=11).contains(&func_num) {
                    (func_num, false)
                } else if (101..=111).contains(&func_num) {
                    (func_num - 100, true)
                } else {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                };
                let vals = match self.collect_filtered_values(
                    sheet_idx,
                    origin,
                    &args[1..],
                    skip_hidden,
                    true,
                    false,
                ) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                eval_aggregate_core(base_fn, &vals, None)
            }
            "AGGREGATE" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let func_num = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(n) => n.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let options = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(n) => n.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if !(1..=19).contains(&func_num) || !(0..=7).contains(&options) {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let skip_nested = matches!(options, 0..=3);
                let skip_hidden = matches!(options, 1 | 3 | 5 | 7);
                let skip_errors = matches!(options, 2 | 3 | 6 | 7);

                let (ref_args, k_val) = if func_num >= 14 {
                    if args.len() < 4 {
                        return Some(FormulaValue::Error("#VALUE!".to_string()));
                    }
                    let k = match self.eval_num_arg(sheet_idx, origin, args, 3) {
                        Ok(v) => v,
                        Err(e) => return Some(FormulaValue::Error(e)),
                    };
                    (&args[2..3], Some(k))
                } else {
                    (&args[2..], None)
                };

                let vals = match self.collect_filtered_values(
                    sheet_idx,
                    origin,
                    ref_args,
                    skip_hidden,
                    skip_nested,
                    skip_errors,
                ) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                eval_aggregate_core(func_num, &vals, k_val)
            }
            "PRODUCT" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) => {
                    if nums.is_empty() {
                        FormulaValue::Number(0.0)
                    } else {
                        FormulaValue::Number(nums.iter().product())
                    }
                }
                Err(e) => FormulaValue::Error(e),
            },
            "SUMSQ" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) => FormulaValue::Number(nums.iter().map(|x| x * x).sum()),
                Err(e) => FormulaValue::Error(e),
            },
            "ABS" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) => FormulaValue::Number(n.abs()),
                Err(e) => FormulaValue::Error(e),
            },
            "SIGN" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) => FormulaValue::Number(if n > 0.0 {
                    1.0
                } else if n < 0.0 {
                    -1.0
                } else {
                    0.0
                }),
                Err(e) => FormulaValue::Error(e),
            },
            "ROUND" | "ROUNDUP" | "ROUNDDOWN" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let val = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(n) => n,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let digits = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(n) => n.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let factor = 10.0_f64.powi(digits);
                let out = match name {
                    "ROUND" => (val * factor).round() / factor,
                    "ROUNDUP" => val.signum() * (val.abs() * factor).ceil() / factor,
                    _ => (val * factor).trunc() / factor,
                };
                FormulaValue::Number(if out == 0.0 { 0.0 } else { out })
            }
            "INT" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) => FormulaValue::Number(n.floor()),
                Err(e) => FormulaValue::Error(e),
            },
            "TRUNC" => {
                let val = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(n) => n,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let digits = match self.eval_opt_num_arg(sheet_idx, origin, args, 1, 0.0) {
                    Ok(n) => n.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let factor = 10.0_f64.powi(digits);
                let out = (val * factor).trunc() / factor;
                FormulaValue::Number(if out == 0.0 { 0.0 } else { out })
            }
            "MOD" => {
                let n = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let d = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if d == 0.0 {
                    FormulaValue::Error("#DIV/0!".to_string())
                } else {
                    FormulaValue::Number(n - d * (n / d).floor())
                }
            }
            "QUOTIENT" => {
                let n = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let d = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if d == 0.0 {
                    FormulaValue::Error("#DIV/0!".to_string())
                } else {
                    FormulaValue::Number((n / d).trunc())
                }
            }
            "POWER" => {
                let a = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let b = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let r = a.powf(b);
                if r.is_finite() {
                    FormulaValue::Number(r)
                } else {
                    FormulaValue::Error("#NUM!".to_string())
                }
            }
            "SQRT" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) if n >= 0.0 => FormulaValue::Number(n.sqrt()),
                Ok(_) => FormulaValue::Error("#NUM!".to_string()),
                Err(e) => FormulaValue::Error(e),
            },
            "CEILING" => {
                let n = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let sig = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if sig == 0.0 {
                    FormulaValue::Number(0.0)
                } else if n > 0.0 && sig < 0.0 {
                    FormulaValue::Error("#NUM!".to_string())
                } else {
                    FormulaValue::Number((n / sig).ceil() * sig)
                }
            }
            "CEILING.MATH" => {
                let n = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let sig = match self.eval_opt_num_arg(sheet_idx, origin, args, 1, 1.0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mode = match self.eval_opt_num_arg(sheet_idx, origin, args, 2, 0.0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if sig == 0.0 {
                    FormulaValue::Number(0.0)
                } else {
                    let s = sig.abs();
                    let out = if n >= 0.0 || mode == 0.0 {
                        (n / s).ceil() * s
                    } else {
                        (n / s).floor() * s
                    };
                    FormulaValue::Number(if out == 0.0 { 0.0 } else { out })
                }
            }
            "FLOOR" => {
                let n = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let sig = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if sig == 0.0 {
                    if n == 0.0 {
                        FormulaValue::Number(0.0)
                    } else {
                        FormulaValue::Error("#DIV/0!".to_string())
                    }
                } else if (n > 0.0 && sig < 0.0) || (n < 0.0 && sig > 0.0) {
                    FormulaValue::Error("#NUM!".to_string())
                } else {
                    FormulaValue::Number((n / sig).floor() * sig)
                }
            }
            "FLOOR.MATH" => {
                let n = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let sig = match self.eval_opt_num_arg(sheet_idx, origin, args, 1, 1.0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mode = match self.eval_opt_num_arg(sheet_idx, origin, args, 2, 0.0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if sig == 0.0 {
                    FormulaValue::Number(0.0)
                } else {
                    let s = sig.abs();
                    let out = if n >= 0.0 || mode == 0.0 {
                        (n / s).floor() * s
                    } else {
                        (n / s).ceil() * s
                    };
                    FormulaValue::Number(if out == 0.0 { 0.0 } else { out })
                }
            }
            "MROUND" => {
                let n = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mult = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if mult == 0.0 {
                    FormulaValue::Number(0.0)
                } else if n != 0.0 && n.signum() != mult.signum() {
                    FormulaValue::Error("#NUM!".to_string())
                } else {
                    FormulaValue::Number((n / mult).round() * mult)
                }
            }
            "EVEN" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) => {
                    if n == 0.0 {
                        FormulaValue::Number(0.0)
                    } else {
                        let c = (n.abs() / 2.0).ceil() * 2.0;
                        FormulaValue::Number(c.copysign(n))
                    }
                }
                Err(e) => FormulaValue::Error(e),
            },
            "ODD" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) => {
                    if n == 0.0 {
                        FormulaValue::Number(1.0)
                    } else {
                        let mut c = n.abs().ceil() as u64;
                        if c.is_multiple_of(2) {
                            c += 1;
                        }
                        FormulaValue::Number((c as f64).copysign(n))
                    }
                }
                Err(e) => FormulaValue::Error(e),
            },
            "PI" => FormulaValue::Number(std::f64::consts::PI),
            "SIN" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) => FormulaValue::Number(n.sin()),
                Err(e) => FormulaValue::Error(e),
            },
            "COS" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) => FormulaValue::Number(n.cos()),
                Err(e) => FormulaValue::Error(e),
            },
            "TAN" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) => FormulaValue::Number(n.tan()),
                Err(e) => FormulaValue::Error(e),
            },
            "ASIN" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) if (-1.0..=1.0).contains(&n) => FormulaValue::Number(n.asin()),
                Ok(_) => FormulaValue::Error("#NUM!".to_string()),
                Err(e) => FormulaValue::Error(e),
            },
            "ACOS" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) if (-1.0..=1.0).contains(&n) => FormulaValue::Number(n.acos()),
                Ok(_) => FormulaValue::Error("#NUM!".to_string()),
                Err(e) => FormulaValue::Error(e),
            },
            "ATAN" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) => FormulaValue::Number(n.atan()),
                Err(e) => FormulaValue::Error(e),
            },
            "ATAN2" => {
                // Excel ATAN2(x_num, y_num) == y.atan2(x)
                let x = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let y = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if x == 0.0 && y == 0.0 {
                    FormulaValue::Error("#DIV/0!".to_string())
                } else {
                    FormulaValue::Number(y.atan2(x))
                }
            }
            "RADIANS" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) => FormulaValue::Number(n.to_radians()),
                Err(e) => FormulaValue::Error(e),
            },
            "DEGREES" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) => FormulaValue::Number(n.to_degrees()),
                Err(e) => FormulaValue::Error(e),
            },
            "EXP" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) => {
                    let r = n.exp();
                    if r.is_finite() {
                        FormulaValue::Number(r)
                    } else {
                        FormulaValue::Error("#NUM!".to_string())
                    }
                }
                Err(e) => FormulaValue::Error(e),
            },
            "LN" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) if n > 0.0 => FormulaValue::Number(n.ln()),
                Ok(_) => FormulaValue::Error("#NUM!".to_string()),
                Err(e) => FormulaValue::Error(e),
            },
            "LOG10" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) if n > 0.0 => FormulaValue::Number(n.log10()),
                Ok(_) => FormulaValue::Error("#NUM!".to_string()),
                Err(e) => FormulaValue::Error(e),
            },
            "LOG" => {
                let n = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let base = match self.eval_opt_num_arg(sheet_idx, origin, args, 1, 10.0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if n <= 0.0 || base <= 0.0 {
                    FormulaValue::Error("#NUM!".to_string())
                } else if (base - 1.0).abs() <= 1e-15 {
                    FormulaValue::Error("#DIV/0!".to_string())
                } else {
                    FormulaValue::Number(n.log(base))
                }
            }
            "FACT" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) if (0.0..=170.0).contains(&n) => {
                    let k = n.trunc() as u64;
                    let mut prod = 1.0f64;
                    for i in 2..=k {
                        prod *= i as f64;
                    }
                    FormulaValue::Number(prod)
                }
                Ok(_) => FormulaValue::Error("#NUM!".to_string()),
                Err(e) => FormulaValue::Error(e),
            },
            "COMBIN" => {
                let n = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v.trunc() as i64,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let k = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.trunc() as i64,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if n < 0 || k < 0 || k > n {
                    FormulaValue::Error("#NUM!".to_string())
                } else {
                    let kk = k.min(n - k) as u64;
                    let mut res = 1.0f64;
                    for i in 1..=kk {
                        res = res * ((n as u64 - kk + i) as f64) / (i as f64);
                    }
                    FormulaValue::Number(res.round())
                }
            }
            "PERMUT" => {
                let n = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v.trunc() as i64,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let k = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.trunc() as i64,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if n < 0 || k < 0 || k > n {
                    FormulaValue::Error("#NUM!".to_string())
                } else {
                    let mut res = 1.0f64;
                    for i in 0..(k as u64) {
                        res *= (n as u64 - i) as f64;
                    }
                    if res.is_finite() {
                        FormulaValue::Number(res)
                    } else {
                        FormulaValue::Error("#NUM!".to_string())
                    }
                }
            }
            "GCD" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) if !nums.is_empty() => {
                    let mut acc = 0u64;
                    for v in nums {
                        if v < 0.0 || v > (u64::MAX as f64) {
                            return Some(FormulaValue::Error("#NUM!".to_string()));
                        }
                        acc = gcd_u64(acc, v.trunc() as u64);
                    }
                    FormulaValue::Number(acc as f64)
                }
                Ok(_) => FormulaValue::Error("#VALUE!".to_string()),
                Err(e) => FormulaValue::Error(e),
            },
            "LCM" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) if !nums.is_empty() => {
                    let mut acc = 1u64;
                    for v in nums {
                        if v < 0.0 || v > (u64::MAX as f64) {
                            return Some(FormulaValue::Error("#NUM!".to_string()));
                        }
                        let iv = v.trunc() as u64;
                        if iv == 0 {
                            return Some(FormulaValue::Number(0.0));
                        }
                        let g = gcd_u64(acc, iv);
                        acc = match (acc / g).checked_mul(iv) {
                            Some(m) => m,
                            None => return Some(FormulaValue::Error("#NUM!".to_string())),
                        };
                    }
                    FormulaValue::Number(acc as f64)
                }
                Ok(_) => FormulaValue::Error("#VALUE!".to_string()),
                Err(e) => FormulaValue::Error(e),
            },
            "RAND" => FormulaValue::Number(self.next_rand_unit()),
            "RANDBETWEEN" => {
                let lo = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v.ceil() as i64,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let hi = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.floor() as i64,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if lo > hi {
                    FormulaValue::Error("#NUM!".to_string())
                } else {
                    let span = (hi - lo + 1) as f64;
                    let pick = lo + (self.next_rand_unit() * span).floor() as i64;
                    FormulaValue::Number(pick.min(hi) as f64)
                }
            }
            "ROMAN" => {
                let n = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v.trunc() as i64,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if !(0..=3999).contains(&n) {
                    FormulaValue::Error("#VALUE!".to_string())
                } else {
                    FormulaValue::Text(int_to_roman(n as u32))
                }
            }
            "ARABIC" => match self.eval_text_arg(sheet_idx, origin, args, 0) {
                Ok(s) => match roman_to_int(&s) {
                    Some(v) => FormulaValue::Number(v as f64),
                    None => FormulaValue::Error("#VALUE!".to_string()),
                },
                Err(e) => FormulaValue::Error(e),
            },
            "BASE" => {
                let n = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) if v >= 0.0 => v.trunc() as u64,
                    Ok(_) => return Some(FormulaValue::Error("#NUM!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let radix = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) if (2.0..=36.0).contains(&v) => v.trunc() as u32,
                    Ok(_) => return Some(FormulaValue::Error("#NUM!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let min_len = match self.eval_opt_num_arg(sheet_idx, origin, args, 2, 0.0) {
                    Ok(v) if v >= 0.0 => v.trunc() as usize,
                    Ok(_) => return Some(FormulaValue::Error("#NUM!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                FormulaValue::Text(format_base(n, radix, min_len))
            }
            "DECIMAL" => {
                let s = match self.eval_text_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let radix = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) if (2.0..=36.0).contains(&v) => v.trunc() as u32,
                    Ok(_) => return Some(FormulaValue::Error("#NUM!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                match u64::from_str_radix(s.trim(), radix) {
                    Ok(v) => FormulaValue::Number(v as f64),
                    Err(_) => FormulaValue::Error("#NUM!".to_string()),
                }
            }
            "MINVERSE" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                match matrix_inverse(&mat) {
                    Ok(inv) => FormulaValue::Array(inv),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            "MMULT" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let a = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let b = match self.eval_as_matrix(sheet_idx, origin, &args[1]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                match matrix_multiply(&a, &b) {
                    Ok(prod) => FormulaValue::Array(prod),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            _ => return None,
        };
        Some(res)
    }

    // ========================================================================
    // Category 3: Statistical Functions
    // ========================================================================

    fn eval_statistical(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        name: &str,
        args: &[Expr],
    ) -> Option<FormulaValue> {
        let res = match name {
            "AVERAGE" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) if !nums.is_empty() => {
                    FormulaValue::Number(nums.iter().sum::<f64>() / (nums.len() as f64))
                }
                Ok(_) => FormulaValue::Error("#DIV/0!".to_string()),
                Err(e) => FormulaValue::Error(e),
            },
            "AVERAGEA" => match self.collect_numbers_all(sheet_idx, origin, args) {
                Ok(nums) if !nums.is_empty() => {
                    FormulaValue::Number(nums.iter().sum::<f64>() / (nums.len() as f64))
                }
                Ok(_) => FormulaValue::Error("#DIV/0!".to_string()),
                Err(e) => FormulaValue::Error(e),
            },
            "AVERAGEIF" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let crit_mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let crit_val = self.eval_ast(sheet_idx, origin, &args[1]).scalar();
                let avg_mat = if args.len() >= 3 {
                    match self.eval_as_matrix(sheet_idx, origin, &args[2]) {
                        Ok(m) => m,
                        Err(e) => return Some(FormulaValue::Error(e)),
                    }
                } else {
                    crit_mat.clone()
                };
                let crit = Criteria::parse(&crit_val);
                let mut sum = 0.0;
                let mut cnt = 0usize;
                for (r, row) in crit_mat.iter().enumerate() {
                    for (c, cell) in row.iter().enumerate() {
                        if crit.matches(cell)
                            && let Some(FormulaValue::Number(n)) =
                                avg_mat.get(r).and_then(|sr| sr.get(c))
                        {
                            sum += *n;
                            cnt += 1;
                        }
                    }
                }
                if cnt == 0 {
                    FormulaValue::Error("#DIV/0!".to_string())
                } else {
                    FormulaValue::Number(sum / (cnt as f64))
                }
            }
            "AVERAGEIFS" => {
                if args.len() < 3 || !(args.len() - 1).is_multiple_of(2) {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let avg_mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pairs = match self.eval_criteria_pairs(sheet_idx, origin, &args[1..]) {
                    Ok(p) => p,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mut sum = 0.0;
                let mut cnt = 0usize;
                for (r, row) in avg_mat.iter().enumerate() {
                    for (c, cell) in row.iter().enumerate() {
                        if all_criteria_match(&pairs, r, c)
                            && let FormulaValue::Number(n) = cell
                        {
                            sum += *n;
                            cnt += 1;
                        }
                    }
                }
                if cnt == 0 {
                    FormulaValue::Error("#DIV/0!".to_string())
                } else {
                    FormulaValue::Number(sum / (cnt as f64))
                }
            }
            "COUNT" => {
                let vals = self.flatten_arg_values(sheet_idx, origin, args);
                let cnt = vals
                    .iter()
                    .filter(|v| matches!(v, FormulaValue::Number(_)))
                    .count();
                FormulaValue::Number(cnt as f64)
            }
            "COUNTA" => {
                let vals = self.flatten_arg_values(sheet_idx, origin, args);
                let cnt = vals
                    .iter()
                    .filter(|v| !matches!(v, FormulaValue::Empty))
                    .count();
                FormulaValue::Number(cnt as f64)
            }
            "COUNTBLANK" => {
                let vals = self.flatten_arg_values(sheet_idx, origin, args);
                let cnt = vals
                    .iter()
                    .filter(|v| match v {
                        FormulaValue::Empty => true,
                        FormulaValue::Text(s) => s.is_empty(),
                        _ => false,
                    })
                    .count();
                FormulaValue::Number(cnt as f64)
            }
            "COUNTIF" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let crit_mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let crit_val = self.eval_ast(sheet_idx, origin, &args[1]).scalar();
                let crit = Criteria::parse(&crit_val);
                let mut count = 0usize;
                for row in &crit_mat {
                    for cell in row {
                        if crit.matches(cell) {
                            count += 1;
                        }
                    }
                }
                FormulaValue::Number(count as f64)
            }
            "COUNTIFS" => {
                if args.len() < 2 || !args.len().is_multiple_of(2) {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let pairs = match self.eval_criteria_pairs(sheet_idx, origin, args) {
                    Ok(p) => p,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let rows = pairs.first().map_or(0, |(m, _)| m.len());
                let cols = pairs
                    .first()
                    .and_then(|(m, _)| m.first())
                    .map_or(0, Vec::len);
                let mut count = 0usize;
                for r in 0..rows {
                    for c in 0..cols {
                        if all_criteria_match(&pairs, r, c) {
                            count += 1;
                        }
                    }
                }
                FormulaValue::Number(count as f64)
            }
            "MIN" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) => FormulaValue::Number(nums.into_iter().reduce(f64::min).unwrap_or(0.0)),
                Err(e) => FormulaValue::Error(e),
            },
            "MINA" => match self.collect_numbers_all(sheet_idx, origin, args) {
                Ok(nums) => FormulaValue::Number(nums.into_iter().reduce(f64::min).unwrap_or(0.0)),
                Err(e) => FormulaValue::Error(e),
            },
            "MINIFS" => {
                if args.len() < 3 || !(args.len() - 1).is_multiple_of(2) {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pairs = match self.eval_criteria_pairs(sheet_idx, origin, &args[1..]) {
                    Ok(p) => p,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mut best: Option<f64> = None;
                for (r, row) in mat.iter().enumerate() {
                    for (c, cell) in row.iter().enumerate() {
                        if all_criteria_match(&pairs, r, c)
                            && let FormulaValue::Number(n) = cell
                        {
                            best = Some(best.map_or(*n, |cur| cur.min(*n)));
                        }
                    }
                }
                FormulaValue::Number(best.unwrap_or(0.0))
            }
            "MAX" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) => FormulaValue::Number(nums.into_iter().reduce(f64::max).unwrap_or(0.0)),
                Err(e) => FormulaValue::Error(e),
            },
            "MAXA" => match self.collect_numbers_all(sheet_idx, origin, args) {
                Ok(nums) => FormulaValue::Number(nums.into_iter().reduce(f64::max).unwrap_or(0.0)),
                Err(e) => FormulaValue::Error(e),
            },
            "MAXIFS" => {
                if args.len() < 3 || !(args.len() - 1).is_multiple_of(2) {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pairs = match self.eval_criteria_pairs(sheet_idx, origin, &args[1..]) {
                    Ok(p) => p,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mut best: Option<f64> = None;
                for (r, row) in mat.iter().enumerate() {
                    for (c, cell) in row.iter().enumerate() {
                        if all_criteria_match(&pairs, r, c)
                            && let FormulaValue::Number(n) = cell
                        {
                            best = Some(best.map_or(*n, |cur| cur.max(*n)));
                        }
                    }
                }
                FormulaValue::Number(best.unwrap_or(0.0))
            }
            "MEDIAN" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) => stat_median(&nums),
                Err(e) => FormulaValue::Error(e),
            },
            "MODE" | "MODE.SNGL" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) => stat_mode(&nums),
                Err(e) => FormulaValue::Error(e),
            },
            "STDEV" | "STDEV.S" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) => stat_variance(&nums, true)
                    .map_or_else(FormulaValue::Error, |v| FormulaValue::Number(v.sqrt())),
                Err(e) => FormulaValue::Error(e),
            },
            "STDEVP" | "STDEV.P" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) => stat_variance(&nums, false)
                    .map_or_else(FormulaValue::Error, |v| FormulaValue::Number(v.sqrt())),
                Err(e) => FormulaValue::Error(e),
            },
            "VAR" | "VAR.S" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) => stat_variance(&nums, true)
                    .map_or_else(FormulaValue::Error, FormulaValue::Number),
                Err(e) => FormulaValue::Error(e),
            },
            "VARP" | "VAR.P" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) => stat_variance(&nums, false)
                    .map_or_else(FormulaValue::Error, FormulaValue::Number),
                Err(e) => FormulaValue::Error(e),
            },
            "RANK" | "RANK.EQ" | "RANK.AVG" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let target = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let nums = match self.collect_numbers(sheet_idx, origin, &args[1..2]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let asc = match self.eval_opt_num_arg(sheet_idx, origin, args, 2, 0.0) {
                    Ok(v) => v != 0.0,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mut better = 0usize;
                let mut equal = 0usize;
                for &x in &nums {
                    if (x - target).abs() <= 1e-12 {
                        equal += 1;
                    } else if (asc && x < target) || (!asc && x > target) {
                        better += 1;
                    }
                }
                if equal == 0 {
                    FormulaValue::Error("#N/A".to_string())
                } else if name == "RANK.AVG" {
                    let avg_rank = (better as f64) + 1.0 + ((equal - 1) as f64) / 2.0;
                    FormulaValue::Number(avg_rank)
                } else {
                    FormulaValue::Number((better + 1) as f64)
                }
            }
            "LARGE" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let nums = match self.collect_numbers(sheet_idx, origin, &args[0..1]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let k = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                stat_large(&nums, k)
            }
            "SMALL" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let nums = match self.collect_numbers(sheet_idx, origin, &args[0..1]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let k = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                stat_small(&nums, k)
            }
            "PERCENTILE" | "PERCENTILE.INC" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let nums = match self.collect_numbers(sheet_idx, origin, &args[0..1]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let k = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                stat_percentile_inc(&nums, k)
            }
            "PERCENTILE.EXC" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let nums = match self.collect_numbers(sheet_idx, origin, &args[0..1]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let k = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                stat_percentile_exc(&nums, k)
            }
            "QUARTILE" | "QUARTILE.INC" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let nums = match self.collect_numbers(sheet_idx, origin, &args[0..1]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let q = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if !(0..=4).contains(&q) {
                    FormulaValue::Error("#NUM!".to_string())
                } else {
                    stat_percentile_inc(&nums, f64::from(q) / 4.0)
                }
            }
            "QUARTILE.EXC" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let nums = match self.collect_numbers(sheet_idx, origin, &args[0..1]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let q = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if !(1..=3).contains(&q) {
                    FormulaValue::Error("#NUM!".to_string())
                } else {
                    stat_percentile_exc(&nums, f64::from(q) / 4.0)
                }
            }
            "PERCENTRANK" | "PERCENTRANK.INC" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mut nums = match self.collect_numbers(sheet_idx, origin, &args[0..1]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let x = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let sig = match self.eval_opt_num_arg(sheet_idx, origin, args, 2, 3.0) {
                    Ok(v) if v >= 1.0 => v.trunc() as i32,
                    Ok(_) => return Some(FormulaValue::Error("#NUM!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if nums.is_empty() {
                    return Some(FormulaValue::Error("#NUM!".to_string()));
                }
                nums.sort_by(f64::total_cmp);
                let n = nums.len();
                if x < nums[0] || x > nums[n - 1] {
                    return Some(FormulaValue::Error("#N/A".to_string()));
                }
                let raw_rank = if n == 1 {
                    1.0
                } else {
                    let mut below = 0usize;
                    let mut exact = None;
                    for (i, &v) in nums.iter().enumerate() {
                        if (v - x).abs() <= 1e-12 {
                            exact = Some(i);
                            break;
                        }
                        if v < x {
                            below = i;
                        }
                    }
                    if let Some(idx) = exact {
                        (idx as f64) / ((n - 1) as f64)
                    } else {
                        let lo = nums[below];
                        let hi = nums[below + 1];
                        let frac = if (hi - lo).abs() <= 1e-15 {
                            0.0
                        } else {
                            (x - lo) / (hi - lo)
                        };
                        ((below as f64) + frac) / ((n - 1) as f64)
                    }
                };
                let factor = 10.0_f64.powi(sig);
                FormulaValue::Number((raw_rank * factor).trunc() / factor)
            }
            "CORREL" | "PEARSON" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let (xs, ys) =
                    match self.collect_number_pairs(sheet_idx, origin, &args[0], &args[1]) {
                        Ok(p) => p,
                        Err(e) => return Some(FormulaValue::Error(e)),
                    };
                let n = xs.len();
                if n < 2 {
                    return Some(FormulaValue::Error("#DIV/0!".to_string()));
                }
                let mx = xs.iter().sum::<f64>() / (n as f64);
                let my = ys.iter().sum::<f64>() / (n as f64);
                let mut num = 0.0;
                let mut dx2 = 0.0;
                let mut dy2 = 0.0;
                for (&x, &y) in xs.iter().zip(ys.iter()) {
                    let dx = x - mx;
                    let dy = y - my;
                    num += dx * dy;
                    dx2 += dx * dx;
                    dy2 += dy * dy;
                }
                let denom = (dx2 * dy2).sqrt();
                if denom == 0.0 {
                    FormulaValue::Error("#DIV/0!".to_string())
                } else {
                    FormulaValue::Number(num / denom)
                }
            }
            "RSQ" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let (ys, xs) =
                    match self.collect_number_pairs(sheet_idx, origin, &args[0], &args[1]) {
                        Ok(p) => p,
                        Err(e) => return Some(FormulaValue::Error(e)),
                    };
                let n = xs.len();
                if n < 2 {
                    return Some(FormulaValue::Error("#DIV/0!".to_string()));
                }
                let mx = xs.iter().sum::<f64>() / (n as f64);
                let my = ys.iter().sum::<f64>() / (n as f64);
                let mut num = 0.0;
                let mut dx2 = 0.0;
                let mut dy2 = 0.0;
                for (&x, &y) in xs.iter().zip(ys.iter()) {
                    let dx = x - mx;
                    let dy = y - my;
                    num += dx * dy;
                    dx2 += dx * dx;
                    dy2 += dy * dy;
                }
                let denom = dx2 * dy2;
                if denom <= 0.0 {
                    FormulaValue::Error("#DIV/0!".to_string())
                } else {
                    FormulaValue::Number((num * num) / denom)
                }
            }
            "STEYX" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let (ys, xs) =
                    match self.collect_number_pairs(sheet_idx, origin, &args[0], &args[1]) {
                        Ok(p) => p,
                        Err(e) => return Some(FormulaValue::Error(e)),
                    };
                let n = xs.len();
                if n < 3 {
                    return Some(FormulaValue::Error("#DIV/0!".to_string()));
                }
                let mx = xs.iter().sum::<f64>() / (n as f64);
                let my = ys.iter().sum::<f64>() / (n as f64);
                let mut sxy = 0.0;
                let mut sxx = 0.0;
                let mut syy = 0.0;
                for (&x, &y) in xs.iter().zip(ys.iter()) {
                    let dx = x - mx;
                    let dy = y - my;
                    sxy += dx * dy;
                    sxx += dx * dx;
                    syy += dy * dy;
                }
                if sxx <= 0.0 {
                    FormulaValue::Error("#DIV/0!".to_string())
                } else {
                    let rss = (syy - (sxy * sxy) / sxx).max(0.0);
                    FormulaValue::Number((rss / ((n - 2) as f64)).sqrt())
                }
            }
            "SKEW" | "SKEW.P" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) => {
                    let n = nums.len();
                    let is_pop = name == "SKEW.P";
                    if (!is_pop && n < 3) || (is_pop && n < 1) {
                        return Some(FormulaValue::Error("#DIV/0!".to_string()));
                    }
                    let nf = n as f64;
                    let mean = nums.iter().sum::<f64>() / nf;
                    let m2: f64 = nums.iter().map(|&x| (x - mean).powi(2)).sum();
                    let denom_var = if is_pop { nf } else { nf - 1.0 };
                    let sd = (m2 / denom_var).sqrt();
                    if sd <= 0.0 {
                        FormulaValue::Error("#DIV/0!".to_string())
                    } else {
                        let m3_z: f64 = nums.iter().map(|&x| ((x - mean) / sd).powi(3)).sum();
                        if is_pop {
                            FormulaValue::Number(m3_z / nf)
                        } else {
                            FormulaValue::Number(nf / ((nf - 1.0) * (nf - 2.0)) * m3_z)
                        }
                    }
                }
                Err(e) => FormulaValue::Error(e),
            },
            "KURT" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) => {
                    let n = nums.len();
                    if n < 4 {
                        return Some(FormulaValue::Error("#DIV/0!".to_string()));
                    }
                    let nf = n as f64;
                    let mean = nums.iter().sum::<f64>() / nf;
                    let m2: f64 = nums.iter().map(|&x| (x - mean).powi(2)).sum();
                    let sd = (m2 / (nf - 1.0)).sqrt();
                    if sd <= 0.0 {
                        FormulaValue::Error("#DIV/0!".to_string())
                    } else {
                        let m4_z: f64 = nums.iter().map(|&x| ((x - mean) / sd).powi(4)).sum();
                        let term1 =
                            (nf * (nf + 1.0)) / ((nf - 1.0) * (nf - 2.0) * (nf - 3.0)) * m4_z;
                        let term2 = 3.0 * (nf - 1.0).powi(2) / ((nf - 2.0) * (nf - 3.0));
                        FormulaValue::Number(term1 - term2)
                    }
                }
                Err(e) => FormulaValue::Error(e),
            },
            "FISHER" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let x = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if x <= -1.0 || x >= 1.0 {
                    FormulaValue::Error("#NUM!".to_string())
                } else {
                    FormulaValue::Number(0.5 * ((1.0 + x) / (1.0 - x)).ln())
                }
            }
            "FISHERINV" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let y = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                FormulaValue::Number(y.tanh())
            }
            "STANDARDIZE" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let x = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mean = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let sd = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if sd <= 0.0 {
                    FormulaValue::Error("#NUM!".to_string())
                } else {
                    FormulaValue::Number((x - mean) / sd)
                }
            }
            "NORM.S.INV" | "NORMSINV" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let p = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                match standard_normal_inv(p) {
                    Ok(z) => FormulaValue::Number(z),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            "NORM.INV" | "NORMINV" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let p = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mean = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let sd = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if sd <= 0.0 {
                    return Some(FormulaValue::Error("#NUM!".to_string()));
                }
                match standard_normal_inv(p) {
                    Ok(z) => FormulaValue::Number(mean + z * sd),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            "CONFIDENCE" | "CONFIDENCE.NORM" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let alpha = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let sd = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let size = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v.trunc(),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if alpha <= 0.0 || alpha >= 1.0 || sd <= 0.0 || size < 1.0 {
                    return Some(FormulaValue::Error("#NUM!".to_string()));
                }
                match standard_normal_inv(1.0 - alpha * 0.5) {
                    Ok(z) => FormulaValue::Number(z * sd / size.sqrt()),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            "COVARIANCE.P" | "COVAR" | "COVARIANCE.S" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let (xs, ys) =
                    match self.collect_number_pairs(sheet_idx, origin, &args[0], &args[1]) {
                        Ok(p) => p,
                        Err(e) => return Some(FormulaValue::Error(e)),
                    };
                let n = xs.len();
                let sample = name == "COVARIANCE.S";
                if (sample && n < 2) || (!sample && n == 0) {
                    return Some(FormulaValue::Error("#DIV/0!".to_string()));
                }
                let mx = xs.iter().sum::<f64>() / (n as f64);
                let my = ys.iter().sum::<f64>() / (n as f64);
                let sum: f64 = xs
                    .iter()
                    .zip(ys.iter())
                    .map(|(&x, &y)| (x - mx) * (y - my))
                    .sum();
                let denom = if sample { (n - 1) as f64 } else { n as f64 };
                FormulaValue::Number(sum / denom)
            }
            "SLOPE" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                // Excel SLOPE(known_y's, known_x's)
                let (ys, xs) =
                    match self.collect_number_pairs(sheet_idx, origin, &args[0], &args[1]) {
                        Ok(p) => p,
                        Err(e) => return Some(FormulaValue::Error(e)),
                    };
                match linear_regression(&xs, &ys) {
                    Ok((slope, _)) => FormulaValue::Number(slope),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            "INTERCEPT" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let (ys, xs) =
                    match self.collect_number_pairs(sheet_idx, origin, &args[0], &args[1]) {
                        Ok(p) => p,
                        Err(e) => return Some(FormulaValue::Error(e)),
                    };
                match linear_regression(&xs, &ys) {
                    Ok((_, intercept)) => FormulaValue::Number(intercept),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            "FORECAST" | "FORECAST.LINEAR" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let x = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let (ys, xs) =
                    match self.collect_number_pairs(sheet_idx, origin, &args[1], &args[2]) {
                        Ok(p) => p,
                        Err(e) => return Some(FormulaValue::Error(e)),
                    };
                match linear_regression(&xs, &ys) {
                    Ok((slope, intercept)) => FormulaValue::Number(intercept + slope * x),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            "AVEDEV" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) if !nums.is_empty() => {
                    let mean = nums.iter().sum::<f64>() / (nums.len() as f64);
                    let sum: f64 = nums.iter().map(|&x| (x - mean).abs()).sum();
                    FormulaValue::Number(sum / (nums.len() as f64))
                }
                Ok(_) => FormulaValue::Error("#NUM!".to_string()),
                Err(e) => FormulaValue::Error(e),
            },
            "DEVSQ" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) if !nums.is_empty() => {
                    let mean = nums.iter().sum::<f64>() / (nums.len() as f64);
                    let sum: f64 = nums.iter().map(|&x| (x - mean).powi(2)).sum();
                    FormulaValue::Number(sum)
                }
                Ok(_) => FormulaValue::Number(0.0),
                Err(e) => FormulaValue::Error(e),
            },
            "GEOMEAN" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) if !nums.is_empty() => {
                    if nums.iter().any(|&x| x <= 0.0) {
                        FormulaValue::Error("#NUM!".to_string())
                    } else {
                        let log_sum: f64 = nums.iter().map(|&x| x.ln()).sum();
                        FormulaValue::Number((log_sum / (nums.len() as f64)).exp())
                    }
                }
                Ok(_) => FormulaValue::Error("#NUM!".to_string()),
                Err(e) => FormulaValue::Error(e),
            },
            "HARMEAN" => match self.collect_numbers(sheet_idx, origin, args) {
                Ok(nums) if !nums.is_empty() => {
                    if nums.iter().any(|&x| x <= 0.0) {
                        FormulaValue::Error("#NUM!".to_string())
                    } else {
                        let inv_sum: f64 = nums.iter().map(|&x| 1.0 / x).sum();
                        FormulaValue::Number((nums.len() as f64) / inv_sum)
                    }
                }
                Ok(_) => FormulaValue::Error("#NUM!".to_string()),
                Err(e) => FormulaValue::Error(e),
            },
            "TRIMMEAN" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mut nums = match self.collect_numbers(sheet_idx, origin, &args[0..1]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pct = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if nums.is_empty() || !(0.0..1.0).contains(&pct) {
                    return Some(FormulaValue::Error("#NUM!".to_string()));
                }
                nums.sort_by(f64::total_cmp);
                let trim_each = ((nums.len() as f64) * pct / 2.0).floor() as usize;
                let slice = &nums[trim_each..nums.len() - trim_each];
                if slice.is_empty() {
                    FormulaValue::Error("#DIV/0!".to_string())
                } else {
                    FormulaValue::Number(slice.iter().sum::<f64>() / (slice.len() as f64))
                }
            }
            "NORM.DIST" | "NORMDIST" => {
                if args.len() < 4 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let x = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mean = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let sd = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let cumulative = match self
                    .eval_ast(sheet_idx, origin, &args[3])
                    .scalar()
                    .as_bool()
                {
                    Ok(b) => b,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if sd <= 0.0 {
                    return Some(FormulaValue::Error("#NUM!".to_string()));
                }
                let z = (x - mean) / sd;
                if cumulative {
                    FormulaValue::Number(standard_normal_cdf(z))
                } else {
                    FormulaValue::Number(standard_normal_pdf(z) / sd)
                }
            }
            "NORM.S.DIST" | "NORMSDIST" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let z = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let cumulative = if args.len() >= 2 {
                    match self
                        .eval_ast(sheet_idx, origin, &args[1])
                        .scalar()
                        .as_bool()
                    {
                        Ok(b) => b,
                        Err(e) => return Some(FormulaValue::Error(e)),
                    }
                } else {
                    true
                };
                if cumulative {
                    FormulaValue::Number(standard_normal_cdf(z))
                } else {
                    FormulaValue::Number(standard_normal_pdf(z))
                }
            }
            "PERCENTOF" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let sub = match self.collect_numbers(sheet_idx, origin, &args[0..1]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let all = match self.collect_numbers(sheet_idx, origin, &args[1..2]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let denom: f64 = all.iter().sum();
                if denom == 0.0 {
                    FormulaValue::Error("#DIV/0!".to_string())
                } else {
                    let numer: f64 = sub.iter().sum();
                    FormulaValue::Number(numer / denom)
                }
            }
            "FREQUENCY" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let data = match self.collect_numbers(sheet_idx, origin, &args[0..1]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let bins = match self.collect_numbers(sheet_idx, origin, &args[1..2]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mut counts = vec![0usize; bins.len() + 1];
                for x in data {
                    // Excel assigns each value x to the bin with the smallest threshold >= x
                    // (ties go to the earliest bin index); values exceeding all bins go to overflow.
                    let mut best: Option<(usize, f64)> = None;
                    for (idx, &b) in bins.iter().enumerate() {
                        if x <= b && best.is_none_or(|(_, bv)| b < bv) {
                            best = Some((idx, b));
                        }
                    }
                    let slot = best.map(|(i, _)| i).unwrap_or(bins.len());
                    counts[slot] += 1;
                }
                let grid = counts
                    .into_iter()
                    .map(|c| vec![FormulaValue::Number(c as f64)])
                    .collect();
                FormulaValue::Array(grid)
            }
            _ => return None,
        };
        Some(res)
    }

    // ========================================================================
    // Category 4: Logical & Info Functions
    // ========================================================================

    fn eval_logical_info(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        name: &str,
        args: &[Expr],
    ) -> Option<FormulaValue> {
        let res = match name {
            "IF" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let cond = self.eval_ast(sheet_idx, origin, &args[0]).scalar();
                match cond.as_bool() {
                    Ok(true) => self.eval_ast(sheet_idx, origin, &args[1]),
                    Ok(false) => {
                        if args.len() >= 3 {
                            self.eval_ast(sheet_idx, origin, &args[2])
                        } else {
                            FormulaValue::Bool(false)
                        }
                    }
                    Err(e) => FormulaValue::Error(e),
                }
            }
            "IFS" => {
                if args.len() < 2 || !args.len().is_multiple_of(2) {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                for pair in args.chunks(2) {
                    let cond = self.eval_ast(sheet_idx, origin, &pair[0]).scalar();
                    match cond.as_bool() {
                        Ok(true) => return Some(self.eval_ast(sheet_idx, origin, &pair[1])),
                        Ok(false) => continue,
                        Err(e) => return Some(FormulaValue::Error(e)),
                    }
                }
                FormulaValue::Error("#N/A".to_string())
            }
            "IFERROR" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let val = self.eval_ast(sheet_idx, origin, &args[0]);
                if val.is_error() {
                    self.eval_ast(sheet_idx, origin, &args[1])
                } else {
                    val
                }
            }
            "IFNA" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let val = self.eval_ast(sheet_idx, origin, &args[0]);
                if matches!(&val, FormulaValue::Error(e) if e == "#N/A") {
                    self.eval_ast(sheet_idx, origin, &args[1])
                } else {
                    val
                }
            }
            "SWITCH" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let target = self.eval_ast(sheet_idx, origin, &args[0]).scalar();
                if target.is_error() {
                    return Some(target);
                }
                let rest = &args[1..];
                let pairs_count = rest.len() / 2;
                for i in 0..pairs_count {
                    let cand = self.eval_ast(sheet_idx, origin, &rest[i * 2]).scalar();
                    if values_equal_ci(&target, &cand) {
                        return Some(self.eval_ast(sheet_idx, origin, &rest[i * 2 + 1]));
                    }
                }
                if !rest.len().is_multiple_of(2) {
                    self.eval_ast(sheet_idx, origin, &rest[rest.len() - 1])
                } else {
                    FormulaValue::Error("#N/A".to_string())
                }
            }
            "AND" => {
                let vals = self.flatten_arg_values(sheet_idx, origin, args);
                let mut found_logical = false;
                for v in vals {
                    match v {
                        FormulaValue::Error(e) => return Some(FormulaValue::Error(e)),
                        FormulaValue::Bool(b) => {
                            found_logical = true;
                            if !b {
                                return Some(FormulaValue::Bool(false));
                            }
                        }
                        FormulaValue::Number(n) => {
                            found_logical = true;
                            if n == 0.0 {
                                return Some(FormulaValue::Bool(false));
                            }
                        }
                        _ => {}
                    }
                }
                if !found_logical {
                    FormulaValue::Error("#VALUE!".to_string())
                } else {
                    FormulaValue::Bool(true)
                }
            }
            "OR" => {
                let vals = self.flatten_arg_values(sheet_idx, origin, args);
                let mut found_logical = false;
                for v in vals {
                    match v {
                        FormulaValue::Error(e) => return Some(FormulaValue::Error(e)),
                        FormulaValue::Bool(b) => {
                            found_logical = true;
                            if b {
                                return Some(FormulaValue::Bool(true));
                            }
                        }
                        FormulaValue::Number(n) => {
                            found_logical = true;
                            if n != 0.0 {
                                return Some(FormulaValue::Bool(true));
                            }
                        }
                        _ => {}
                    }
                }
                if !found_logical {
                    FormulaValue::Error("#VALUE!".to_string())
                } else {
                    FormulaValue::Bool(false)
                }
            }
            "NOT" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                match self
                    .eval_ast(sheet_idx, origin, &args[0])
                    .scalar()
                    .as_bool()
                {
                    Ok(b) => FormulaValue::Bool(!b),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            "XOR" => {
                let vals = self.flatten_arg_values(sheet_idx, origin, args);
                let mut found_logical = false;
                let mut true_cnt = 0usize;
                for v in vals {
                    match v {
                        FormulaValue::Error(e) => return Some(FormulaValue::Error(e)),
                        FormulaValue::Bool(b) => {
                            found_logical = true;
                            if b {
                                true_cnt += 1;
                            }
                        }
                        FormulaValue::Number(n) => {
                            found_logical = true;
                            if n != 0.0 {
                                true_cnt += 1;
                            }
                        }
                        _ => {}
                    }
                }
                if !found_logical {
                    FormulaValue::Error("#VALUE!".to_string())
                } else {
                    FormulaValue::Bool(!true_cnt.is_multiple_of(2))
                }
            }
            "TRUE" => FormulaValue::Bool(true),
            "FALSE" => FormulaValue::Bool(false),
            "ISBLANK" => {
                let v = args
                    .first()
                    .map(|a| self.eval_ast(sheet_idx, origin, a).scalar())
                    .unwrap_or(FormulaValue::Empty);
                FormulaValue::Bool(matches!(v, FormulaValue::Empty))
            }
            "ISERR" => {
                let v = args
                    .first()
                    .map(|a| self.eval_ast(sheet_idx, origin, a).scalar())
                    .unwrap_or(FormulaValue::Empty);
                FormulaValue::Bool(matches!(v, FormulaValue::Error(ref e) if e != "#N/A"))
            }
            "ISERROR" => {
                let v = args
                    .first()
                    .map(|a| self.eval_ast(sheet_idx, origin, a).scalar())
                    .unwrap_or(FormulaValue::Empty);
                FormulaValue::Bool(v.is_error())
            }
            "ISLOGICAL" => {
                let v = args
                    .first()
                    .map(|a| self.eval_ast(sheet_idx, origin, a).scalar())
                    .unwrap_or(FormulaValue::Empty);
                FormulaValue::Bool(matches!(v, FormulaValue::Bool(_)))
            }
            "ISNA" => {
                let v = args
                    .first()
                    .map(|a| self.eval_ast(sheet_idx, origin, a).scalar())
                    .unwrap_or(FormulaValue::Empty);
                FormulaValue::Bool(matches!(v, FormulaValue::Error(ref e) if e == "#N/A"))
            }
            "ISNONTEXT" => {
                let v = args
                    .first()
                    .map(|a| self.eval_ast(sheet_idx, origin, a).scalar())
                    .unwrap_or(FormulaValue::Empty);
                FormulaValue::Bool(!matches!(v, FormulaValue::Text(_)))
            }
            "ISNUMBER" => {
                let v = args
                    .first()
                    .map(|a| self.eval_ast(sheet_idx, origin, a).scalar())
                    .unwrap_or(FormulaValue::Empty);
                FormulaValue::Bool(matches!(v, FormulaValue::Number(_)))
            }
            "ISTEXT" => {
                let v = args
                    .first()
                    .map(|a| self.eval_ast(sheet_idx, origin, a).scalar())
                    .unwrap_or(FormulaValue::Empty);
                FormulaValue::Bool(matches!(v, FormulaValue::Text(_)))
            }
            "ISEVEN" | "ISODD" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let v = self.eval_ast(sheet_idx, origin, &args[0]).scalar();
                match v {
                    FormulaValue::Error(e) => FormulaValue::Error(e),
                    FormulaValue::Bool(_) => FormulaValue::Error("#VALUE!".to_string()),
                    _ => match v.as_number() {
                        Ok(n) => {
                            let iv = n.trunc() as i64;
                            let is_even = iv % 2 == 0;
                            FormulaValue::Bool(if name == "ISEVEN" { is_even } else { !is_even })
                        }
                        Err(e) => FormulaValue::Error(e),
                    },
                }
            }
            "NA" => FormulaValue::Error("#N/A".to_string()),
            "ERROR.TYPE" => {
                let v = args
                    .first()
                    .map(|a| self.eval_ast(sheet_idx, origin, a).scalar())
                    .unwrap_or(FormulaValue::Empty);
                match v {
                    FormulaValue::Error(ref e) => {
                        let code = match e.as_str() {
                            "#NULL!" => Some(1.0),
                            "#DIV/0!" => Some(2.0),
                            "#VALUE!" => Some(3.0),
                            "#REF!" => Some(4.0),
                            "#NAME?" => Some(5.0),
                            "#NUM!" => Some(6.0),
                            "#N/A" => Some(7.0),
                            "#GETTING_DATA" => Some(8.0),
                            "#SPILL!" => Some(9.0),
                            "#CALC!" => Some(14.0),
                            _ => None,
                        };
                        match code {
                            Some(c) => FormulaValue::Number(c),
                            None => FormulaValue::Error("#N/A".to_string()),
                        }
                    }
                    _ => FormulaValue::Error("#N/A".to_string()),
                }
            }
            "TYPE" => {
                let v = args
                    .first()
                    .map(|a| self.eval_ast(sheet_idx, origin, a))
                    .unwrap_or(FormulaValue::Empty);
                let code = match v {
                    FormulaValue::Empty | FormulaValue::Number(_) => 1.0,
                    FormulaValue::Text(_) => 2.0,
                    FormulaValue::Bool(_) => 4.0,
                    FormulaValue::Error(_) => 16.0,
                    FormulaValue::Array(_) => 64.0,
                };
                FormulaValue::Number(code)
            }
            "N" => {
                let v = args
                    .first()
                    .map(|a| self.eval_ast(sheet_idx, origin, a).scalar())
                    .unwrap_or(FormulaValue::Empty);
                match v {
                    FormulaValue::Number(n) => FormulaValue::Number(n),
                    FormulaValue::Bool(b) => FormulaValue::Number(if b { 1.0 } else { 0.0 }),
                    FormulaValue::Error(e) => FormulaValue::Error(e),
                    _ => FormulaValue::Number(0.0),
                }
            }
            "T" => {
                let v = args
                    .first()
                    .map(|a| self.eval_ast(sheet_idx, origin, a).scalar())
                    .unwrap_or(FormulaValue::Empty);
                match v {
                    FormulaValue::Text(s) => FormulaValue::Text(s),
                    FormulaValue::Error(e) => FormulaValue::Error(e),
                    _ => FormulaValue::Text(String::new()),
                }
            }
            _ => return None,
        };
        Some(res)
    }

    // ========================================================================
    // Category 5: Text Functions
    // ========================================================================

    fn eval_text(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        name: &str,
        args: &[Expr],
    ) -> Option<FormulaValue> {
        let res = match name {
            "CONCAT" | "CONCATENATE" => {
                let vals = self.flatten_arg_values(sheet_idx, origin, args);
                let mut out = String::new();
                for v in vals {
                    match v.as_text() {
                        Ok(s) => out.push_str(&s),
                        Err(e) => return Some(FormulaValue::Error(e)),
                    }
                }
                FormulaValue::Text(out)
            }
            "TEXTJOIN" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let delim = match self.eval_text_arg(sheet_idx, origin, args, 0) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let ignore_empty = match self
                    .eval_ast(sheet_idx, origin, &args[1])
                    .scalar()
                    .as_bool()
                {
                    Ok(b) => b,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let vals = self.flatten_arg_values(sheet_idx, origin, &args[2..]);
                let mut parts = Vec::new();
                for v in vals {
                    match v.as_text() {
                        Ok(s) => {
                            if ignore_empty && s.is_empty() {
                                continue;
                            }
                            parts.push(s);
                        }
                        Err(e) => return Some(FormulaValue::Error(e)),
                    }
                }
                FormulaValue::Text(parts.join(&delim))
            }
            "LEFT" => {
                let text = match self.eval_text_arg(sheet_idx, origin, args, 0) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let n = match self.eval_opt_num_arg(sheet_idx, origin, args, 1, 1.0) {
                    Ok(v) if v >= 0.0 => v.floor() as usize,
                    Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                FormulaValue::Text(text.chars().take(n).collect())
            }
            "RIGHT" => {
                let text = match self.eval_text_arg(sheet_idx, origin, args, 0) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let n = match self.eval_opt_num_arg(sheet_idx, origin, args, 1, 1.0) {
                    Ok(v) if v >= 0.0 => v.floor() as usize,
                    Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let chars: Vec<char> = text.chars().collect();
                let start = chars.len().saturating_sub(n);
                FormulaValue::Text(chars[start..].iter().collect())
            }
            "MID" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let text = match self.eval_text_arg(sheet_idx, origin, args, 0) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let start_1 = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) if v >= 1.0 => v.floor() as usize,
                    Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let count = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) if v >= 0.0 => v.floor() as usize,
                    Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                FormulaValue::Text(text.chars().skip(start_1 - 1).take(count).collect())
            }
            "LEN" => match self.eval_text_arg(sheet_idx, origin, args, 0) {
                Ok(s) => FormulaValue::Number(s.chars().count() as f64),
                Err(e) => FormulaValue::Error(e),
            },
            "LENB" => match self.eval_text_arg(sheet_idx, origin, args, 0) {
                Ok(s) => {
                    let bytes: usize = s
                        .chars()
                        .map(|c| if (c as u32) > 0xFF { 2 } else { 1 })
                        .sum();
                    FormulaValue::Number(bytes as f64)
                }
                Err(e) => FormulaValue::Error(e),
            },
            "LOWER" => match self.eval_text_arg(sheet_idx, origin, args, 0) {
                Ok(s) => FormulaValue::Text(s.to_lowercase()),
                Err(e) => FormulaValue::Error(e),
            },
            "UPPER" => match self.eval_text_arg(sheet_idx, origin, args, 0) {
                Ok(s) => FormulaValue::Text(s.to_uppercase()),
                Err(e) => FormulaValue::Error(e),
            },
            "PROPER" => match self.eval_text_arg(sheet_idx, origin, args, 0) {
                Ok(s) => {
                    let mut out = String::with_capacity(s.len());
                    let mut cap_next = true;
                    for ch in s.chars() {
                        if ch.is_alphabetic() {
                            if cap_next {
                                for uc in ch.to_uppercase() {
                                    out.push(uc);
                                }
                                cap_next = false;
                            } else {
                                for lc in ch.to_lowercase() {
                                    out.push(lc);
                                }
                            }
                        } else {
                            out.push(ch);
                            cap_next = true;
                        }
                    }
                    FormulaValue::Text(out)
                }
                Err(e) => FormulaValue::Error(e),
            },
            "TRIM" => match self.eval_text_arg(sheet_idx, origin, args, 0) {
                Ok(s) => FormulaValue::Text(s.split_whitespace().collect::<Vec<_>>().join(" ")),
                Err(e) => FormulaValue::Error(e),
            },
            "CLEAN" => match self.eval_text_arg(sheet_idx, origin, args, 0) {
                Ok(s) => FormulaValue::Text(s.chars().filter(|&c| (c as u32) >= 32).collect()),
                Err(e) => FormulaValue::Error(e),
            },
            "SUBSTITUTE" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let text = match self.eval_text_arg(sheet_idx, origin, args, 0) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let old_t = match self.eval_text_arg(sheet_idx, origin, args, 1) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let new_t = match self.eval_text_arg(sheet_idx, origin, args, 2) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if old_t.is_empty() {
                    return Some(FormulaValue::Text(text));
                }
                if args.len() >= 4 && !matches!(args[3], Expr::Literal(FormulaValue::Empty)) {
                    let inst = match self.eval_num_arg(sheet_idx, origin, args, 3) {
                        Ok(n) if n >= 1.0 => n.trunc() as usize,
                        Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                        Err(e) => return Some(FormulaValue::Error(e)),
                    };
                    let mut out = String::with_capacity(text.len());
                    let mut rest = text.as_str();
                    let mut seen = 0usize;
                    while let Some(pos) = rest.find(&old_t) {
                        seen += 1;
                        out.push_str(&rest[..pos]);
                        if seen == inst {
                            out.push_str(&new_t);
                            out.push_str(&rest[pos + old_t.len()..]);
                            rest = "";
                            break;
                        }
                        out.push_str(&old_t);
                        rest = &rest[pos + old_t.len()..];
                    }
                    out.push_str(rest);
                    FormulaValue::Text(out)
                } else {
                    FormulaValue::Text(text.replace(&old_t, &new_t))
                }
            }
            "REPLACE" => {
                if args.len() < 4 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let old_t = match self.eval_text_arg(sheet_idx, origin, args, 0) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let start_1 = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(n) if n >= 1.0 => n.trunc() as usize,
                    Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let num_chars = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(n) if n >= 0.0 => n.trunc() as usize,
                    Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let new_t = match self.eval_text_arg(sheet_idx, origin, args, 3) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let chars: Vec<char> = old_t.chars().collect();
                let s_idx = (start_1 - 1).min(chars.len());
                let e_idx = (s_idx + num_chars).min(chars.len());
                let mut out: String = chars[..s_idx].iter().collect();
                out.push_str(&new_t);
                out.extend(&chars[e_idx..]);
                FormulaValue::Text(out)
            }
            "FIND" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let needle = match self.eval_text_arg(sheet_idx, origin, args, 0) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let hay = match self.eval_text_arg(sheet_idx, origin, args, 1) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let start_1 = match self.eval_opt_num_arg(sheet_idx, origin, args, 2, 1.0) {
                    Ok(n) if n >= 1.0 => n.trunc() as usize,
                    Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let hay_chars: Vec<char> = hay.chars().collect();
                if start_1 - 1 > hay_chars.len() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let sub: String = hay_chars[start_1 - 1..].iter().collect();
                match sub.find(&needle) {
                    Some(byte_pos) => {
                        let char_off = sub[..byte_pos].chars().count();
                        FormulaValue::Number((start_1 + char_off) as f64)
                    }
                    None => FormulaValue::Error("#VALUE!".to_string()),
                }
            }
            "SEARCH" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let needle = match self.eval_text_arg(sheet_idx, origin, args, 0) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let hay = match self.eval_text_arg(sheet_idx, origin, args, 1) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let start_1 = match self.eval_opt_num_arg(sheet_idx, origin, args, 2, 1.0) {
                    Ok(n) if n >= 1.0 => n.trunc() as usize,
                    Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                match wildcard_search(&needle, &hay, start_1 - 1) {
                    Some(pos_0) => FormulaValue::Number((pos_0 + 1) as f64),
                    None => FormulaValue::Error("#VALUE!".to_string()),
                }
            }
            "REPT" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let text = match self.eval_text_arg(sheet_idx, origin, args, 0) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let n = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) if v >= 0.0 => v.trunc() as usize,
                    Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if text.len().saturating_mul(n) > 32_767 {
                    FormulaValue::Error("#VALUE!".to_string())
                } else {
                    FormulaValue::Text(text.repeat(n))
                }
            }
            "TEXT" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let val = self.eval_ast(sheet_idx, origin, &args[0]).scalar();
                if val.is_error() {
                    return Some(val);
                }
                let fmt = match self.eval_text_arg(sheet_idx, origin, args, 1) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                match val.as_number() {
                    Ok(n) => FormulaValue::Text(format_number(n, &fmt, self.wb.date1904).text),
                    Err(_) => FormulaValue::Text(val.as_text().unwrap_or_default()),
                }
            }
            "VALUE" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let val = self.eval_ast(sheet_idx, origin, &args[0]).scalar();
                match val {
                    FormulaValue::Number(n) => FormulaValue::Number(n),
                    FormulaValue::Error(e) => FormulaValue::Error(e),
                    FormulaValue::Text(s) => match parse_excel_value_string(&s, self.wb.date1904) {
                        Some(n) => FormulaValue::Number(n),
                        None => FormulaValue::Error("#VALUE!".to_string()),
                    },
                    FormulaValue::Empty => FormulaValue::Number(0.0),
                    _ => FormulaValue::Error("#VALUE!".to_string()),
                }
            }
            "NUMBERVALUE" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let s = match self.eval_text_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let dec_sep =
                    if args.len() >= 2 && !matches!(args[1], Expr::Literal(FormulaValue::Empty)) {
                        match self.eval_text_arg(sheet_idx, origin, args, 1) {
                            Ok(v) => v.chars().next().unwrap_or('.'),
                            Err(e) => return Some(FormulaValue::Error(e)),
                        }
                    } else {
                        '.'
                    };
                let grp_sep =
                    if args.len() >= 3 && !matches!(args[2], Expr::Literal(FormulaValue::Empty)) {
                        match self.eval_text_arg(sheet_idx, origin, args, 2) {
                            Ok(v) => v.chars().next().unwrap_or(','),
                            Err(e) => return Some(FormulaValue::Error(e)),
                        }
                    } else if dec_sep == ',' {
                        '.'
                    } else {
                        ','
                    };
                match parse_numbervalue(&s, dec_sep, grp_sep) {
                    Some(n) => FormulaValue::Number(n),
                    None => FormulaValue::Error("#VALUE!".to_string()),
                }
            }
            "EXACT" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let a = match self.eval_text_arg(sheet_idx, origin, args, 0) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let b = match self.eval_text_arg(sheet_idx, origin, args, 1) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                FormulaValue::Bool(a == b)
            }
            "CHAR" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) if (1.0..=255.0).contains(&n) => {
                    let b = n.trunc() as u8;
                    FormulaValue::Text((b as char).to_string())
                }
                Ok(_) => FormulaValue::Error("#VALUE!".to_string()),
                Err(e) => FormulaValue::Error(e),
            },
            "CODE" => match self.eval_text_arg(sheet_idx, origin, args, 0) {
                Ok(s) => match s.chars().next() {
                    Some(c) => FormulaValue::Number(f64::from(c as u32)),
                    None => FormulaValue::Error("#VALUE!".to_string()),
                },
                Err(e) => FormulaValue::Error(e),
            },
            "UNICODE" => match self.eval_text_arg(sheet_idx, origin, args, 0) {
                Ok(s) => match s.chars().next() {
                    Some(c) => FormulaValue::Number(f64::from(c as u32)),
                    None => FormulaValue::Error("#VALUE!".to_string()),
                },
                Err(e) => FormulaValue::Error(e),
            },
            "UNICHAR" => match self.eval_num_arg(sheet_idx, origin, args, 0) {
                Ok(n) if n >= 1.0 => match char::from_u32(n.trunc() as u32) {
                    Some(c) => FormulaValue::Text(c.to_string()),
                    None => FormulaValue::Error("#VALUE!".to_string()),
                },
                Ok(_) => FormulaValue::Error("#VALUE!".to_string()),
                Err(e) => FormulaValue::Error(e),
            },
            "FIXED" => {
                let n = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let dec = match self.eval_opt_num_arg(sheet_idx, origin, args, 1, 2.0) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let no_commas =
                    if args.len() >= 3 && !matches!(args[2], Expr::Literal(FormulaValue::Empty)) {
                        match self
                            .eval_ast(sheet_idx, origin, &args[2])
                            .scalar()
                            .as_bool()
                        {
                            Ok(b) => b,
                            Err(e) => return Some(FormulaValue::Error(e)),
                        }
                    } else {
                        false
                    };
                FormulaValue::Text(format_fixed(n, dec, no_commas))
            }
            "DOLLAR" => {
                let n = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let dec = match self.eval_opt_num_arg(sheet_idx, origin, args, 1, 2.0) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let body = format_fixed(n.abs(), dec, false);
                if n < 0.0 {
                    FormulaValue::Text(format!("(${body})"))
                } else {
                    FormulaValue::Text(format!("${body}"))
                }
            }
            "TEXTBEFORE" | "TEXTAFTER" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let text = match self.eval_text_arg(sheet_idx, origin, args, 0) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let delim = match self.eval_text_arg(sheet_idx, origin, args, 1) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let instance_num = match self.eval_opt_num_arg(sheet_idx, origin, args, 2, 1.0) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let match_mode = match self.eval_opt_num_arg(sheet_idx, origin, args, 3, 0.0) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let match_end = match self.eval_opt_num_arg(sheet_idx, origin, args, 4, 0.0) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let if_not_found =
                    if args.len() >= 6 && !matches!(args[5], Expr::Literal(FormulaValue::Empty)) {
                        Some(self.eval_ast(sheet_idx, origin, &args[5]).scalar())
                    } else {
                        None
                    };
                if instance_num == 0 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let is_before = name == "TEXTBEFORE";
                match eval_text_before_after(
                    &text,
                    &delim,
                    instance_num,
                    match_mode != 0,
                    match_end != 0,
                    is_before,
                ) {
                    Some(s) => FormulaValue::Text(s),
                    None => if_not_found.unwrap_or_else(|| FormulaValue::Error("#N/A".to_string())),
                }
            }
            "TEXTSPLIT" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let text = match self.eval_text_arg(sheet_idx, origin, args, 0) {
                    Ok(s) => s,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let col_delim =
                    if args.len() >= 2 && !matches!(args[1], Expr::Literal(FormulaValue::Empty)) {
                        match self.eval_text_arg(sheet_idx, origin, args, 1) {
                            Ok(s) if !s.is_empty() => Some(s),
                            Ok(_) => None,
                            Err(e) => return Some(FormulaValue::Error(e)),
                        }
                    } else {
                        None
                    };
                let row_delim =
                    if args.len() >= 3 && !matches!(args[2], Expr::Literal(FormulaValue::Empty)) {
                        match self.eval_text_arg(sheet_idx, origin, args, 2) {
                            Ok(s) if !s.is_empty() => Some(s),
                            Ok(_) => None,
                            Err(e) => return Some(FormulaValue::Error(e)),
                        }
                    } else {
                        None
                    };
                let ignore_empty =
                    if args.len() >= 4 && !matches!(args[3], Expr::Literal(FormulaValue::Empty)) {
                        self.eval_ast(sheet_idx, origin, &args[3])
                            .scalar()
                            .as_bool()
                            .unwrap_or(false)
                    } else {
                        false
                    };
                let match_mode = self
                    .eval_opt_num_arg(sheet_idx, origin, args, 4, 0.0)
                    .unwrap_or(0.0) as i32;
                let pad_with =
                    if args.len() >= 6 && !matches!(args[5], Expr::Literal(FormulaValue::Empty)) {
                        self.eval_ast(sheet_idx, origin, &args[5]).scalar()
                    } else {
                        FormulaValue::Error("#N/A".to_string())
                    };

                let ci = match_mode != 0;
                let row_strs: Vec<String> = match row_delim {
                    Some(ref rd) => split_with_mode(&text, rd, ci, ignore_empty),
                    None => vec![text],
                };
                let mut grid: Vec<Vec<FormulaValue>> = Vec::with_capacity(row_strs.len());
                let mut max_cols = 0usize;
                for r_str in row_strs {
                    let cols: Vec<FormulaValue> = match col_delim {
                        Some(ref cd) => split_with_mode(&r_str, cd, ci, ignore_empty)
                            .into_iter()
                            .map(FormulaValue::Text)
                            .collect(),
                        None => vec![FormulaValue::Text(r_str)],
                    };
                    max_cols = max_cols.max(cols.len());
                    grid.push(cols);
                }
                for row in &mut grid {
                    while row.len() < max_cols {
                        row.push(pad_with.clone());
                    }
                }
                FormulaValue::Array(grid)
            }
            "VALUETOTEXT" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let val = self.eval_ast(sheet_idx, origin, &args[0]).scalar();
                let fmt = match self.eval_opt_num_arg(sheet_idx, origin, args, 1, 0.0) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if fmt != 0 && fmt != 1 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                FormulaValue::Text(format_value_to_text(&val, fmt == 1))
            }
            "ARRAYTOTEXT" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let raw = self.eval_ast(sheet_idx, origin, &args[0]);
                let fmt = match self.eval_opt_num_arg(sheet_idx, origin, args, 1, 0.0) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if fmt != 0 && fmt != 1 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mat = match raw {
                    FormulaValue::Array(rows) => rows,
                    other => vec![vec![other]],
                };
                if fmt == 0 {
                    let mut parts = Vec::new();
                    for row in &mat {
                        for cell in row {
                            parts.push(format_value_to_text(cell, false));
                        }
                    }
                    FormulaValue::Text(parts.join(", "))
                } else {
                    let rows_str: Vec<String> = mat
                        .iter()
                        .map(|row| {
                            row.iter()
                                .map(|c| format_value_to_text(c, true))
                                .collect::<Vec<_>>()
                                .join(",")
                        })
                        .collect();
                    FormulaValue::Text(format!("{{{}}}", rows_str.join(";")))
                }
            }
            "DISPIMG" => {
                // Office/Excel cell-embedded image marker: return clean empty string instead of #NAME?
                FormulaValue::Text(String::new())
            }
            _ => return None,
        };
        Some(res)
    }

    // ========================================================================
    // Category 6: Date & Time Functions
    // ========================================================================

    fn eval_date_time(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        name: &str,
        args: &[Expr],
    ) -> Option<FormulaValue> {
        let d1904 = self.wb.date1904;
        let res = match name {
            "DATE" => {
                let y = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let m = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let d = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                FormulaValue::Number(ymd_to_excel_serial(y, m, d, d1904))
            }
            "TIME" => {
                let h = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v.trunc() as i64,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let m = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.trunc() as i64,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let s = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v.trunc() as i64,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let total_secs = h * 3600 + m * 60 + s;
                if total_secs < 0 {
                    FormulaValue::Error("#NUM!".to_string())
                } else {
                    FormulaValue::Number(((total_secs % 86_400) as f64) / 86_400.0)
                }
            }
            "TODAY" => FormulaValue::Number(current_utc_serial(d1904, false)),
            "NOW" => FormulaValue::Number(current_utc_serial(d1904, true)),
            "YEAR" => match self.eval_date_arg(sheet_idx, origin, args, 0) {
                Ok(s) => FormulaValue::Number(f64::from(excel_serial_to_ymd(s, d1904).0)),
                Err(e) => FormulaValue::Error(e),
            },
            "MONTH" => match self.eval_date_arg(sheet_idx, origin, args, 0) {
                Ok(s) => FormulaValue::Number(f64::from(excel_serial_to_ymd(s, d1904).1)),
                Err(e) => FormulaValue::Error(e),
            },
            "DAY" => match self.eval_date_arg(sheet_idx, origin, args, 0) {
                Ok(s) => FormulaValue::Number(f64::from(excel_serial_to_ymd(s, d1904).2)),
                Err(e) => FormulaValue::Error(e),
            },
            "HOUR" => match self.eval_date_arg(sheet_idx, origin, args, 0) {
                Ok(s) => {
                    let secs = ((s.rem_euclid(1.0)) * 86_400.0).round() as u64 % 86_400;
                    FormulaValue::Number((secs / 3600) as f64)
                }
                Err(e) => FormulaValue::Error(e),
            },
            "MINUTE" => match self.eval_date_arg(sheet_idx, origin, args, 0) {
                Ok(s) => {
                    let secs = ((s.rem_euclid(1.0)) * 86_400.0).round() as u64 % 86_400;
                    FormulaValue::Number(((secs % 3600) / 60) as f64)
                }
                Err(e) => FormulaValue::Error(e),
            },
            "SECOND" => match self.eval_date_arg(sheet_idx, origin, args, 0) {
                Ok(s) => {
                    let secs = ((s.rem_euclid(1.0)) * 86_400.0).round() as u64 % 86_400;
                    FormulaValue::Number((secs % 60) as f64)
                }
                Err(e) => FormulaValue::Error(e),
            },
            "WEEKDAY" => {
                let s = match self.eval_date_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let ret_type = match self.eval_opt_num_arg(sheet_idx, origin, args, 1, 1.0) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let wd0 = excel_serial_to_ymd(s, d1904).3 as i32; // 0=Sun..6=Sat
                let out = match ret_type {
                    1 | 17 => wd0 + 1,
                    2 | 11 => ((wd0 + 6) % 7) + 1,
                    3 => (wd0 + 6) % 7,
                    12 => ((wd0 + 5) % 7) + 1,
                    13 => ((wd0 + 4) % 7) + 1,
                    14 => ((wd0 + 3) % 7) + 1,
                    15 => ((wd0 + 2) % 7) + 1,
                    16 => ((wd0 + 1) % 7) + 1,
                    _ => return Some(FormulaValue::Error("#NUM!".to_string())),
                };
                FormulaValue::Number(f64::from(out))
            }
            "WEEKNUM" => {
                let s = match self.eval_date_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let ret_type = match self.eval_opt_num_arg(sheet_idx, origin, args, 1, 1.0) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if ret_type == 21 {
                    FormulaValue::Number(f64::from(iso_week_num(s, d1904)))
                } else {
                    let week_start_wd: i32 = match ret_type {
                        1 | 17 => 0, // Sun
                        2 | 11 => 1, // Mon
                        12 => 2,
                        13 => 3,
                        14 => 4,
                        15 => 5,
                        16 => 6,
                        _ => return Some(FormulaValue::Error("#NUM!".to_string())),
                    };
                    let (y, _, _, _) = excel_serial_to_ymd(s, d1904);
                    let jan1 = ymd_to_excel_serial(y, 1, 1, d1904);
                    let jan1_wd = excel_serial_to_ymd(jan1, d1904).3 as i32;
                    let offset = (jan1_wd - week_start_wd).rem_euclid(7);
                    let day_of_year = (s.floor() - jan1.floor()) as i32;
                    FormulaValue::Number(f64::from((day_of_year + offset) / 7 + 1))
                }
            }
            "ISOWEEKNUM" => match self.eval_date_arg(sheet_idx, origin, args, 0) {
                Ok(s) => FormulaValue::Number(f64::from(iso_week_num(s, d1904))),
                Err(e) => FormulaValue::Error(e),
            },
            "DATEDIF" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let start = match self.eval_date_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v.floor(),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let end = match self.eval_date_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.floor(),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let unit = match self.eval_text_arg(sheet_idx, origin, args, 2) {
                    Ok(s) => s.trim().to_ascii_uppercase(),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if start > end {
                    return Some(FormulaValue::Error("#NUM!".to_string()));
                }
                let (y1, m1, d1, _) = excel_serial_to_ymd(start, d1904);
                let (y2, m2, d2, _) = excel_serial_to_ymd(end, d1904);
                match unit.as_str() {
                    "D" => FormulaValue::Number(end - start),
                    "Y" => {
                        let mut dy = y2 - y1;
                        if (m2, d2) < (m1, d1) {
                            dy -= 1;
                        }
                        FormulaValue::Number(f64::from(dy.max(0)))
                    }
                    "M" => {
                        let mut dm = (y2 - y1) * 12 + (m2 as i32 - m1 as i32);
                        if d2 < d1 {
                            dm -= 1;
                        }
                        FormulaValue::Number(f64::from(dm.max(0)))
                    }
                    "YM" => {
                        let mut dm = m2 as i32 - m1 as i32;
                        if d2 < d1 {
                            dm -= 1;
                        }
                        FormulaValue::Number(f64::from(dm.rem_euclid(12)))
                    }
                    "MD" => {
                        let md = if d2 >= d1 {
                            (d2 - d1) as i32
                        } else {
                            let prev_m = if m2 == 1 { 12 } else { m2 - 1 };
                            let prev_y = if m2 == 1 { y2 - 1 } else { y2 };
                            let dim = days_in_month(prev_y, prev_m);
                            (dim as i32) - (d1 as i32) + (d2 as i32)
                        };
                        FormulaValue::Number(f64::from(md.max(0)))
                    }
                    "YD" => {
                        let base_y = if (m2, d2) >= (m1, d1) { y2 } else { y2 - 1 };
                        let adj_d = d1.min(days_in_month(base_y, m1));
                        let adj_start = ymd_to_excel_serial(base_y, m1 as i32, adj_d as i32, d1904);
                        FormulaValue::Number((end - adj_start).max(0.0))
                    }
                    _ => FormulaValue::Error("#NUM!".to_string()),
                }
            }
            "DAYS" => {
                // Excel DAYS(end_date, start_date)
                let end = match self.eval_date_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v.floor(),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let start = match self.eval_date_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.floor(),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                FormulaValue::Number(end - start)
            }
            "DAYS360" => {
                let start = match self.eval_date_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v.floor(),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let end = match self.eval_date_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.floor(),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let euro =
                    if args.len() >= 3 && !matches!(args[2], Expr::Literal(FormulaValue::Empty)) {
                        match self
                            .eval_ast(sheet_idx, origin, &args[2])
                            .scalar()
                            .as_bool()
                        {
                            Ok(b) => b,
                            Err(e) => return Some(FormulaValue::Error(e)),
                        }
                    } else {
                        false
                    };
                FormulaValue::Number(f64::from(days360(start, end, euro, d1904)))
            }
            "EDATE" => {
                let start = match self.eval_date_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let months = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let (y, m, d, _) = excel_serial_to_ymd(start, d1904);
                let total_m = y * 12 + (m as i32 - 1) + months;
                let ty = total_m.div_euclid(12);
                let tm = (total_m.rem_euclid(12) + 1) as u32;
                let td = d.min(days_in_month(ty, tm));
                FormulaValue::Number(ymd_to_excel_serial(ty, tm as i32, td as i32, d1904))
            }
            "EOMONTH" => {
                let start = match self.eval_date_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let months = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let (y, m, _, _) = excel_serial_to_ymd(start, d1904);
                let total_m = y * 12 + (m as i32 - 1) + months;
                let ty = total_m.div_euclid(12);
                let tm = (total_m.rem_euclid(12) + 1) as u32;
                let last_day = days_in_month(ty, tm);
                FormulaValue::Number(ymd_to_excel_serial(ty, tm as i32, last_day as i32, d1904))
            }
            "WORKDAY" => {
                let start = match self.eval_date_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v.floor() as i64,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let days = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.trunc() as i64,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let holidays = match self.collect_holiday_set(sheet_idx, origin, args.get(2)) {
                    Ok(h) => h,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mut cur = start;
                let step = if days >= 0 { 1i64 } else { -1i64 };
                let mut remaining = days.abs();
                while remaining > 0 {
                    cur += step;
                    let wd = excel_serial_to_ymd(cur as f64, d1904).3;
                    if wd != 0 && wd != 6 && !holidays.contains(&cur) {
                        remaining -= 1;
                    }
                }
                FormulaValue::Number(cur as f64)
            }
            "NETWORKDAYS" => {
                let start = match self.eval_date_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v.floor() as i64,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let end = match self.eval_date_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.floor() as i64,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let holidays = match self.collect_holiday_set(sheet_idx, origin, args.get(2)) {
                    Ok(h) => h,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let (lo, hi, sign) = if start <= end {
                    (start, end, 1i64)
                } else {
                    (end, start, -1i64)
                };
                let mut count = 0i64;
                for d in lo..=hi {
                    let wd = excel_serial_to_ymd(d as f64, d1904).3;
                    if wd != 0 && wd != 6 && !holidays.contains(&d) {
                        count += 1;
                    }
                }
                FormulaValue::Number((count * sign) as f64)
            }
            "YEARFRAC" => {
                let s0 = match self.eval_date_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v.floor(),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let s1 = match self.eval_date_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.floor(),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let basis = match self.eval_opt_num_arg(sheet_idx, origin, args, 2, 0.0) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let (start, end) = if s0 <= s1 { (s0, s1) } else { (s1, s0) };
                let frac = match basis {
                    0 => f64::from(days360(start, end, false, d1904)) / 360.0,
                    1 => yearfrac_actual_actual(start, end, d1904),
                    2 => (end - start) / 360.0,
                    3 => (end - start) / 365.0,
                    4 => f64::from(days360(start, end, true, d1904)) / 360.0,
                    _ => return Some(FormulaValue::Error("#NUM!".to_string())),
                };
                FormulaValue::Number(frac)
            }
            "DATEVALUE" => match self.eval_text_arg(sheet_idx, origin, args, 0) {
                Ok(s) => match parse_date_string(&s, d1904) {
                    Some(serial) => FormulaValue::Number(serial.floor()),
                    None => FormulaValue::Error("#VALUE!".to_string()),
                },
                Err(e) => FormulaValue::Error(e),
            },
            "TIMEVALUE" => match self.eval_text_arg(sheet_idx, origin, args, 0) {
                Ok(s) => match parse_time_string(&s) {
                    Some(frac) => FormulaValue::Number(frac),
                    None => FormulaValue::Error("#VALUE!".to_string()),
                },
                Err(e) => FormulaValue::Error(e),
            },
            _ => return None,
        };
        Some(res)
    }

    // ========================================================================
    // Category 7: Financial Functions
    // ========================================================================

    fn eval_financial(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        name: &str,
        args: &[Expr],
    ) -> Option<FormulaValue> {
        let res = match name {
            "PMT" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let rate = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let nper = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pv = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let fv = match self.eval_opt_num_arg(sheet_idx, origin, args, 3, 0.0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let ptype = match self.eval_opt_num_arg(sheet_idx, origin, args, 4, 0.0) {
                    Ok(v) => {
                        if v != 0.0 {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                match fin_pmt(rate, nper, pv, fv, ptype) {
                    Ok(v) => FormulaValue::Number(v),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            "FV" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let rate = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let nper = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pmt = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pv = match self.eval_opt_num_arg(sheet_idx, origin, args, 3, 0.0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let ptype = match self.eval_opt_num_arg(sheet_idx, origin, args, 4, 0.0) {
                    Ok(v) => {
                        if v != 0.0 {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                FormulaValue::Number(fin_fv(rate, nper, pmt, pv, ptype))
            }
            "PV" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let rate = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let nper = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pmt = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let fv = match self.eval_opt_num_arg(sheet_idx, origin, args, 3, 0.0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let ptype = match self.eval_opt_num_arg(sheet_idx, origin, args, 4, 0.0) {
                    Ok(v) => {
                        if v != 0.0 {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if rate.abs() <= 1e-15 {
                    FormulaValue::Number(-(fv + pmt * nper))
                } else {
                    let pvif = (1.0 + rate).powf(nper);
                    FormulaValue::Number(
                        -(fv + pmt * (1.0 + rate * ptype) * (pvif - 1.0) / rate) / pvif,
                    )
                }
            }
            "NPV" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let rate = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if (1.0 + rate).abs() <= 1e-15 {
                    return Some(FormulaValue::Error("#DIV/0!".to_string()));
                }
                let flows = match self.collect_numbers(sheet_idx, origin, &args[1..]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mut sum = 0.0;
                for (i, &cf) in flows.iter().enumerate() {
                    sum += cf / (1.0 + rate).powi((i + 1) as i32);
                }
                FormulaValue::Number(sum)
            }
            "IRR" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let flows = match self.collect_numbers(sheet_idx, origin, &args[0..1]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let guess = match self.eval_opt_num_arg(sheet_idx, origin, args, 1, 0.1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                match fin_irr(&flows, guess) {
                    Ok(r) => FormulaValue::Number(r),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            "MIRR" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let flows = match self.collect_numbers(sheet_idx, origin, &args[0..1]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let fin_rate = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let reinv_rate = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let n = flows.len();
                if n < 2 || (1.0 + fin_rate).abs() <= 1e-15 || (1.0 + reinv_rate).abs() <= 1e-15 {
                    return Some(FormulaValue::Error("#DIV/0!".to_string()));
                }
                let mut fv_pos = 0.0;
                let mut pv_neg = 0.0;
                let mut has_pos = false;
                let mut has_neg = false;
                for (i, &cf) in flows.iter().enumerate() {
                    if cf > 0.0 {
                        has_pos = true;
                        fv_pos += cf * (1.0 + reinv_rate).powi((n - 1 - i) as i32);
                    } else if cf < 0.0 {
                        has_neg = true;
                        pv_neg += cf / (1.0 + fin_rate).powi(i as i32);
                    }
                }
                if !has_pos || !has_neg || pv_neg.abs() <= 1e-15 {
                    FormulaValue::Error("#DIV/0!".to_string())
                } else {
                    let ratio = -fv_pos / pv_neg;
                    if ratio <= 0.0 {
                        FormulaValue::Error("#NUM!".to_string())
                    } else {
                        FormulaValue::Number(ratio.powf(1.0 / ((n - 1) as f64)) - 1.0)
                    }
                }
            }
            "SYD" => {
                if args.len() < 4 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let cost = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let salvage = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let life = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let per = match self.eval_num_arg(sheet_idx, origin, args, 3) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if life <= 0.0 || per <= 0.0 || per > life {
                    FormulaValue::Error("#NUM!".to_string())
                } else {
                    FormulaValue::Number(
                        (cost - salvage) * (life - per + 1.0) * 2.0 / (life * (life + 1.0)),
                    )
                }
            }
            "FVSCHEDULE" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let principal = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let rates = match self.collect_numbers(sheet_idx, origin, &args[1..2]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mut acc = principal;
                for r in rates {
                    acc *= 1.0 + r;
                }
                FormulaValue::Number(acc)
            }
            "ISPMT" => {
                if args.len() < 4 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let rate = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let per = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let nper = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pv = match self.eval_num_arg(sheet_idx, origin, args, 3) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if nper == 0.0 {
                    FormulaValue::Error("#DIV/0!".to_string())
                } else {
                    FormulaValue::Number(pv * rate * (per / nper - 1.0))
                }
            }
            "CUMIPMT" | "CUMPRINC" => {
                if args.len() < 6 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let rate = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let nper = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.trunc(),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pv = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let start_p = match self.eval_num_arg(sheet_idx, origin, args, 3) {
                    Ok(v) => v.trunc(),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let end_p = match self.eval_num_arg(sheet_idx, origin, args, 4) {
                    Ok(v) => v.trunc(),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let ptype = match self.eval_num_arg(sheet_idx, origin, args, 5) {
                    Ok(v) => v.trunc(),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if rate <= 0.0
                    || nper <= 0.0
                    || pv <= 0.0
                    || start_p < 1.0
                    || end_p < start_p
                    || end_p > nper
                    || (ptype != 0.0 && ptype != 1.0)
                {
                    return Some(FormulaValue::Error("#NUM!".to_string()));
                }
                let pvif = (1.0 + rate).powf(nper);
                let pmt = -pv * (rate * pvif) / ((1.0 + rate * ptype) * (pvif - 1.0));
                let mut total = 0.0;
                let s_idx = start_p as i64;
                let e_idx = end_p as i64;
                for per in s_idx..=e_idx {
                    let ipmt = if ptype == 1.0 && per == 1 {
                        0.0
                    } else {
                        let eff_p = if ptype == 1.0 {
                            (per - 2) as f64
                        } else {
                            (per - 1) as f64
                        };
                        let pv_k = (1.0 + rate).powf(eff_p);
                        let bal = -(pv * pv_k + pmt * (1.0 + rate * ptype) * (pv_k - 1.0) / rate);
                        let mut i_val = bal * rate;
                        if ptype == 1.0 {
                            i_val /= 1.0 + rate;
                        }
                        i_val
                    };
                    if name == "CUMIPMT" {
                        total += ipmt;
                    } else {
                        total += pmt - ipmt;
                    }
                }
                FormulaValue::Number(total)
            }
            "NPER" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let rate = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pmt = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pv = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let fv = match self.eval_opt_num_arg(sheet_idx, origin, args, 3, 0.0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let ptype = match self.eval_opt_num_arg(sheet_idx, origin, args, 4, 0.0) {
                    Ok(v) => {
                        if v != 0.0 {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if rate.abs() <= 1e-15 {
                    if pmt == 0.0 {
                        FormulaValue::Error("#DIV/0!".to_string())
                    } else {
                        FormulaValue::Number(-(pv + fv) / pmt)
                    }
                } else {
                    let z = pmt * (1.0 + rate * ptype) / rate;
                    let ratio = (z - fv) / (pv + z);
                    if ratio <= 0.0 || 1.0 + rate <= 0.0 {
                        FormulaValue::Error("#NUM!".to_string())
                    } else {
                        FormulaValue::Number(ratio.ln() / (1.0 + rate).ln())
                    }
                }
            }
            "RATE" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let nper = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pmt = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pv = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let fv = match self.eval_opt_num_arg(sheet_idx, origin, args, 3, 0.0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let ptype = match self.eval_opt_num_arg(sheet_idx, origin, args, 4, 0.0) {
                    Ok(v) => {
                        if v != 0.0 {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let guess = match self.eval_opt_num_arg(sheet_idx, origin, args, 5, 0.1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                match fin_rate(nper, pmt, pv, fv, ptype, guess) {
                    Ok(r) => FormulaValue::Number(r),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            "IPMT" | "PPMT" => {
                if args.len() < 4 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let rate = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let per = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let nper = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pv = match self.eval_num_arg(sheet_idx, origin, args, 3) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let fv = match self.eval_opt_num_arg(sheet_idx, origin, args, 4, 0.0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let ptype = match self.eval_opt_num_arg(sheet_idx, origin, args, 5, 0.0) {
                    Ok(v) => {
                        if v != 0.0 {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if per < 1.0 || per > nper {
                    return Some(FormulaValue::Error("#NUM!".to_string()));
                }
                let pmt = match fin_pmt(rate, nper, pv, fv, ptype) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let ipmt = if ptype != 0.0 && (per - 1.0).abs() <= 1e-12 {
                    0.0
                } else {
                    let prev_bal = fin_fv(rate, per - 1.0, pmt, pv, ptype);
                    let raw_int = prev_bal * rate;
                    if ptype != 0.0 {
                        raw_int / (1.0 + rate)
                    } else {
                        raw_int
                    }
                };
                if name == "IPMT" {
                    FormulaValue::Number(ipmt)
                } else {
                    FormulaValue::Number(pmt - ipmt)
                }
            }
            "SLN" => {
                let cost = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let salvage = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let life = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if life == 0.0 {
                    FormulaValue::Error("#DIV/0!".to_string())
                } else {
                    FormulaValue::Number((cost - salvage) / life)
                }
            }
            "DB" => {
                if args.len() < 4 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let cost = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let salvage = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let life = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let period = match self.eval_num_arg(sheet_idx, origin, args, 3) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let month = match self.eval_opt_num_arg(sheet_idx, origin, args, 4, 12.0) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if cost < 0.0
                    || salvage < 0.0
                    || life <= 0.0
                    || period < 1
                    || !(1..=12).contains(&month)
                {
                    return Some(FormulaValue::Error("#NUM!".to_string()));
                }
                let max_per = if month == 12 {
                    life as i32
                } else {
                    (life as i32) + 1
                };
                if period > max_per {
                    return Some(FormulaValue::Error("#NUM!".to_string()));
                }
                if cost == 0.0 {
                    return Some(FormulaValue::Number(0.0));
                }
                let rate_raw = 1.0 - (salvage / cost).powf(1.0 / life);
                let rate = (rate_raw * 1000.0).round() / 1000.0;
                let mut total_dep = 0.0;
                let mut cur_dep = 0.0;
                for p in 1..=period {
                    cur_dep = if p == 1 {
                        cost * rate * f64::from(month) / 12.0
                    } else if p == (life as i32) + 1 {
                        (cost - total_dep) * rate * f64::from(12 - month) / 12.0
                    } else {
                        (cost - total_dep) * rate
                    };
                    total_dep += cur_dep;
                }
                FormulaValue::Number(cur_dep)
            }
            "DDB" => {
                if args.len() < 4 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let cost = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let salvage = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let life = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let period = match self.eval_num_arg(sheet_idx, origin, args, 3) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let factor = match self.eval_opt_num_arg(sheet_idx, origin, args, 4, 2.0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if cost < 0.0
                    || salvage < 0.0
                    || life <= 0.0
                    || period < 1
                    || f64::from(period) > life
                    || factor <= 0.0
                {
                    return Some(FormulaValue::Error("#NUM!".to_string()));
                }
                let mut total_dep = 0.0;
                let mut dep = 0.0;
                for _ in 1..=period {
                    let rem = cost - total_dep;
                    dep = (rem * factor / life).min((rem - salvage).max(0.0));
                    total_dep += dep;
                }
                FormulaValue::Number(dep)
            }
            "EFFECT" => {
                let nom = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let npery = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.trunc(),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if nom <= 0.0 || npery < 1.0 {
                    FormulaValue::Error("#NUM!".to_string())
                } else {
                    FormulaValue::Number((1.0 + nom / npery).powf(npery) - 1.0)
                }
            }
            "NOMINAL" => {
                let eff = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let npery = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) => v.trunc(),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if eff <= 0.0 || npery < 1.0 {
                    FormulaValue::Error("#NUM!".to_string())
                } else {
                    FormulaValue::Number(npery * ((1.0 + eff).powf(1.0 / npery) - 1.0))
                }
            }
            "XNPV" => {
                if args.len() < 3 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let rate = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let values = match self.collect_numbers(sheet_idx, origin, &args[1..2]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let dates = match self.collect_numbers(sheet_idx, origin, &args[2..3]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                match xnpv_eval(rate, &values, &dates) {
                    Ok(v) => FormulaValue::Number(v),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            "XIRR" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let values = match self.collect_numbers(sheet_idx, origin, &args[0..1]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let dates = match self.collect_numbers(sheet_idx, origin, &args[1..2]) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let guess = match self.eval_opt_num_arg(sheet_idx, origin, args, 2, 0.1) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                match xirr_solve(&values, &dates, guess) {
                    Ok(r) => FormulaValue::Number(r),
                    Err(e) => FormulaValue::Error(e),
                }
            }
            _ => return None,
        };
        Some(res)
    }

    // ========================================================================
    // Category 8: Dynamic Arrays & Functional Functions
    // ========================================================================

    fn eval_dynamic_array(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        name: &str,
        args: &[Expr],
    ) -> Option<FormulaValue> {
        let res = match name {
            "FILTER" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let data = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mask = match self.eval_array_expr(sheet_idx, origin, &args[1]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let mut out_rows = Vec::new();
                if mask.len() == data.len() {
                    for (r, row) in data.iter().enumerate() {
                        let keep = mask
                            .get(r)
                            .and_then(|mr| mr.first())
                            .and_then(|v| v.as_bool().ok())
                            .unwrap_or(false);
                        if keep {
                            out_rows.push(row.clone());
                        }
                    }
                } else if mask.len() == 1 && !data.is_empty() && mask[0].len() == data[0].len() {
                    for row in &data {
                        let mut filtered = Vec::new();
                        for (c, val) in row.iter().enumerate() {
                            let keep = mask[0]
                                .get(c)
                                .and_then(|v| v.as_bool().ok())
                                .unwrap_or(false);
                            if keep {
                                filtered.push(val.clone());
                            }
                        }
                        if !filtered.is_empty() {
                            out_rows.push(filtered);
                        }
                    }
                } else {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                if out_rows.is_empty() {
                    if args.len() >= 3 {
                        self.eval_ast(sheet_idx, origin, &args[2])
                    } else {
                        FormulaValue::Error("#CALC!".to_string())
                    }
                } else {
                    FormulaValue::Array(out_rows)
                }
            }
            "SORT" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mut mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let sort_idx =
                    if args.len() >= 2 && !matches!(args[1], Expr::Literal(FormulaValue::Empty)) {
                        match self.eval_num_arg(sheet_idx, origin, args, 1) {
                            Ok(n) if n >= 1.0 => (n.floor() as usize) - 1,
                            _ => return Some(FormulaValue::Error("#VALUE!".to_string())),
                        }
                    } else {
                        0
                    };
                let desc = self
                    .eval_opt_num_arg(sheet_idx, origin, args, 2, 1.0)
                    .unwrap_or(1.0)
                    < 0.0;
                let by_col = if args.len() >= 4 {
                    self.eval_ast(sheet_idx, origin, &args[3])
                        .scalar()
                        .as_bool()
                        .unwrap_or(false)
                } else {
                    false
                };

                if !by_col {
                    mat.sort_by(|a, b| {
                        let va = a.get(sort_idx).unwrap_or(&FormulaValue::Empty);
                        let vb = b.get(sort_idx).unwrap_or(&FormulaValue::Empty);
                        let ord = compare_values(va, vb);
                        if desc { ord.reverse() } else { ord }
                    });
                } else if !mat.is_empty() {
                    let ncols = mat[0].len();
                    let mut perm: Vec<usize> = (0..ncols).collect();
                    perm.sort_by(|&ca, &cb| {
                        let va = mat
                            .get(sort_idx)
                            .and_then(|r| r.get(ca))
                            .unwrap_or(&FormulaValue::Empty);
                        let vb = mat
                            .get(sort_idx)
                            .and_then(|r| r.get(cb))
                            .unwrap_or(&FormulaValue::Empty);
                        let ord = compare_values(va, vb);
                        if desc { ord.reverse() } else { ord }
                    });
                    for row in &mut mat {
                        let copy = row.clone();
                        for (new_c, &old_c) in perm.iter().enumerate() {
                            if let Some(v) = copy.get(old_c) {
                                row[new_c] = v.clone();
                            }
                        }
                    }
                }
                FormulaValue::Array(mat)
            }
            "SORTBY" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if mat.is_empty() {
                    return Some(FormulaValue::Array(mat));
                }
                let mut keys: Vec<(Vec<FormulaValue>, bool)> = Vec::new();
                let mut i = 1usize;
                while i < args.len() {
                    let key_mat = match self.eval_array_expr(sheet_idx, origin, &args[i]) {
                        Ok(m) => m,
                        Err(e) => return Some(FormulaValue::Error(e)),
                    };
                    let desc = if i + 1 < args.len()
                        && !matches!(args[i + 1], Expr::Literal(FormulaValue::Empty))
                    {
                        self.eval_opt_num_arg(sheet_idx, origin, args, i + 1, 1.0)
                            .unwrap_or(1.0)
                            < 0.0
                    } else {
                        false
                    };
                    keys.push((flatten_vector(&key_mat), desc));
                    i += 2;
                }
                let horizontal =
                    mat.len() == 1 && mat[0].len() > 1 && keys[0].0.len() == mat[0].len();
                if horizontal {
                    let ncols = mat[0].len();
                    let mut perm: Vec<usize> = (0..ncols).collect();
                    perm.sort_by(|&a, &b| {
                        for (kv, desc) in &keys {
                            let va = kv.get(a).unwrap_or(&FormulaValue::Empty);
                            let vb = kv.get(b).unwrap_or(&FormulaValue::Empty);
                            let ord = compare_values(va, vb);
                            if ord != std::cmp::Ordering::Equal {
                                return if *desc { ord.reverse() } else { ord };
                            }
                        }
                        std::cmp::Ordering::Equal
                    });
                    let row = perm.into_iter().map(|c| mat[0][c].clone()).collect();
                    FormulaValue::Array(vec![row])
                } else {
                    let nrows = mat.len();
                    if keys.iter().any(|(kv, _)| kv.len() != nrows) {
                        return Some(FormulaValue::Error("#VALUE!".to_string()));
                    }
                    let mut perm: Vec<usize> = (0..nrows).collect();
                    perm.sort_by(|&a, &b| {
                        for (kv, desc) in &keys {
                            let va = kv.get(a).unwrap_or(&FormulaValue::Empty);
                            let vb = kv.get(b).unwrap_or(&FormulaValue::Empty);
                            let ord = compare_values(va, vb);
                            if ord != std::cmp::Ordering::Equal {
                                return if *desc { ord.reverse() } else { ord };
                            }
                        }
                        std::cmp::Ordering::Equal
                    });
                    let out = perm.into_iter().map(|r| mat[r].clone()).collect();
                    FormulaValue::Array(out)
                }
            }
            "UNIQUE" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let by_col =
                    if args.len() >= 2 && !matches!(args[1], Expr::Literal(FormulaValue::Empty)) {
                        self.eval_ast(sheet_idx, origin, &args[1])
                            .scalar()
                            .as_bool()
                            .unwrap_or(false)
                    } else {
                        false
                    };
                let exactly_once = if args.len() >= 3 {
                    self.eval_ast(sheet_idx, origin, &args[2])
                        .scalar()
                        .as_bool()
                        .unwrap_or(false)
                } else {
                    false
                };

                if !by_col {
                    let mut counts: Vec<(Vec<FormulaValue>, usize)> = Vec::new();
                    for row in mat {
                        if let Some(entry) = counts.iter_mut().find(|(r, _)| rows_equal_ci(r, &row))
                        {
                            entry.1 += 1;
                        } else {
                            counts.push((row, 1));
                        }
                    }
                    let out: Vec<Vec<FormulaValue>> = counts
                        .into_iter()
                        .filter(|(_, c)| !exactly_once || *c == 1)
                        .map(|(r, _)| r)
                        .collect();
                    FormulaValue::Array(out)
                } else if !mat.is_empty() {
                    let ncols = mat[0].len();
                    let mut cols: Vec<(Vec<FormulaValue>, usize)> = Vec::new();
                    for c in 0..ncols {
                        let col_vec: Vec<FormulaValue> = mat
                            .iter()
                            .map(|r| r.get(c).cloned().unwrap_or(FormulaValue::Empty))
                            .collect();
                        if let Some(entry) =
                            cols.iter_mut().find(|(cv, _)| rows_equal_ci(cv, &col_vec))
                        {
                            entry.1 += 1;
                        } else {
                            cols.push((col_vec, 1));
                        }
                    }
                    let kept: Vec<Vec<FormulaValue>> = cols
                        .into_iter()
                        .filter(|(_, c)| !exactly_once || *c == 1)
                        .map(|(cv, _)| cv)
                        .collect();
                    let nrows = mat.len();
                    let mut out = vec![Vec::with_capacity(kept.len()); nrows];
                    for col in kept {
                        for (r, val) in col.into_iter().enumerate() {
                            out[r].push(val);
                        }
                    }
                    FormulaValue::Array(out)
                } else {
                    FormulaValue::Array(Vec::new())
                }
            }
            "SEQUENCE" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let rows = match self.eval_num_arg(sheet_idx, origin, args, 0) {
                    Ok(v) if v >= 1.0 => v.trunc() as usize,
                    Ok(_) => return Some(FormulaValue::Error("#CALC!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let cols = match self.eval_opt_num_arg(sheet_idx, origin, args, 1, 1.0) {
                    Ok(v) if v >= 1.0 => v.trunc() as usize,
                    Ok(_) => return Some(FormulaValue::Error("#CALC!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let start = match self.eval_opt_num_arg(sheet_idx, origin, args, 2, 1.0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let step = match self.eval_opt_num_arg(sheet_idx, origin, args, 3, 1.0) {
                    Ok(v) => v,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if rows.saturating_mul(cols) > 100_000 {
                    return Some(FormulaValue::Error("#NUM!".to_string()));
                }
                let mut grid = Vec::with_capacity(rows);
                let mut cur = start;
                for _ in 0..rows {
                    let mut row = Vec::with_capacity(cols);
                    for _ in 0..cols {
                        row.push(FormulaValue::Number(cur));
                        cur += step;
                    }
                    grid.push(row);
                }
                FormulaValue::Array(grid)
            }
            "VSTACK" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mut mats: Vec<Vec<Vec<FormulaValue>>> = Vec::with_capacity(args.len());
                let mut max_cols = 0usize;
                for arg in args {
                    let m = match self.eval_ast(sheet_idx, origin, arg) {
                        FormulaValue::Array(rows) => rows,
                        other => vec![vec![other]],
                    };
                    for r in &m {
                        max_cols = max_cols.max(r.len());
                    }
                    mats.push(m);
                }
                let mut out = Vec::new();
                for m in mats {
                    for mut row in m {
                        while row.len() < max_cols {
                            row.push(FormulaValue::Error("#N/A".to_string()));
                        }
                        out.push(row);
                    }
                }
                FormulaValue::Array(out)
            }
            "HSTACK" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mut mats: Vec<(Vec<Vec<FormulaValue>>, usize)> = Vec::with_capacity(args.len());
                let mut max_rows = 0usize;
                for arg in args {
                    let m = match self.eval_ast(sheet_idx, origin, arg) {
                        FormulaValue::Array(rows) => rows,
                        other => vec![vec![other]],
                    };
                    max_rows = max_rows.max(m.len());
                    let cols = m.iter().map(Vec::len).max().unwrap_or(0);
                    mats.push((m, cols));
                }
                let total_cols: usize = mats.iter().map(|(_, c)| *c).sum();
                let mut out = Vec::with_capacity(max_rows);
                for r in 0..max_rows {
                    let mut row = Vec::with_capacity(total_cols);
                    for (m, cols) in &mats {
                        if let Some(src_row) = m.get(r) {
                            row.extend(src_row.iter().cloned());
                            for _ in src_row.len()..*cols {
                                row.push(FormulaValue::Error("#N/A".to_string()));
                            }
                        } else {
                            for _ in 0..*cols {
                                row.push(FormulaValue::Error("#N/A".to_string()));
                            }
                        }
                    }
                    out.push(row);
                }
                FormulaValue::Array(out)
            }
            "TOCOL" | "TOROW" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let ignore = match self.eval_opt_num_arg(sheet_idx, origin, args, 1, 0.0) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if !(0..=3).contains(&ignore) {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let scan_by_col =
                    if args.len() >= 3 && !matches!(args[2], Expr::Literal(FormulaValue::Empty)) {
                        match self
                            .eval_ast(sheet_idx, origin, &args[2])
                            .scalar()
                            .as_bool()
                        {
                            Ok(b) => b,
                            Err(e) => return Some(FormulaValue::Error(e)),
                        }
                    } else {
                        false
                    };
                let ncols = mat.iter().map(Vec::len).max().unwrap_or(0);
                let keep = |v: &FormulaValue| -> bool {
                    let is_blank = matches!(v, FormulaValue::Empty);
                    let is_err = v.is_error();
                    match ignore {
                        1 => !is_blank,
                        2 => !is_err,
                        3 => !is_blank && !is_err,
                        _ => true,
                    }
                };
                let mut items = Vec::new();
                if !scan_by_col {
                    for row in &mat {
                        for cell in row {
                            if keep(cell) {
                                items.push(cell.clone());
                            }
                        }
                    }
                } else {
                    for c in 0..ncols {
                        for row in &mat {
                            let cell = row.get(c).unwrap_or(&FormulaValue::Empty);
                            if keep(cell) {
                                items.push(cell.clone());
                            }
                        }
                    }
                }
                if items.is_empty() {
                    FormulaValue::Error("#CALC!".to_string())
                } else if name == "TOCOL" {
                    FormulaValue::Array(items.into_iter().map(|v| vec![v]).collect())
                } else {
                    FormulaValue::Array(vec![items])
                }
            }
            "TAKE" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let nrows = mat.len();
                let ncols = mat.iter().map(Vec::len).max().unwrap_or(0);
                if nrows == 0 || ncols == 0 {
                    return Some(FormulaValue::Error("#CALC!".to_string()));
                }
                let (r_start, r_end) =
                    if args.len() >= 2 && !matches!(args[1], Expr::Literal(FormulaValue::Empty)) {
                        let r = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                            Ok(v) => v.trunc() as isize,
                            Err(e) => return Some(FormulaValue::Error(e)),
                        };
                        if r == 0 {
                            return Some(FormulaValue::Error("#VALUE!".to_string()));
                        } else if r > 0 {
                            (0, (r as usize).min(nrows))
                        } else {
                            (nrows.saturating_sub(r.unsigned_abs()), nrows)
                        }
                    } else {
                        (0, nrows)
                    };
                let (c_start, c_end) =
                    if args.len() >= 3 && !matches!(args[2], Expr::Literal(FormulaValue::Empty)) {
                        let c = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                            Ok(v) => v.trunc() as isize,
                            Err(e) => return Some(FormulaValue::Error(e)),
                        };
                        if c == 0 {
                            return Some(FormulaValue::Error("#VALUE!".to_string()));
                        } else if c > 0 {
                            (0, (c as usize).min(ncols))
                        } else {
                            (ncols.saturating_sub(c.unsigned_abs()), ncols)
                        }
                    } else {
                        (0, ncols)
                    };
                let out: Vec<Vec<FormulaValue>> = mat[r_start..r_end]
                    .iter()
                    .map(|row| {
                        (c_start..c_end)
                            .map(|c| row.get(c).cloned().unwrap_or(FormulaValue::Empty))
                            .collect()
                    })
                    .collect();
                FormulaValue::Array(out)
            }
            "DROP" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let nrows = mat.len();
                let ncols = mat.iter().map(Vec::len).max().unwrap_or(0);
                let (r_start, r_end) =
                    if args.len() >= 2 && !matches!(args[1], Expr::Literal(FormulaValue::Empty)) {
                        let r = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                            Ok(v) => v.trunc() as isize,
                            Err(e) => return Some(FormulaValue::Error(e)),
                        };
                        if r > 0 {
                            ((r as usize).min(nrows), nrows)
                        } else if r < 0 {
                            (0, nrows.saturating_sub(r.unsigned_abs()))
                        } else {
                            (0, nrows)
                        }
                    } else {
                        (0, nrows)
                    };
                let (c_start, c_end) =
                    if args.len() >= 3 && !matches!(args[2], Expr::Literal(FormulaValue::Empty)) {
                        let c = match self.eval_num_arg(sheet_idx, origin, args, 2) {
                            Ok(v) => v.trunc() as isize,
                            Err(e) => return Some(FormulaValue::Error(e)),
                        };
                        if c > 0 {
                            ((c as usize).min(ncols), ncols)
                        } else if c < 0 {
                            (0, ncols.saturating_sub(c.unsigned_abs()))
                        } else {
                            (0, ncols)
                        }
                    } else {
                        (0, ncols)
                    };
                if r_start >= r_end || c_start >= c_end {
                    return Some(FormulaValue::Error("#CALC!".to_string()));
                }
                let out: Vec<Vec<FormulaValue>> = mat[r_start..r_end]
                    .iter()
                    .map(|row| {
                        (c_start..c_end)
                            .map(|c| row.get(c).cloned().unwrap_or(FormulaValue::Empty))
                            .collect()
                    })
                    .collect();
                FormulaValue::Array(out)
            }
            "CHOOSEROWS" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let nrows = mat.len();
                let mut indices = Vec::new();
                for arg in &args[1..] {
                    let vals = match self.eval_ast(sheet_idx, origin, arg) {
                        FormulaValue::Array(rows) => rows.into_iter().flatten().collect(),
                        other => vec![other],
                    };
                    for v in vals {
                        let k = match v.as_number() {
                            Ok(n) => n.trunc() as isize,
                            Err(e) => return Some(FormulaValue::Error(e)),
                        };
                        if k == 0 || k.unsigned_abs() > nrows {
                            return Some(FormulaValue::Error("#VALUE!".to_string()));
                        }
                        let idx = if k > 0 {
                            (k - 1) as usize
                        } else {
                            nrows - k.unsigned_abs()
                        };
                        indices.push(idx);
                    }
                }
                let out = indices.into_iter().map(|i| mat[i].clone()).collect();
                FormulaValue::Array(out)
            }
            "CHOOSECOLS" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let ncols = mat.iter().map(Vec::len).max().unwrap_or(0);
                let mut indices = Vec::new();
                for arg in &args[1..] {
                    let vals = match self.eval_ast(sheet_idx, origin, arg) {
                        FormulaValue::Array(rows) => rows.into_iter().flatten().collect(),
                        other => vec![other],
                    };
                    for v in vals {
                        let k = match v.as_number() {
                            Ok(n) => n.trunc() as isize,
                            Err(e) => return Some(FormulaValue::Error(e)),
                        };
                        if k == 0 || k.unsigned_abs() > ncols {
                            return Some(FormulaValue::Error("#VALUE!".to_string()));
                        }
                        let idx = if k > 0 {
                            (k - 1) as usize
                        } else {
                            ncols - k.unsigned_abs()
                        };
                        indices.push(idx);
                    }
                }
                let out: Vec<Vec<FormulaValue>> = mat
                    .iter()
                    .map(|row| {
                        indices
                            .iter()
                            .map(|&c| row.get(c).cloned().unwrap_or(FormulaValue::Empty))
                            .collect()
                    })
                    .collect();
                FormulaValue::Array(out)
            }
            "WRAPROWS" | "WRAPCOLS" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let is_1d = mat.len() <= 1 || mat.iter().all(|r| r.len() <= 1);
                if !is_1d {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let vec: Vec<FormulaValue> = mat.into_iter().flatten().collect();
                let wrap_count = match self.eval_num_arg(sheet_idx, origin, args, 1) {
                    Ok(v) if v >= 1.0 => v.trunc() as usize,
                    Ok(_) => return Some(FormulaValue::Error("#NUM!".to_string())),
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let pad_with =
                    if args.len() >= 3 && !matches!(args[2], Expr::Literal(FormulaValue::Empty)) {
                        self.eval_ast(sheet_idx, origin, &args[2]).scalar()
                    } else {
                        FormulaValue::Error("#N/A".to_string())
                    };
                if vec.is_empty() {
                    return Some(FormulaValue::Error("#CALC!".to_string()));
                }
                if name == "WRAPROWS" {
                    let nrows = vec.len().div_ceil(wrap_count);
                    let mut grid = Vec::with_capacity(nrows);
                    for r in 0..nrows {
                        let mut row = Vec::with_capacity(wrap_count);
                        for c in 0..wrap_count {
                            let idx = r * wrap_count + c;
                            row.push(vec.get(idx).cloned().unwrap_or_else(|| pad_with.clone()));
                        }
                        grid.push(row);
                    }
                    FormulaValue::Array(grid)
                } else {
                    let ncols = vec.len().div_ceil(wrap_count);
                    let mut grid = Vec::with_capacity(wrap_count);
                    for r in 0..wrap_count {
                        let mut row = Vec::with_capacity(ncols);
                        for c in 0..ncols {
                            let idx = c * wrap_count + r;
                            row.push(vec.get(idx).cloned().unwrap_or_else(|| pad_with.clone()));
                        }
                        grid.push(row);
                    }
                    FormulaValue::Array(grid)
                }
            }
            "EXPAND" => {
                if args.len() < 2 {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let src_r = mat.len();
                let src_c = mat.iter().map(Vec::len).max().unwrap_or(0);
                let target_r = if matches!(args[1], Expr::Literal(FormulaValue::Empty)) {
                    src_r
                } else {
                    match self.eval_num_arg(sheet_idx, origin, args, 1) {
                        Ok(v) if v >= (src_r as f64) && v >= 1.0 => v.trunc() as usize,
                        Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                        Err(e) => return Some(FormulaValue::Error(e)),
                    }
                };
                let target_c =
                    if args.len() >= 3 && !matches!(args[2], Expr::Literal(FormulaValue::Empty)) {
                        match self.eval_num_arg(sheet_idx, origin, args, 2) {
                            Ok(v) if v >= (src_c as f64) && v >= 1.0 => v.trunc() as usize,
                            Ok(_) => return Some(FormulaValue::Error("#VALUE!".to_string())),
                            Err(e) => return Some(FormulaValue::Error(e)),
                        }
                    } else {
                        src_c
                    };
                if target_r.saturating_mul(target_c) > 100_000 {
                    return Some(FormulaValue::Error("#NUM!".to_string()));
                }
                let pad_with =
                    if args.len() >= 4 && !matches!(args[3], Expr::Literal(FormulaValue::Empty)) {
                        self.eval_ast(sheet_idx, origin, &args[3]).scalar()
                    } else {
                        FormulaValue::Error("#N/A".to_string())
                    };
                let mut grid = Vec::with_capacity(target_r);
                for r in 0..target_r {
                    let src_row = mat.get(r);
                    let mut row = Vec::with_capacity(target_c);
                    for c in 0..target_c {
                        let cell = src_row
                            .and_then(|mr| mr.get(c))
                            .cloned()
                            .unwrap_or_else(|| pad_with.clone());
                        row.push(cell);
                    }
                    grid.push(row);
                }
                FormulaValue::Array(grid)
            }
            "TRIMRANGE" => {
                if args.is_empty() {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let mat = match self.eval_as_matrix(sheet_idx, origin, &args[0]) {
                    Ok(m) => m,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let trim_rows = match self.eval_opt_num_arg(sheet_idx, origin, args, 1, 3.0) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                let trim_cols = match self.eval_opt_num_arg(sheet_idx, origin, args, 2, 3.0) {
                    Ok(v) => v.trunc() as i32,
                    Err(e) => return Some(FormulaValue::Error(e)),
                };
                if !(0..=3).contains(&trim_rows) || !(0..=3).contains(&trim_cols) {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let nrows = mat.len();
                let ncols = mat.iter().map(Vec::len).max().unwrap_or(0);
                if nrows == 0 || ncols == 0 {
                    return Some(FormulaValue::Array(vec![vec![FormulaValue::Empty]]));
                }
                let row_blank = |r: usize| mat[r].iter().all(|v| matches!(v, FormulaValue::Empty));
                let mut r_start = 0usize;
                let mut r_end = nrows;
                if trim_rows == 1 || trim_rows == 3 {
                    while r_start < r_end && row_blank(r_start) {
                        r_start += 1;
                    }
                }
                if trim_rows == 2 || trim_rows == 3 {
                    while r_end > r_start && row_blank(r_end - 1) {
                        r_end -= 1;
                    }
                }
                if r_start >= r_end {
                    return Some(FormulaValue::Array(vec![vec![FormulaValue::Empty]]));
                }
                let col_blank = |c: usize| {
                    (r_start..r_end)
                        .all(|r| matches!(mat[r].get(c), None | Some(FormulaValue::Empty)))
                };
                let mut c_start = 0usize;
                let mut c_end = ncols;
                if trim_cols == 1 || trim_cols == 3 {
                    while c_start < c_end && col_blank(c_start) {
                        c_start += 1;
                    }
                }
                if trim_cols == 2 || trim_cols == 3 {
                    while c_end > c_start && col_blank(c_end - 1) {
                        c_end -= 1;
                    }
                }
                if c_start >= c_end {
                    return Some(FormulaValue::Array(vec![vec![FormulaValue::Empty]]));
                }
                let out: Vec<Vec<FormulaValue>> = (r_start..r_end)
                    .map(|r| {
                        (c_start..c_end)
                            .map(|c| mat[r].get(c).cloned().unwrap_or(FormulaValue::Empty))
                            .collect()
                    })
                    .collect();
                FormulaValue::Array(out)
            }
            "LET" => {
                // LET(name1, value1, [name2, value2, ...], calculation)
                if args.len() < 3 || args.len().is_multiple_of(2) {
                    return Some(FormulaValue::Error("#VALUE!".to_string()));
                }
                let saved_len = self.let_bindings.len();
                let pairs = (args.len() - 1) / 2;
                for i in 0..pairs {
                    let var_name = match &args[i * 2] {
                        Expr::Name(s) => s.clone(),
                        _ => {
                            self.let_bindings.truncate(saved_len);
                            return Some(FormulaValue::Error("#NAME?".to_string()));
                        }
                    };
                    let val = self.eval_ast(sheet_idx, origin, &args[i * 2 + 1]);
                    self.let_bindings.push((var_name, val));
                }
                let result = self.eval_ast(sheet_idx, origin, &args[args.len() - 1]);
                self.let_bindings.truncate(saved_len);
                result
            }
            _ => return None,
        };
        Some(res)
    }

    // ========================================================================
    // Internal Collection Helpers on EvalContext
    // ========================================================================

    fn eval_criteria_pairs(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        pair_args: &[Expr],
    ) -> Result<Vec<CriteriaPair>, String> {
        let mut pairs = Vec::with_capacity(pair_args.len() / 2);
        for chunk in pair_args.chunks(2) {
            let mat = self.eval_as_matrix(sheet_idx, origin, &chunk[0])?;
            let cv = self.eval_ast(sheet_idx, origin, &chunk[1]).scalar();
            pairs.push((mat, Criteria::parse(&cv)));
        }
        Ok(pairs)
    }

    fn collect_filtered_values(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        ref_args: &[Expr],
        skip_hidden: bool,
        skip_nested: bool,
        skip_errors: bool,
    ) -> Result<Vec<FormulaValue>, String> {
        let mut out = Vec::new();
        for arg in ref_args {
            if let Ok((si, range)) = self.resolve_expr_range(sheet_idx, origin, arg) {
                for r in range.start.row..=range.end.row {
                    if skip_hidden
                        && self
                            .wb
                            .sheets
                            .get(si)
                            .and_then(|ws| ws.row_meta.get(&r))
                            .is_some_and(|m| m.hidden)
                    {
                        continue;
                    }
                    for c in range.start.col..=range.end.col {
                        if skip_nested
                            && let Some(rec) =
                                self.wb.sheets.get(si).and_then(|ws| ws.cells.get(r, c))
                            && let Some(ref f) = rec.formula
                        {
                            let up = f.expr.to_ascii_uppercase();
                            if up.contains("SUBTOTAL(") || up.contains("AGGREGATE(") {
                                continue;
                            }
                        }
                        let v = self.eval_cell(si, CellCoord::new(r, c)).scalar();
                        if v.is_error() {
                            if skip_errors {
                                continue;
                            }
                            if let FormulaValue::Error(e) = v {
                                return Err(e);
                            }
                        }
                        out.push(v);
                    }
                }
            } else {
                let v = self.eval_ast(sheet_idx, origin, arg);
                match v {
                    FormulaValue::Array(rows) => {
                        for row in rows {
                            for cell in row {
                                if cell.is_error() {
                                    if skip_errors {
                                        continue;
                                    }
                                    if let FormulaValue::Error(e) = cell {
                                        return Err(e);
                                    }
                                }
                                out.push(cell);
                            }
                        }
                    }
                    FormulaValue::Error(e) => {
                        if !skip_errors {
                            return Err(e);
                        }
                    }
                    other => out.push(other),
                }
            }
        }
        Ok(out)
    }

    fn collect_number_pairs(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        a: &Expr,
        b: &Expr,
    ) -> Result<(Vec<f64>, Vec<f64>), String> {
        let ma = self.eval_as_matrix(sheet_idx, origin, a)?;
        let mb = self.eval_as_matrix(sheet_idx, origin, b)?;
        let fa: Vec<FormulaValue> = ma.into_iter().flatten().collect();
        let fb: Vec<FormulaValue> = mb.into_iter().flatten().collect();
        if fa.len() != fb.len() {
            return Err("#N/A".to_string());
        }
        let mut xs = Vec::new();
        let mut ys = Vec::new();
        for (va, vb) in fa.into_iter().zip(fb) {
            if let FormulaValue::Error(e) = va {
                return Err(e);
            }
            if let FormulaValue::Error(e) = vb {
                return Err(e);
            }
            if let (FormulaValue::Number(x), FormulaValue::Number(y)) = (va, vb) {
                xs.push(x);
                ys.push(y);
            }
        }
        Ok((xs, ys))
    }

    fn eval_date_arg(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        args: &[Expr],
        idx: usize,
    ) -> Result<f64, String> {
        let Some(expr) = args.get(idx) else {
            return Err("#VALUE!".to_string());
        };
        let v = self.eval_ast(sheet_idx, origin, expr).scalar();
        match v {
            FormulaValue::Number(n) => Ok(n),
            FormulaValue::Empty => Ok(0.0),
            FormulaValue::Error(e) => Err(e),
            FormulaValue::Text(s) => {
                if let Ok(n) = s.trim().parse::<f64>() {
                    Ok(n)
                } else if let Some(d) = parse_date_string(&s, self.wb.date1904) {
                    Ok(d)
                } else {
                    Err("#VALUE!".to_string())
                }
            }
            _ => Err("#VALUE!".to_string()),
        }
    }

    fn collect_holiday_set(
        &mut self,
        sheet_idx: usize,
        origin: CellCoord,
        arg: Option<&Expr>,
    ) -> Result<HashSet<i64>, String> {
        let mut set = HashSet::new();
        let Some(expr) = arg else {
            return Ok(set);
        };
        if matches!(expr, Expr::Literal(FormulaValue::Empty)) {
            return Ok(set);
        }
        let mat = self.eval_as_matrix(sheet_idx, origin, expr)?;
        for row in mat {
            for cell in row {
                match cell {
                    FormulaValue::Empty => {}
                    FormulaValue::Error(e) => return Err(e),
                    FormulaValue::Number(n) => {
                        set.insert(n.floor() as i64);
                    }
                    FormulaValue::Text(s) => {
                        if let Some(d) = parse_date_string(&s, self.wb.date1904) {
                            set.insert(d.floor() as i64);
                        }
                    }
                    _ => return Err("#VALUE!".to_string()),
                }
            }
        }
        Ok(set)
    }
}

// ============================================================================
// Pure Helper Functions
// ============================================================================

fn flatten_vector(mat: &[Vec<FormulaValue>]) -> Vec<FormulaValue> {
    if mat.len() == 1 {
        mat[0].clone()
    } else {
        mat.iter()
            .map(|r| r.first().cloned().unwrap_or(FormulaValue::Empty))
            .collect()
    }
}

fn format_value_to_text(val: &FormulaValue, strict: bool) -> String {
    match val {
        FormulaValue::Empty => String::new(),
        FormulaValue::Number(n) => crate::numfmt::format_general(*n),
        FormulaValue::Bool(b) => {
            if *b {
                "TRUE".to_string()
            } else {
                "FALSE".to_string()
            }
        }
        FormulaValue::Error(e) => e.clone(),
        FormulaValue::Text(s) => {
            if strict {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.clone()
            }
        }
        FormulaValue::Array(rows) => rows
            .first()
            .and_then(|r| r.first())
            .map(|c| format_value_to_text(c, strict))
            .unwrap_or_default(),
    }
}

fn xnpv_eval(rate: f64, values: &[f64], dates: &[f64]) -> Result<f64, String> {
    if rate <= -1.0 || values.is_empty() || values.len() != dates.len() {
        return Err("#NUM!".to_string());
    }
    let d0 = dates[0].trunc();
    let mut sum = 0.0;
    for (&v, &d) in values.iter().zip(dates.iter()) {
        let dt = d.trunc() - d0;
        if dt < 0.0 {
            return Err("#NUM!".to_string());
        }
        let exp = dt / 365.0;
        let denom = (1.0 + rate).powf(exp);
        if !denom.is_finite() || denom == 0.0 {
            return Err("#NUM!".to_string());
        }
        sum += v / denom;
    }
    if sum.is_finite() {
        Ok(sum)
    } else {
        Err("#NUM!".to_string())
    }
}

fn xirr_solve(values: &[f64], dates: &[f64], guess: f64) -> Result<f64, String> {
    if values.len() < 2 || values.len() != dates.len() || guess <= -1.0 {
        return Err("#NUM!".to_string());
    }
    let has_pos = values.iter().any(|&v| v > 0.0);
    let has_neg = values.iter().any(|&v| v < 0.0);
    if !has_pos || !has_neg {
        return Err("#NUM!".to_string());
    }
    let d0 = dates[0].trunc();
    let mut years = Vec::with_capacity(dates.len());
    for &d in dates {
        let dt = d.trunc() - d0;
        if dt < 0.0 {
            return Err("#NUM!".to_string());
        }
        years.push(dt / 365.0);
    }

    let eval_f_df = |r: f64| -> Option<(f64, f64)> {
        let base = 1.0 + r;
        if base <= 0.0 {
            return None;
        }
        let mut f = 0.0;
        let mut df = 0.0;
        for (&v, &t) in values.iter().zip(years.iter()) {
            let pow = base.powf(t);
            if !pow.is_finite() || pow == 0.0 {
                return None;
            }
            f += v / pow;
            if t != 0.0 {
                df -= t * v / (pow * base);
            }
        }
        if f.is_finite() && df.is_finite() {
            Some((f, df))
        } else {
            None
        }
    };

    // 1) Newton-Raphson starting from `guess`
    let mut r = guess;
    for _ in 0..100 {
        let Some((f, df)) = eval_f_df(r) else {
            break;
        };
        if f.abs() < 1e-10 {
            return Ok(r);
        }
        if df.abs() < 1e-14 {
            break;
        }
        let next = r - f / df;
        if !next.is_finite() || next <= -1.0 {
            break;
        }
        if (next - r).abs() < 1e-10 {
            if let Some((fnx, _)) = eval_f_df(next)
                && fnx.abs() < 1e-6
            {
                return Ok(next);
            }
            break;
        }
        r = next;
    }

    // 2) Robust bracketed bisection fallback across practical annualised IRR range
    const BRACKETS: &[f64] = &[
        -0.9999, -0.99, -0.9, -0.7, -0.5, -0.25, -0.1, 0.0, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0,
        10.0, 50.0, 100.0,
    ];
    for w in BRACKETS.windows(2) {
        let mut lo = w[0];
        let mut hi = w[1];
        let (Some((mut flo, _)), Some((fhi, _))) = (eval_f_df(lo), eval_f_df(hi)) else {
            continue;
        };
        if flo.abs() < 1e-10 {
            return Ok(lo);
        }
        if fhi.abs() < 1e-10 {
            return Ok(hi);
        }
        if flo.signum() != fhi.signum() {
            for _ in 0..120 {
                let mid = 0.5 * (lo + hi);
                let Some((fmid, _)) = eval_f_df(mid) else {
                    break;
                };
                if fmid.abs() < 1e-10 || (hi - lo).abs() < 1e-11 {
                    return Ok(mid);
                }
                if flo.signum() == fmid.signum() {
                    lo = mid;
                    flo = fmid;
                } else {
                    hi = mid;
                }
            }
            return Ok(0.5 * (lo + hi));
        }
    }

    Err("#NUM!".to_string())
}

fn same_lookup_type(a: &FormulaValue, b: &FormulaValue) -> bool {
    matches!(
        (a, b),
        (FormulaValue::Number(_), FormulaValue::Number(_))
            | (FormulaValue::Text(_), FormulaValue::Text(_))
            | (FormulaValue::Bool(_), FormulaValue::Bool(_))
            | (FormulaValue::Empty, FormulaValue::Empty)
    )
}

fn exact_lookup_match(cell: &FormulaValue, needle: &FormulaValue) -> bool {
    match (cell, needle) {
        (FormulaValue::Text(s), FormulaValue::Text(pat)) => {
            if pat.contains('*') || pat.contains('?') || pat.contains('~') {
                wildcard_match(pat, s)
            } else {
                s.eq_ignore_ascii_case(pat)
            }
        }
        _ => values_equal_ci(cell, needle),
    }
}

fn xmatch_find(
    flat: &[FormulaValue],
    needle: &FormulaValue,
    match_mode: i32,
    search_mode: i32,
) -> Option<usize> {
    let indices: Vec<usize> = if search_mode == -1 || search_mode == -2 {
        (0..flat.len()).rev().collect()
    } else {
        (0..flat.len()).collect()
    };
    match match_mode {
        0 => {
            for idx in indices {
                if values_equal_ci(&flat[idx], needle) {
                    return Some(idx);
                }
            }
            None
        }
        2 => {
            let pat = needle.as_text().unwrap_or_default();
            for idx in indices {
                if let Ok(t) = flat[idx].as_text()
                    && wildcard_match(&pat, &t)
                {
                    return Some(idx);
                }
            }
            None
        }
        -1 => {
            let mut best: Option<(usize, &FormulaValue)> = None;
            for idx in indices {
                let cand = &flat[idx];
                let ord = compare_values(cand, needle);
                if ord == std::cmp::Ordering::Equal {
                    return Some(idx);
                }
                if ord == std::cmp::Ordering::Less
                    && best
                        .is_none_or(|(_, b)| compare_values(cand, b) == std::cmp::Ordering::Greater)
                {
                    best = Some((idx, cand));
                }
            }
            best.map(|(i, _)| i)
        }
        1 => {
            let mut best: Option<(usize, &FormulaValue)> = None;
            for idx in indices {
                let cand = &flat[idx];
                let ord = compare_values(cand, needle);
                if ord == std::cmp::Ordering::Equal {
                    return Some(idx);
                }
                if ord == std::cmp::Ordering::Greater
                    && best.is_none_or(|(_, b)| compare_values(cand, b) == std::cmp::Ordering::Less)
                {
                    best = Some((idx, cand));
                }
            }
            best.map(|(i, _)| i)
        }
        _ => None,
    }
}

fn parse_single_r1c1(s: &str, origin: CellCoord) -> Result<CellCoord, String> {
    let up = s.trim().to_ascii_uppercase();
    let Some(rest) = up.strip_prefix('R') else {
        return Err("#REF!".to_string());
    };
    let Some(c_pos) = rest.find('C') else {
        return Err("#REF!".to_string());
    };
    let r_part = &rest[..c_pos];
    let c_part = &rest[c_pos + 1..];

    let row = parse_r1c1_axis(r_part, i64::from(origin.row))?;
    let col = parse_r1c1_axis(c_part, i64::from(origin.col))?;
    if !(0..1_048_576).contains(&row) || !(0..16_384).contains(&col) {
        return Err("#REF!".to_string());
    }
    Ok(CellCoord::new(row as u32, col as u32))
}

fn parse_r1c1_axis(part: &str, base_0: i64) -> Result<i64, String> {
    if part.is_empty() {
        return Ok(base_0);
    }
    if let Some(inner) = part.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let delta = inner.parse::<i64>().map_err(|_| "#REF!".to_string())?;
        Ok(base_0 + delta)
    } else {
        let abs_1 = part.parse::<i64>().map_err(|_| "#REF!".to_string())?;
        if abs_1 < 1 {
            return Err("#REF!".to_string());
        }
        Ok(abs_1 - 1)
    }
}

type CriteriaPair = (Vec<Vec<FormulaValue>>, Criteria);

fn all_criteria_match(pairs: &[CriteriaPair], r: usize, c: usize) -> bool {
    pairs.iter().all(|(m, crit)| {
        let v = m
            .get(r)
            .and_then(|mr| mr.get(c))
            .unwrap_or(&FormulaValue::Empty);
        crit.matches(v)
    })
}

fn eval_aggregate_core(func_num: i32, vals: &[FormulaValue], k: Option<f64>) -> FormulaValue {
    let nums: Vec<f64> = vals
        .iter()
        .filter_map(|v| match v {
            FormulaValue::Number(n) => Some(*n),
            _ => None,
        })
        .collect();

    match func_num {
        1 => {
            if nums.is_empty() {
                FormulaValue::Error("#DIV/0!".to_string())
            } else {
                FormulaValue::Number(nums.iter().sum::<f64>() / (nums.len() as f64))
            }
        }
        2 => FormulaValue::Number(nums.len() as f64),
        3 => {
            let cnt = vals
                .iter()
                .filter(|v| !matches!(v, FormulaValue::Empty))
                .count();
            FormulaValue::Number(cnt as f64)
        }
        4 => FormulaValue::Number(nums.into_iter().reduce(f64::max).unwrap_or(0.0)),
        5 => FormulaValue::Number(nums.into_iter().reduce(f64::min).unwrap_or(0.0)),
        6 => FormulaValue::Number(if nums.is_empty() {
            0.0
        } else {
            nums.iter().product()
        }),
        7 => stat_variance(&nums, true)
            .map_or_else(FormulaValue::Error, |v| FormulaValue::Number(v.sqrt())),
        8 => stat_variance(&nums, false)
            .map_or_else(FormulaValue::Error, |v| FormulaValue::Number(v.sqrt())),
        9 => FormulaValue::Number(nums.iter().sum()),
        10 => stat_variance(&nums, true).map_or_else(FormulaValue::Error, FormulaValue::Number),
        11 => stat_variance(&nums, false).map_or_else(FormulaValue::Error, FormulaValue::Number),
        12 => stat_median(&nums),
        13 => stat_mode(&nums),
        14 => stat_large(&nums, k.unwrap_or(1.0)),
        15 => stat_small(&nums, k.unwrap_or(1.0)),
        16 => stat_percentile_inc(&nums, k.unwrap_or(0.0)),
        17 => {
            let q = k.unwrap_or(0.0).trunc() as i32;
            if !(0..=4).contains(&q) {
                FormulaValue::Error("#NUM!".to_string())
            } else {
                stat_percentile_inc(&nums, f64::from(q) / 4.0)
            }
        }
        18 => stat_percentile_exc(&nums, k.unwrap_or(0.0)),
        19 => {
            let q = k.unwrap_or(0.0).trunc() as i32;
            if !(1..=3).contains(&q) {
                FormulaValue::Error("#NUM!".to_string())
            } else {
                stat_percentile_exc(&nums, f64::from(q) / 4.0)
            }
        }
        _ => FormulaValue::Error("#VALUE!".to_string()),
    }
}

fn stat_variance(nums: &[f64], sample: bool) -> Result<f64, String> {
    let n = nums.len();
    if (sample && n < 2) || (!sample && n == 0) {
        return Err("#DIV/0!".to_string());
    }
    let mean = nums.iter().sum::<f64>() / (n as f64);
    let ss: f64 = nums.iter().map(|&x| (x - mean).powi(2)).sum();
    let denom = if sample { (n - 1) as f64 } else { n as f64 };
    Ok(ss / denom)
}

fn stat_median(nums: &[f64]) -> FormulaValue {
    if nums.is_empty() {
        return FormulaValue::Error("#NUM!".to_string());
    }
    let mut sorted = nums.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    if n.is_multiple_of(2) {
        FormulaValue::Number((sorted[n / 2 - 1] + sorted[n / 2]) / 2.0)
    } else {
        FormulaValue::Number(sorted[n / 2])
    }
}

fn stat_mode(nums: &[f64]) -> FormulaValue {
    if nums.is_empty() {
        return FormulaValue::Error("#N/A".to_string());
    }
    let mut best_val = 0.0;
    let mut best_cnt = 1usize;
    for (i, &x) in nums.iter().enumerate() {
        let cnt = nums
            .iter()
            .skip(i)
            .filter(|&&y| (x - y).abs() <= 1e-12)
            .count();
        if cnt > best_cnt {
            best_cnt = cnt;
            best_val = x;
        }
    }
    if best_cnt <= 1 {
        FormulaValue::Error("#N/A".to_string())
    } else {
        FormulaValue::Number(best_val)
    }
}

fn stat_large(nums: &[f64], k_f: f64) -> FormulaValue {
    let k = k_f.ceil() as isize;
    if k < 1 || (k as usize) > nums.len() {
        return FormulaValue::Error("#NUM!".to_string());
    }
    let mut sorted = nums.to_vec();
    sorted.sort_by(|a, b| b.total_cmp(a));
    FormulaValue::Number(sorted[(k as usize) - 1])
}

fn stat_small(nums: &[f64], k_f: f64) -> FormulaValue {
    let k = k_f.ceil() as isize;
    if k < 1 || (k as usize) > nums.len() {
        return FormulaValue::Error("#NUM!".to_string());
    }
    let mut sorted = nums.to_vec();
    sorted.sort_by(f64::total_cmp);
    FormulaValue::Number(sorted[(k as usize) - 1])
}

fn stat_percentile_inc(nums: &[f64], k: f64) -> FormulaValue {
    if nums.is_empty() || !(0.0..=1.0).contains(&k) {
        return FormulaValue::Error("#NUM!".to_string());
    }
    let mut sorted = nums.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    if n == 1 {
        return FormulaValue::Number(sorted[0]);
    }
    let pos = k * ((n - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - (lo as f64);
    FormulaValue::Number(sorted[lo] + frac * (sorted[hi] - sorted[lo]))
}

fn stat_percentile_exc(nums: &[f64], k: f64) -> FormulaValue {
    let n = nums.len();
    if n == 0 {
        return FormulaValue::Error("#NUM!".to_string());
    }
    let min_k = 1.0 / ((n + 1) as f64);
    let max_k = (n as f64) / ((n + 1) as f64);
    if k < min_k - 1e-12 || k > max_k + 1e-12 {
        return FormulaValue::Error("#NUM!".to_string());
    }
    let mut sorted = nums.to_vec();
    sorted.sort_by(f64::total_cmp);
    let pos = (k * ((n + 1) as f64) - 1.0).clamp(0.0, (n - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = pos.ceil().min((n - 1) as f64) as usize;
    let frac = pos - (lo as f64);
    FormulaValue::Number(sorted[lo] + frac * (sorted[hi] - sorted[lo]))
}

fn linear_regression(xs: &[f64], ys: &[f64]) -> Result<(f64, f64), String> {
    let n = xs.len();
    if n < 2 || n != ys.len() {
        return Err("#DIV/0!".to_string());
    }
    let mx = xs.iter().sum::<f64>() / (n as f64);
    let my = ys.iter().sum::<f64>() / (n as f64);
    let mut num = 0.0;
    let mut den = 0.0;
    for (&x, &y) in xs.iter().zip(ys.iter()) {
        let dx = x - mx;
        num += dx * (y - my);
        den += dx * dx;
    }
    if den.abs() <= 1e-15 {
        return Err("#DIV/0!".to_string());
    }
    let slope = num / den;
    let intercept = my - slope * mx;
    Ok((slope, intercept))
}

fn standard_normal_pdf(z: f64) -> f64 {
    (-0.5 * z * z).exp() / (2.0 * std::f64::consts::PI).sqrt()
}

fn standard_normal_cdf(z: f64) -> f64 {
    0.5 * (1.0 + erf_approx(z / std::f64::consts::SQRT_2))
}

/// Acklam's rational approximation of inverse standard normal CDF `Phi^-1(p)` (max error < 1.15e-9).
fn standard_normal_inv(p: f64) -> Result<f64, String> {
    if !(p > 0.0 && p < 1.0) || !p.is_finite() {
        return Err("#NUM!".to_string());
    }
    const A: [f64; 6] = [
        -3.969_683_028_665_376e1,
        2.209_460_984_245_205e2,
        -2.759_285_104_469_687e2,
        1.383_577_518_672_69e2,
        -3.066_479_806_614_716e1,
        2.506_628_277_459_239e0,
    ];
    const B: [f64; 5] = [
        -5.447_609_879_822_406e1,
        1.615_858_368_580_409e2,
        -1.556_989_798_598_866e2,
        6.680_131_188_771_972e1,
        -1.328_068_155_288_572e1,
    ];
    const C: [f64; 6] = [
        -7.784_894_002_430_293e-3,
        -3.223_964_580_411_365e-1,
        -2.400_758_277_161_838e0,
        -2.549_732_539_343_734e0,
        4.374_664_141_464_968e0,
        2.938_163_982_698_783e0,
    ];
    const D: [f64; 4] = [
        7.784_695_709_041_462e-3,
        3.224_671_290_700_398e-1,
        2.445_134_137_142_996e0,
        3.754_408_661_907_416e0,
    ];
    const P_LOW: f64 = 0.02425;
    const P_HIGH: f64 = 1.0 - P_LOW;

    if p < P_LOW {
        let q = (-2.0 * p.ln()).sqrt();
        let num = ((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5];
        let den = (((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0;
        Ok(num / den)
    } else if p <= P_HIGH {
        let q = p - 0.5;
        let r = q * q;
        let num = (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q;
        let den = ((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0;
        Ok(num / den)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        let num = -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5]);
        let den = (((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0;
        Ok(num / den)
    }
}

/// Abramowitz & Stegun 7.1.26 approximation of `erf(x)` (max error < 1.5e-7).
fn erf_approx(x: f64) -> f64 {
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let ax = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * ax);
    let poly = t
        * (0.254829592
            + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
    sign * (1.0 - poly * (-ax * ax).exp())
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

fn int_to_roman(mut n: u32) -> String {
    const TABLE: [(u32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for &(val, sym) in &TABLE {
        while n >= val {
            out.push_str(sym);
            n -= val;
        }
    }
    out
}

fn roman_to_int(s: &str) -> Option<i32> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Some(0);
    }
    let (neg, body) = match trimmed.strip_prefix('-') {
        Some(rest) => (true, rest.trim()),
        None => (false, trimmed),
    };
    if body.is_empty() {
        return None;
    }
    let vals: Vec<i32> = body
        .chars()
        .map(|c| match c.to_ascii_uppercase() {
            'I' => Some(1),
            'V' => Some(5),
            'X' => Some(10),
            'L' => Some(50),
            'C' => Some(100),
            'D' => Some(500),
            'M' => Some(1000),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let mut total = 0i32;
    for i in 0..vals.len() {
        if i + 1 < vals.len() && vals[i] < vals[i + 1] {
            total -= vals[i];
        } else {
            total += vals[i];
        }
    }
    Some(if neg { -total } else { total })
}

fn format_base(mut n: u64, radix: u32, min_len: usize) -> String {
    const DIGITS: &[u8; 36] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut buf = Vec::new();
    if n == 0 {
        buf.push(b'0');
    } else {
        while n > 0 {
            buf.push(DIGITS[(n % u64::from(radix)) as usize]);
            n /= u64::from(radix);
        }
    }
    while buf.len() < min_len {
        buf.push(b'0');
    }
    buf.reverse();
    String::from_utf8(buf).unwrap_or_default()
}

fn matrix_to_f64(mat: &[Vec<FormulaValue>]) -> Result<Vec<Vec<f64>>, String> {
    if mat.is_empty() || mat[0].is_empty() {
        return Err("#VALUE!".to_string());
    }
    let ncols = mat[0].len();
    let mut out = Vec::with_capacity(mat.len());
    for row in mat {
        if row.len() != ncols {
            return Err("#VALUE!".to_string());
        }
        let mut r = Vec::with_capacity(ncols);
        for cell in row {
            match cell {
                FormulaValue::Number(n) => r.push(*n),
                FormulaValue::Error(e) => return Err(e.clone()),
                _ => return Err("#VALUE!".to_string()),
            }
        }
        out.push(r);
    }
    Ok(out)
}

fn matrix_multiply(
    a_raw: &[Vec<FormulaValue>],
    b_raw: &[Vec<FormulaValue>],
) -> Result<Vec<Vec<FormulaValue>>, String> {
    let a = matrix_to_f64(a_raw)?;
    let b = matrix_to_f64(b_raw)?;
    let m = a.len();
    let k = a[0].len();
    if b.len() != k {
        return Err("#VALUE!".to_string());
    }
    let n = b[0].len();
    let mut out = vec![vec![FormulaValue::Number(0.0); n]; m];
    for r in 0..m {
        for c in 0..n {
            let mut sum = 0.0;
            for (t, b_row) in b.iter().enumerate() {
                sum += a[r][t] * b_row[c];
            }
            out[r][c] = FormulaValue::Number(sum);
        }
    }
    Ok(out)
}

fn matrix_inverse(raw: &[Vec<FormulaValue>]) -> Result<Vec<Vec<FormulaValue>>, String> {
    let a = matrix_to_f64(raw)?;
    let n = a.len();
    if a[0].len() != n {
        return Err("#VALUE!".to_string());
    }
    // Augmented matrix [A | I] with partial pivoting
    let mut aug = vec![vec![0.0; 2 * n]; n];
    for r in 0..n {
        for c in 0..n {
            aug[r][c] = a[r][c];
        }
        aug[r][n + r] = 1.0;
    }
    for col in 0..n {
        let mut pivot_row = col;
        let mut max_abs = aug[col][col].abs();
        for (r, row) in aug.iter().enumerate().skip(col + 1) {
            let v = row[col].abs();
            if v > max_abs {
                max_abs = v;
                pivot_row = r;
            }
        }
        if max_abs <= 1e-12 {
            return Err("#NUM!".to_string());
        }
        if pivot_row != col {
            aug.swap(col, pivot_row);
        }
        let piv = aug[col][col];
        for val in &mut aug[col] {
            *val /= piv;
        }
        for r in 0..n {
            if r != col {
                let factor = aug[r][col];
                if factor != 0.0 {
                    for c in 0..(2 * n) {
                        let sub = factor * aug[col][c];
                        aug[r][c] -= sub;
                    }
                }
            }
        }
    }
    let out = aug
        .into_iter()
        .map(|row| {
            row.into_iter()
                .skip(n)
                .map(FormulaValue::Number)
                .collect::<Vec<_>>()
        })
        .collect();
    Ok(out)
}

fn wildcard_search(pattern: &str, text: &str, start_char: usize) -> Option<usize> {
    let t_chars: Vec<char> = text.to_lowercase().chars().collect();
    if start_char > t_chars.len() {
        return None;
    }
    let p_chars: Vec<char> = pattern.to_lowercase().chars().collect();
    if p_chars.is_empty() {
        return Some(start_char);
    }
    for pos in start_char..=t_chars.len() {
        if wildcard_prefix_match(&p_chars, &t_chars[pos..]) {
            return Some(pos);
        }
    }
    None
}

fn wildcard_prefix_match(p: &[char], t: &[char]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti: usize = 0;

    while pi < p.len() {
        if p[pi] == '~' && pi + 1 < p.len() {
            if ti < t.len() && t[ti] == p[pi + 1] {
                pi += 2;
                ti += 1;
                continue;
            }
        } else if p[pi] == '?' {
            if ti < t.len() {
                pi += 1;
                ti += 1;
                continue;
            }
        } else if p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
            continue;
        } else if ti < t.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
            continue;
        }

        if let Some(sp) = star_pi
            && star_ti < t.len()
        {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    true
}

fn parse_excel_value_string(s: &str, date1904: bool) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if let Ok(n) = t.parse::<f64>() {
        return Some(n);
    }
    // Strip leading/trailing currency symbols, parentheses, commas, %
    let mut clean = t.to_string();
    let neg_parens = clean.starts_with('(') && clean.ends_with(')');
    if neg_parens {
        clean = clean[1..clean.len() - 1].trim().to_string();
    }
    let is_pct = clean.ends_with('%');
    if is_pct {
        clean.pop();
        clean = clean.trim().to_string();
    }
    let stripped: String = clean
        .chars()
        .filter(|&c| !matches!(c, '$' | '¥' | '€' | '£' | ',' | ' '))
        .collect();
    if let Ok(mut n) = stripped.parse::<f64>() {
        if neg_parens {
            n = -n;
        }
        if is_pct {
            n /= 100.0;
        }
        return Some(n);
    }
    if let Some(d) = parse_date_string(t, date1904) {
        return Some(d);
    }
    parse_time_string(t)
}

fn parse_numbervalue(s: &str, dec_sep: char, grp_sep: char) -> Option<f64> {
    let mut t = s.trim().to_string();
    let mut pct_count = 0i32;
    while t.ends_with('%') {
        t.pop();
        pct_count += 1;
    }
    t = t.trim().to_string();
    let mut norm = String::with_capacity(t.len());
    let mut seen_dec = false;
    for ch in t.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if ch == dec_sep {
            if seen_dec {
                return None;
            }
            seen_dec = true;
            norm.push('.');
        } else if ch == grp_sep {
            if seen_dec {
                return None;
            }
        } else {
            norm.push(ch);
        }
    }
    let v = norm.parse::<f64>().ok()?;
    Some(v / 100.0_f64.powi(pct_count))
}

fn format_fixed(val: f64, decimals: i32, no_commas: bool) -> String {
    let factor = 10.0_f64.powi(decimals);
    let rounded = (val * factor).round() / factor;
    let dec_places = decimals.max(0) as usize;
    let raw = format!("{:.*}", dec_places, rounded.abs());
    let (int_p, frac_p) = match raw.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (raw.as_str(), None),
    };
    let int_fmt = if no_commas || int_p.len() <= 3 {
        int_p.to_string()
    } else {
        let bytes = int_p.as_bytes();
        let len = bytes.len();
        let mut out = String::with_capacity(len + len / 3);
        for (i, &b) in bytes.iter().enumerate() {
            if i > 0 && (len - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(b as char);
        }
        out
    };
    let sign = if rounded < 0.0 { "-" } else { "" };
    match frac_p {
        Some(f) if !f.is_empty() => format!("{sign}{int_fmt}.{f}"),
        _ => format!("{sign}{int_fmt}"),
    }
}

fn find_all_occurrences(
    haystack: &str,
    needle: &str,
    case_insensitive: bool,
) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return Vec::new();
    }
    let h_chars: Vec<char> = haystack.chars().collect();
    let n_chars: Vec<char> = needle.chars().collect();
    if n_chars.len() > h_chars.len() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    let mut i = 0usize;
    while i + n_chars.len() <= h_chars.len() {
        let matched = h_chars[i..i + n_chars.len()]
            .iter()
            .zip(n_chars.iter())
            .all(|(a, b)| {
                if case_insensitive {
                    a.to_lowercase().eq(b.to_lowercase())
                } else {
                    a == b
                }
            });
        if matched {
            hits.push((i, i + n_chars.len()));
            i += n_chars.len();
        } else {
            i += 1;
        }
    }
    hits
}

fn eval_text_before_after(
    text: &str,
    delim: &str,
    instance_num: i32,
    case_insensitive: bool,
    match_end: bool,
    is_before: bool,
) -> Option<String> {
    if delim.is_empty() {
        return Some(
            if (is_before && instance_num > 0) || (!is_before && instance_num < 0) {
                String::new()
            } else {
                text.to_string()
            },
        );
    }
    let hits = find_all_occurrences(text, delim, case_insensitive);
    let chars: Vec<char> = text.chars().collect();
    let chosen = if instance_num > 0 {
        let idx = (instance_num as usize) - 1;
        hits.get(idx).copied()
    } else {
        let from_end = instance_num.unsigned_abs() as usize;
        if from_end <= hits.len() {
            Some(hits[hits.len() - from_end])
        } else {
            None
        }
    };

    match chosen {
        Some((start, end)) => {
            if is_before {
                Some(chars[..start].iter().collect())
            } else {
                Some(chars[end..].iter().collect())
            }
        }
        None if match_end => {
            if (is_before && instance_num > 0) || (!is_before && instance_num < 0) {
                Some(text.to_string())
            } else {
                Some(String::new())
            }
        }
        None => None,
    }
}

fn split_with_mode(
    text: &str,
    delim: &str,
    case_insensitive: bool,
    ignore_empty: bool,
) -> Vec<String> {
    let hits = find_all_occurrences(text, delim, case_insensitive);
    let chars: Vec<char> = text.chars().collect();
    let mut parts = Vec::new();
    let mut cur = 0usize;
    for (s, e) in hits {
        let seg: String = chars[cur..s].iter().collect();
        if !ignore_empty || !seg.is_empty() {
            parts.push(seg);
        }
        cur = e;
    }
    let tail: String = chars[cur..].iter().collect();
    if !ignore_empty || !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

// ============================================================================
// Date / Time Helpers
// ============================================================================

fn is_leap_year(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(y) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

fn current_utc_serial(date1904: bool, include_time: bool) -> f64 {
    #[cfg(not(target_arch = "wasm32"))]
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    #[cfg(target_arch = "wasm32")]
    let secs: u64 = 1_767_225_600; // 2026-01-01T00:00:00Z fallback in wasm32 without SystemTime
    let days_since_1970 = (secs / 86_400) as i64;
    let time_frac = if include_time {
        ((secs % 86_400) as f64) / 86_400.0
    } else {
        0.0
    };
    let epoch_serial = ymd_to_excel_serial(1970, 1, 1, date1904);
    epoch_serial + (days_since_1970 as f64) + time_frac
}

fn iso_week_num(serial: f64, date1904: bool) -> u32 {
    let s = serial.floor();
    let (_, _, _, wd0) = excel_serial_to_ymd(s, date1904);
    // ISO weekday: Mon=1 .. Sun=7
    let iso_wd = if wd0 == 0 { 7 } else { wd0 };
    // Thursday of the same ISO week determines the ISO year
    let thu = s + f64::from(4 - (iso_wd as i32));
    let (thu_y, _, _, _) = excel_serial_to_ymd(thu, date1904);
    let jan1 = ymd_to_excel_serial(thu_y, 1, 1, date1904);
    let day_of_year = (thu - jan1) as u32;
    (day_of_year / 7) + 1
}

fn days360(start: f64, end: f64, european: bool, date1904: bool) -> i32 {
    let (y1, m1, mut d1, _) = excel_serial_to_ymd(start, date1904);
    let (y2, m2, mut d2, _) = excel_serial_to_ymd(end, date1904);
    if european {
        if d1 == 31 {
            d1 = 30;
        }
        if d2 == 31 {
            d2 = 30;
        }
    } else {
        let end_of_feb1 = m1 == 2 && d1 == days_in_month(y1, 2);
        let end_of_feb2 = m2 == 2 && d2 == days_in_month(y2, 2);
        if end_of_feb1 {
            d1 = 30;
            if end_of_feb2 {
                d2 = 30;
            }
        }
        if d1 == 31 {
            d1 = 30;
        }
        if d2 == 31 && d1 == 30 {
            d2 = 30;
        }
    }
    (y2 - y1) * 360 + (m2 as i32 - m1 as i32) * 30 + (d2 as i32 - d1 as i32)
}

fn yearfrac_actual_actual(start: f64, end: f64, date1904: bool) -> f64 {
    let (y1, m1, d1, _) = excel_serial_to_ymd(start, date1904);
    let (y2, m2, d2, _) = excel_serial_to_ymd(end, date1904);
    let actual_days = end - start;
    if y1 == y2 {
        let denom = if is_leap_year(y1) { 366.0 } else { 365.0 };
        actual_days / denom
    } else if y2 == y1 + 1 && (m2, d2) <= (m1, d1) {
        // Spans <= 1 year across year boundary: check if Feb 29 lies in [start, end]
        let has_feb29 =
            (is_leap_year(y1) && (m1, d1) <= (2, 29)) || (is_leap_year(y2) && (m2, d2) >= (2, 29));
        actual_days / if has_feb29 { 366.0 } else { 365.0 }
    } else {
        let years = (y2 - y1 + 1) as f64;
        let total_days: f64 = (y1..=y2)
            .map(|y| if is_leap_year(y) { 366.0 } else { 365.0 })
            .sum();
        actual_days / (total_days / years)
    }
}

fn parse_month_name(s: &str) -> Option<i32> {
    match s.trim().to_ascii_lowercase().as_str() {
        "jan" | "january" => Some(1),
        "feb" | "february" => Some(2),
        "mar" | "march" => Some(3),
        "apr" | "april" => Some(4),
        "may" => Some(5),
        "jun" | "june" => Some(6),
        "jul" | "july" => Some(7),
        "aug" | "august" => Some(8),
        "sep" | "sept" | "september" => Some(9),
        "oct" | "october" => Some(10),
        "nov" | "november" => Some(11),
        "dec" | "december" => Some(12),
        _ => None,
    }
}

fn parse_date_string(s: &str, date1904: bool) -> Option<f64> {
    let trimmed = s.trim();
    // Split optional time suffix (`2026-03-15 14:30:00`)
    let (date_part, time_frac) = if let Some((dp, tp)) = trimmed.split_once([' ', 'T']) {
        if let Some(tf) = parse_time_string(tp) {
            (dp.trim(), tf)
        } else {
            (trimmed, 0.0)
        }
    } else {
        (trimmed, 0.0)
    };

    // Chinese date: `2026年3月15日`
    if date_part.contains('年') && date_part.contains('月') {
        let rest = date_part.trim_end_matches('日');
        let (ys, after_y) = rest.split_once('年')?;
        let (ms, ds) = after_y.split_once('月')?;
        let y = ys.trim().parse::<i32>().ok()?;
        let m = ms.trim().parse::<i32>().ok()?;
        let d = ds.trim().parse::<i32>().ok()?;
        if (1..=12).contains(&m) && (1..=31).contains(&d) {
            return Some(ymd_to_excel_serial(y, m, d, date1904) + time_frac);
        }
    }

    // Delimited numeric or month-name dates: `YYYY-MM-DD`, `YYYY/M/D`, `M/D/YYYY`, `15-Mar-2026`
    let sep = if date_part.contains('-') {
        '-'
    } else if date_part.contains('/') {
        '/'
    } else {
        return None;
    };
    let parts: Vec<&str> = date_part.split(sep).map(str::trim).collect();
    if parts.len() != 3 {
        return None;
    }

    // Check `D-Mmm-YYYY` or `Mmm-D-YYYY`
    if let Some(m) = parse_month_name(parts[1]) {
        let d = parts[0].parse::<i32>().ok()?;
        let mut y = parts[2].parse::<i32>().ok()?;
        if y < 100 {
            y += if y >= 30 { 1900 } else { 2000 };
        }
        return Some(ymd_to_excel_serial(y, m, d, date1904) + time_frac);
    }

    let p0 = parts[0].parse::<i32>().ok()?;
    let p1 = parts[1].parse::<i32>().ok()?;
    let p2 = parts[2].parse::<i32>().ok()?;

    let (y, m, d) = if parts[0].len() == 4 {
        (p0, p1, p2)
    } else if parts[2].len() == 4 {
        (p2, p0, p1)
    } else {
        return None;
    };
    if (1..=12).contains(&m) && (1..=31).contains(&d) {
        Some(ymd_to_excel_serial(y, m, d, date1904) + time_frac)
    } else {
        None
    }
}

fn parse_time_string(s: &str) -> Option<f64> {
    let mut t = s.trim().to_ascii_uppercase();
    // If preceded by a date, take the last whitespace-delimited segment(s)
    let is_pm = if t.ends_with("PM") {
        t = t.trim_end_matches("PM").trim().to_string();
        Some(true)
    } else if t.ends_with("AM") {
        t = t.trim_end_matches("AM").trim().to_string();
        Some(false)
    } else {
        None
    };

    let time_part = t.split_whitespace().last()?;
    let parts: Vec<&str> = time_part.split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let mut h = parts[0].parse::<f64>().ok()?;
    let m = parts[1].parse::<f64>().ok()?;
    let sec = if parts.len() == 3 {
        parts[2].parse::<f64>().ok()?
    } else {
        0.0
    };
    if h < 0.0 || m < 0.0 || sec < 0.0 {
        return None;
    }
    if let Some(pm) = is_pm {
        let hi = h as i32;
        if pm && hi < 12 {
            h += 12.0;
        } else if !pm && hi == 12 {
            h = 0.0;
        }
    }
    Some(((h * 3600.0 + m * 60.0 + sec) / 86_400.0).rem_euclid(1.0))
}

// ============================================================================
// Financial Helpers
// ============================================================================

fn fin_fv(rate: f64, nper: f64, pmt: f64, pv: f64, ptype: f64) -> f64 {
    if rate.abs() <= 1e-15 {
        -(pv + pmt * nper)
    } else {
        let pvif = (1.0 + rate).powf(nper);
        -(pv * pvif + pmt * (1.0 + rate * ptype) * (pvif - 1.0) / rate)
    }
}

fn fin_pmt(rate: f64, nper: f64, pv: f64, fv: f64, ptype: f64) -> Result<f64, String> {
    if nper == 0.0 {
        return Err("#NUM!".to_string());
    }
    if rate.abs() <= 1e-15 {
        Ok(-(pv + fv) / nper)
    } else {
        let pvif = (1.0 + rate).powf(nper);
        let mut pmt = rate / (pvif - 1.0) * -(pv * pvif + fv);
        if ptype != 0.0 {
            pmt /= 1.0 + rate;
        }
        if pmt.is_finite() {
            Ok(pmt)
        } else {
            Err("#NUM!".to_string())
        }
    }
}

fn fin_irr(flows: &[f64], guess: f64) -> Result<f64, String> {
    if flows.len() < 2 {
        return Err("#NUM!".to_string());
    }
    let has_pos = flows.iter().any(|&x| x > 0.0);
    let has_neg = flows.iter().any(|&x| x < 0.0);
    if !has_pos || !has_neg {
        return Err("#NUM!".to_string());
    }
    let mut r = if guess <= -0.99 { 0.1 } else { guess };
    for _ in 0..100 {
        let mut f = 0.0;
        let mut df = 0.0;
        for (i, &cf) in flows.iter().enumerate() {
            let t = i as f64;
            let denom = (1.0 + r).powf(t);
            if !denom.is_finite() || denom == 0.0 {
                return Err("#NUM!".to_string());
            }
            f += cf / denom;
            if i > 0 {
                df -= t * cf / (denom * (1.0 + r));
            }
        }
        if f.abs() < 1e-9 {
            return Ok(r);
        }
        if df.abs() <= 1e-15 {
            break;
        }
        let next = r - f / df;
        if !next.is_finite() || next <= -0.999_999 {
            break;
        }
        if (next - r).abs() < 1e-10 {
            return Ok(next);
        }
        r = next;
    }
    Err("#NUM!".to_string())
}

fn fin_rate(nper: f64, pmt: f64, pv: f64, fv: f64, ptype: f64, guess: f64) -> Result<f64, String> {
    if nper <= 0.0 {
        return Err("#NUM!".to_string());
    }
    let eval_f = |r: f64| -> f64 {
        if r.abs() <= 1e-12 {
            pv + pmt * nper + fv
        } else {
            let t = (1.0 + r).powf(nper);
            pv * t + pmt * (1.0 + r * ptype) * (t - 1.0) / r + fv
        }
    };
    let mut r = guess;
    for _ in 0..100 {
        let f = eval_f(r);
        if f.abs() < 1e-9 {
            return Ok(r);
        }
        let eps = 1e-6;
        let df = (eval_f(r + eps) - eval_f(r - eps)) / (2.0 * eps);
        if df.abs() <= 1e-15 || !df.is_finite() {
            return Err("#NUM!".to_string());
        }
        let next = r - f / df;
        if !next.is_finite() || next <= -1.0 {
            return Err("#NUM!".to_string());
        }
        if (next - r).abs() < 1e-10 {
            return Ok(next);
        }
        r = next;
    }
    Err("#NUM!".to_string())
}

// ============================================================================
// Comparison, Criteria, Wildcards & Binary Scalar Evaluation
// ============================================================================

fn broadcast_cell(mat: &[Vec<FormulaValue>], r: usize, c: usize) -> &FormulaValue {
    let row = if mat.len() == 1 {
        &mat[0]
    } else {
        mat.get(r).unwrap_or(&mat[0])
    };
    if row.len() == 1 {
        &row[0]
    } else {
        row.get(c).unwrap_or(&FormulaValue::Empty)
    }
}

fn eval_binary_scalar(op: BinOp, lv: &FormulaValue, rv: &FormulaValue) -> FormulaValue {
    if let FormulaValue::Error(e) = lv {
        return FormulaValue::Error(e.clone());
    }
    if let FormulaValue::Error(e) = rv {
        return FormulaValue::Error(e.clone());
    }
    match op {
        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Pow => {
            let a = match lv.as_number() {
                Ok(n) => n,
                Err(e) => return FormulaValue::Error(e),
            };
            let b = match rv.as_number() {
                Ok(n) => n,
                Err(e) => return FormulaValue::Error(e),
            };
            match op {
                BinOp::Add => FormulaValue::Number(a + b),
                BinOp::Sub => FormulaValue::Number(a - b),
                BinOp::Mul => FormulaValue::Number(a * b),
                BinOp::Div => {
                    if b == 0.0 {
                        FormulaValue::Error("#DIV/0!".to_string())
                    } else {
                        FormulaValue::Number(a / b)
                    }
                }
                BinOp::Pow => {
                    let res = a.powf(b);
                    if res.is_finite() {
                        FormulaValue::Number(res)
                    } else {
                        FormulaValue::Error("#NUM!".to_string())
                    }
                }
                _ => FormulaValue::Error("#VALUE!".to_string()),
            }
        }
        BinOp::Concat => {
            let a = match lv.as_text() {
                Ok(s) => s,
                Err(e) => return FormulaValue::Error(e),
            };
            let b = match rv.as_text() {
                Ok(s) => s,
                Err(e) => return FormulaValue::Error(e),
            };
            FormulaValue::Text(format!("{a}{b}"))
        }
        BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
            let ord = compare_values(lv, rv);
            let res = match op {
                BinOp::Eq => ord == std::cmp::Ordering::Equal,
                BinOp::Ne => ord != std::cmp::Ordering::Equal,
                BinOp::Lt => ord == std::cmp::Ordering::Less,
                BinOp::Le => ord != std::cmp::Ordering::Greater,
                BinOp::Gt => ord == std::cmp::Ordering::Greater,
                BinOp::Ge => ord != std::cmp::Ordering::Less,
                _ => false,
            };
            FormulaValue::Bool(res)
        }
    }
}

fn value_type_rank(v: &FormulaValue) -> u8 {
    match v {
        FormulaValue::Empty => 0,
        FormulaValue::Number(_) => 1,
        FormulaValue::Text(_) => 2,
        FormulaValue::Bool(_) => 3,
        FormulaValue::Error(_) => 4,
        FormulaValue::Array(_) => 5,
    }
}

pub fn compare_values(a: &FormulaValue, b: &FormulaValue) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (FormulaValue::Empty, FormulaValue::Empty) => Ordering::Equal,
        (FormulaValue::Empty, FormulaValue::Number(n)) => 0.0_f64.total_cmp(n),
        (FormulaValue::Number(n), FormulaValue::Empty) => n.total_cmp(&0.0),
        (FormulaValue::Empty, FormulaValue::Text(s)) => "".cmp(s.as_str()),
        (FormulaValue::Text(s), FormulaValue::Empty) => s.as_str().cmp(""),
        (FormulaValue::Empty, FormulaValue::Bool(bv)) => false.cmp(bv),
        (FormulaValue::Bool(av), FormulaValue::Empty) => av.cmp(&false),
        (FormulaValue::Number(x), FormulaValue::Number(y)) => {
            if (x - y).abs() <= 1e-12 {
                Ordering::Equal
            } else {
                x.total_cmp(y)
            }
        }
        (FormulaValue::Text(x), FormulaValue::Text(y)) => {
            x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase())
        }
        (FormulaValue::Bool(x), FormulaValue::Bool(y)) => x.cmp(y),
        _ => value_type_rank(a).cmp(&value_type_rank(b)),
    }
}

fn values_equal_ci(a: &FormulaValue, b: &FormulaValue) -> bool {
    match (a, b) {
        (FormulaValue::Number(x), FormulaValue::Number(y)) => (x - y).abs() <= 1e-12,
        (FormulaValue::Text(x), FormulaValue::Text(y)) => x.eq_ignore_ascii_case(y),
        (FormulaValue::Bool(x), FormulaValue::Bool(y)) => x == y,
        (FormulaValue::Empty, FormulaValue::Empty) => true,
        _ => false,
    }
}

fn rows_equal_ci(a: &[FormulaValue], b: &[FormulaValue]) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| values_equal_ci(x, y))
}

enum Criteria {
    Gt(f64),
    Ge(f64),
    Lt(f64),
    Le(f64),
    GtText(String),
    GeText(String),
    LtText(String),
    LeText(String),
    NeNum(f64),
    NeText(String),
    EqNum(f64),
    EqBool(bool),
    EqWildcard(String),
}

impl Criteria {
    fn parse(v: &FormulaValue) -> Self {
        match v {
            FormulaValue::Number(n) => Self::EqNum(*n),
            FormulaValue::Bool(b) => Self::EqBool(*b),
            FormulaValue::Empty => Self::EqWildcard(String::new()),
            FormulaValue::Text(s) => {
                if let Some(rest) = s.strip_prefix(">=") {
                    if let Ok(n) = rest.trim().parse::<f64>() {
                        return Self::Ge(n);
                    }
                    return Self::GeText(rest.to_string());
                }
                if let Some(rest) = s.strip_prefix("<=") {
                    if let Ok(n) = rest.trim().parse::<f64>() {
                        return Self::Le(n);
                    }
                    return Self::LeText(rest.to_string());
                }
                if let Some(rest) = s.strip_prefix("<>") {
                    if let Ok(n) = rest.trim().parse::<f64>() {
                        return Self::NeNum(n);
                    }
                    return Self::NeText(rest.to_string());
                }
                if let Some(rest) = s.strip_prefix('>') {
                    if let Ok(n) = rest.trim().parse::<f64>() {
                        return Self::Gt(n);
                    }
                    return Self::GtText(rest.to_string());
                }
                if let Some(rest) = s.strip_prefix('<') {
                    if let Ok(n) = rest.trim().parse::<f64>() {
                        return Self::Lt(n);
                    }
                    return Self::LtText(rest.to_string());
                }
                if let Some(rest) = s.strip_prefix('=') {
                    if let Ok(n) = rest.trim().parse::<f64>() {
                        return Self::EqNum(n);
                    }
                    return Self::EqWildcard(rest.to_string());
                }
                if let Ok(n) = s.trim().parse::<f64>() {
                    return Self::EqNum(n);
                }
                if s.eq_ignore_ascii_case("TRUE") {
                    return Self::EqBool(true);
                }
                if s.eq_ignore_ascii_case("FALSE") {
                    return Self::EqBool(false);
                }
                Self::EqWildcard(s.clone())
            }
            _ => Self::EqWildcard(String::new()),
        }
    }

    fn matches(&self, cell: &FormulaValue) -> bool {
        match self {
            Self::Gt(t) => matches!(cell, FormulaValue::Number(n) if *n > *t),
            Self::Ge(t) => matches!(cell, FormulaValue::Number(n) if *n >= *t),
            Self::Lt(t) => matches!(cell, FormulaValue::Number(n) if *n < *t),
            Self::Le(t) => matches!(cell, FormulaValue::Number(n) if *n <= *t),
            Self::GtText(t) => {
                matches!(cell, FormulaValue::Text(s) if s.to_ascii_lowercase() > t.to_ascii_lowercase())
            }
            Self::GeText(t) => {
                matches!(cell, FormulaValue::Text(s) if s.to_ascii_lowercase() >= t.to_ascii_lowercase())
            }
            Self::LtText(t) => {
                matches!(cell, FormulaValue::Text(s) if s.to_ascii_lowercase() < t.to_ascii_lowercase())
            }
            Self::LeText(t) => {
                matches!(cell, FormulaValue::Text(s) if s.to_ascii_lowercase() <= t.to_ascii_lowercase())
            }
            Self::NeNum(t) => match cell {
                FormulaValue::Number(n) => (n - t).abs() > 1e-12,
                FormulaValue::Text(s) => s
                    .trim()
                    .parse::<f64>()
                    .map_or(true, |n| (n - t).abs() > 1e-12),
                FormulaValue::Empty => true,
                _ => true,
            },
            Self::NeText(t) => match cell {
                FormulaValue::Text(s) => !wildcard_match(t, s),
                FormulaValue::Empty => !t.is_empty(),
                _ => true,
            },
            Self::EqNum(t) => match cell {
                FormulaValue::Number(n) => (n - t).abs() <= 1e-12,
                FormulaValue::Text(s) => s
                    .trim()
                    .parse::<f64>()
                    .is_ok_and(|n| (n - t).abs() <= 1e-12),
                _ => false,
            },
            Self::EqBool(b) => matches!(cell, FormulaValue::Bool(v) if v == b),
            Self::EqWildcard(pat) => match cell {
                FormulaValue::Text(s) => wildcard_match(pat, s),
                FormulaValue::Empty => pat.is_empty(),
                FormulaValue::Number(n) => {
                    let s = crate::numfmt::format_general(*n);
                    wildcard_match(pat, &s)
                }
                _ => false,
            },
        }
    }
}

/// Case-insensitive Excel wildcard match (`*` = any chars, `?` = single char, `~*`/`~?` = escape).
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti: usize = 0;

    while ti < t.len() {
        if pi < p.len() && p[pi] == '~' && pi + 1 < p.len() {
            if t[ti] == p[pi + 1] {
                pi += 2;
                ti += 1;
                continue;
            }
        } else if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
            continue;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
            continue;
        }
        if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

// ============================================================================
// Public Entry Points
// ============================================================================

/// Evaluate a standalone formula expression in the context of `(wb, sheet_idx, origin)`.
/// Also used by conditional formatting `expression` rules and direct formula testing.
pub fn eval_expression(
    wb: &Workbook,
    sheet_idx: usize,
    origin: CellCoord,
    expr: &str,
) -> FormulaValue {
    let mut ctx = EvalContext::new(wb, false);
    ctx.eval_expr_str(sheet_idx, origin, expr)
}

/// Propagate `<calculatedColumnFormula>` from every structured Excel Table (`WorksheetTable`)
/// into empty data-body cells within the table column (preserving existing formulas AND manual
/// user overrides) while shifting relative A1 references per row.
/// Returns the number of cells populated.
pub fn autofill_table_calculated_columns(wb: &mut Workbook) -> usize {
    let mut filled = 0usize;
    for ws in &mut wb.sheets {
        let tables = ws.tables.clone();
        for tbl in &tables {
            if tbl.calculated_column_formulas.is_empty() {
                continue;
            }
            let data_start = tbl.range.start.row.saturating_add(tbl.header_row_count);
            let data_end = tbl.range.end.row.saturating_sub(tbl.totals_row_count);
            if data_start > data_end {
                continue;
            }
            for (&col_off, expr) in &tbl.calculated_column_formulas {
                let col = tbl.range.start.col.saturating_add(col_off as u32);
                if col > tbl.range.end.col {
                    continue;
                }
                for row in data_start..=data_end {
                    let (skip, style_id) = match ws.cells.get_val_fast(row, col) {
                        Some(view) => {
                            let has_existing_content = view.formula().is_some()
                                || !matches!(view.effective_value(), CellRawValue::Empty);
                            (has_existing_content, view.style_id())
                        }
                        None => (false, 0),
                    };
                    if skip {
                        continue;
                    }
                    let dr = i64::from(row) - i64::from(data_start);
                    let shifted_expr = if dr == 0 {
                        expr.clone()
                    } else {
                        shift_formula_refs(expr, dr, 0)
                    };
                    ws.cells.insert(
                        row,
                        col,
                        CellRecord {
                            style_id,
                            raw_value: CellRawValue::Empty,
                            formula: Some(FormulaCell {
                                expr: shifted_expr,
                                kind: FormulaKind::Normal,
                                cached_value: None,
                                evaluated_value: None,
                            }),
                            display_text: String::new(),
                        },
                    );
                    filled += 1;
                }
            }
        }
    }
    filled
}

/// Unique `(sheet_index, row, col)` coordinate key used by [`DependencyGraph`].
pub type SheetCellKey = (usize, u32, u32);

/// Multi-sheet formula dependency graph enabling O(affected) incremental cell recalculation.
#[derive(Debug, Default, Clone)]
pub struct DependencyGraph {
    /// Direct precedent -> dependent formula cells (`A1` -> `[B1, Sheet2!C3]`).
    dependents: HashMap<SheetCellKey, Vec<SheetCellKey>>,
    /// Range precedents (`(sheet_idx, range, dependent_formula_cell)`).
    range_dependents: Vec<(usize, CellRange, SheetCellKey)>,
    /// Formulas containing dynamic or volatile targets (`INDIRECT`, `OFFSET`, `RAND`, etc.)
    /// that must be conservatively re-evaluated whenever any cell changes.
    always_recalc: Vec<SheetCellKey>,
}

impl DependencyGraph {
    /// Collect all transitive dependent formula cells affected by a set of `dirty` input cells,
    /// in breadth-first dependency order (cycle-safe).
    pub fn affected_cells(&self, dirty: &[SheetCellKey]) -> Vec<SheetCellKey> {
        let mut visited: HashSet<SheetCellKey> = dirty.iter().copied().collect();
        let mut queue: VecDeque<SheetCellKey> = dirty.iter().copied().collect();
        let mut ordered: Vec<SheetCellKey> = Vec::new();

        if !dirty.is_empty() {
            for &dyn_cell in &self.always_recalc {
                if visited.insert(dyn_cell) {
                    ordered.push(dyn_cell);
                    queue.push_back(dyn_cell);
                }
            }
        }

        while let Some(cur) = queue.pop_front() {
            if let Some(deps) = self.dependents.get(&cur) {
                for &d in deps {
                    if visited.insert(d) {
                        ordered.push(d);
                        queue.push_back(d);
                    }
                }
            }
            let (cur_si, cur_r, cur_c) = cur;
            let coord = CellCoord::new(cur_r, cur_c);
            for &(rsi, range, dep) in &self.range_dependents {
                if rsi == cur_si && range.contains(coord) && visited.insert(dep) {
                    ordered.push(dep);
                    queue.push_back(dep);
                }
            }
        }
        ordered
    }
}

fn resolve_sheet_indices(spec: &SheetSpec, wb: &Workbook, current: usize) -> Vec<usize> {
    let find_sheet = |name: &str| -> Option<usize> {
        wb.sheets
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(name))
    };
    match spec {
        SheetSpec::Current => vec![current],
        SheetSpec::Single(name) => find_sheet(name).into_iter().collect(),
        SheetSpec::Span(a, b) => match (find_sheet(a), find_sheet(b)) {
            (Some(s0), Some(s1)) => {
                let (lo, hi) = if s0 <= s1 { (s0, s1) } else { (s1, s0) };
                (lo..=hi).collect()
            }
            _ => Vec::new(),
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_ast_precedents(
    ast: &Expr,
    wb: &Workbook,
    sheet_idx: usize,
    origin: CellCoord,
    visiting_names: &mut HashSet<(Option<usize>, String)>,
    depth: usize,
    out_cells: &mut Vec<SheetCellKey>,
    out_ranges: &mut Vec<(usize, CellRange)>,
    is_dynamic: &mut bool,
) {
    if depth >= MAX_FORMULA_DEPTH {
        return;
    }
    match ast {
        Expr::CellRef { sheet, coord } => {
            for si in resolve_sheet_indices(sheet, wb, sheet_idx) {
                out_cells.push((si, coord.row, coord.col));
            }
        }
        Expr::RangeRef { sheet, range } => {
            for si in resolve_sheet_indices(sheet, wb, sheet_idx) {
                out_ranges.push((si, *range));
            }
        }
        Expr::WholeColRange { sheet, c1, c2 } => {
            let (lo, hi) = if c1 <= c2 { (*c1, *c2) } else { (*c2, *c1) };
            for si in resolve_sheet_indices(sheet, wb, sheet_idx) {
                out_ranges.push((
                    si,
                    CellRange {
                        start: CellCoord::new(0, lo),
                        end: CellCoord::new(1_048_575, hi),
                    },
                ));
            }
        }
        Expr::WholeRowRange { sheet, r1, r2 } => {
            let (lo, hi) = if r1 <= r2 { (*r1, *r2) } else { (*r2, *r1) };
            for si in resolve_sheet_indices(sheet, wb, sheet_idx) {
                out_ranges.push((
                    si,
                    CellRange {
                        start: CellCoord::new(lo, 0),
                        end: CellCoord::new(hi, 16_383),
                    },
                ));
            }
        }
        Expr::StructuredRef { table, spec } => {
            if let Some(tname) = table {
                let full = format!("{tname}{spec}");
                if let Some(dn) = wb
                    .defined_names
                    .iter()
                    .find(|d| d.name.eq_ignore_ascii_case(&full))
                {
                    let dn_key = (dn.local_sheet_id, dn.name.to_ascii_uppercase());
                    if visiting_names.insert(dn_key.clone()) {
                        let trimmed = dn.expr.trim().trim_start_matches('=');
                        if let Ok(tokens) = tokenize(trimmed) {
                            let mut parser = Parser::new(tokens);
                            if let Ok(dn_ast) = parser.parse_expr() {
                                collect_ast_precedents(
                                    &dn_ast,
                                    wb,
                                    sheet_idx,
                                    origin,
                                    visiting_names,
                                    depth + 1,
                                    out_cells,
                                    out_ranges,
                                    is_dynamic,
                                );
                            }
                        }
                        visiting_names.remove(&dn_key);
                    }
                    return;
                }
            }
            let spec_trim = spec.trim();
            let this_row = spec_trim.contains("#This Row")
                || spec_trim.starts_with('@')
                || spec_trim.starts_with("[@");
            // Extract column name from `[@Qty]` or `[#This Row],[Qty]` or `[Qty]`
            let col_name = spec_trim
                .rsplit('[')
                .next()
                .unwrap_or(spec_trim)
                .trim_matches(|c| c == '[' || c == ']' || c == '@' || c == ' ');
            for (si, ws) in wb.sheets.iter().enumerate() {
                for tbl in &ws.tables {
                    let matched = match table.as_deref() {
                        None => si == sheet_idx && tbl.range.contains(origin),
                        Some(tname) => {
                            tbl.name.eq_ignore_ascii_case(tname)
                                || tbl.display_name.eq_ignore_ascii_case(tname)
                        }
                    };
                    if !matched {
                        continue;
                    }
                    if let Some(ci) = tbl
                        .columns
                        .iter()
                        .position(|c| c.eq_ignore_ascii_case(col_name))
                    {
                        let col = tbl.range.start.col + (ci as u32);
                        if this_row {
                            out_cells.push((si, origin.row, col));
                        } else {
                            let r0 = tbl.range.start.row.saturating_add(tbl.header_row_count);
                            let r1 = tbl.range.end.row.saturating_sub(tbl.totals_row_count);
                            if r0 <= r1 {
                                out_ranges.push((
                                    si,
                                    CellRange {
                                        start: CellCoord::new(r0, col),
                                        end: CellCoord::new(r1, col),
                                    },
                                ));
                            }
                        }
                    } else {
                        // Fallback: depend on the entire table body range
                        out_ranges.push((si, tbl.range));
                    }
                }
            }
        }
        Expr::Unary { expr, .. } | Expr::Percent(expr) => {
            collect_ast_precedents(
                expr,
                wb,
                sheet_idx,
                origin,
                visiting_names,
                depth + 1,
                out_cells,
                out_ranges,
                is_dynamic,
            );
        }
        Expr::Binary { left, right, .. } | Expr::Intersect(left, right) => {
            collect_ast_precedents(
                left,
                wb,
                sheet_idx,
                origin,
                visiting_names,
                depth + 1,
                out_cells,
                out_ranges,
                is_dynamic,
            );
            collect_ast_precedents(
                right,
                wb,
                sheet_idx,
                origin,
                visiting_names,
                depth + 1,
                out_cells,
                out_ranges,
                is_dynamic,
            );
        }
        Expr::Call { name, args } => {
            if matches!(
                name.as_str(),
                "INDIRECT" | "OFFSET" | "RAND" | "RANDBETWEEN" | "NOW" | "TODAY"
            ) {
                *is_dynamic = true;
            }
            for a in args {
                collect_ast_precedents(
                    a,
                    wb,
                    sheet_idx,
                    origin,
                    visiting_names,
                    depth + 1,
                    out_cells,
                    out_ranges,
                    is_dynamic,
                );
            }
        }
        Expr::ArrayLiteral(rows) => {
            for row in rows {
                for item in row {
                    collect_ast_precedents(
                        item,
                        wb,
                        sheet_idx,
                        origin,
                        visiting_names,
                        depth + 1,
                        out_cells,
                        out_ranges,
                        is_dynamic,
                    );
                }
            }
        }
        Expr::Name(name) => {
            let found = wb
                .defined_names
                .iter()
                .find(|dn| {
                    dn.local_sheet_id == Some(sheet_idx) && dn.name.eq_ignore_ascii_case(name)
                })
                .or_else(|| {
                    wb.defined_names.iter().find(|dn| {
                        dn.local_sheet_id.is_none() && dn.name.eq_ignore_ascii_case(name)
                    })
                });
            if let Some(dn) = found {
                let dn_key = (dn.local_sheet_id, dn.name.to_ascii_uppercase());
                if visiting_names.insert(dn_key.clone()) {
                    let trimmed = dn.expr.trim().trim_start_matches('=');
                    if let Ok(tokens) = tokenize(trimmed) {
                        let mut parser = Parser::new(tokens);
                        if let Ok(dn_ast) = parser.parse_expr() {
                            collect_ast_precedents(
                                &dn_ast,
                                wb,
                                sheet_idx,
                                origin,
                                visiting_names,
                                depth + 1,
                                out_cells,
                                out_ranges,
                                is_dynamic,
                            );
                        }
                    }
                    visiting_names.remove(&dn_key);
                }
            }
        }
        Expr::Literal(_) => {}
    }
}

/// Build a cross-sheet [`DependencyGraph`] indexing every formula cell in `wb`.
pub fn build_dependency_graph(wb: &Workbook) -> DependencyGraph {
    let mut graph = DependencyGraph::default();
    for (si, ws) in wb.sheets.iter().enumerate() {
        for (coord, rec) in ws.cells.iter() {
            let Some(ref f) = rec.formula else {
                continue;
            };
            let trimmed = f.expr.trim().trim_start_matches('=');
            let Ok(tokens) = tokenize(trimmed) else {
                continue;
            };
            let mut parser = Parser::new(tokens);
            let Ok(ast) = parser.parse_expr() else {
                continue;
            };
            let dep_key = (si, coord.row, coord.col);
            let mut cells = Vec::new();
            let mut ranges = Vec::new();
            let mut visiting_names = HashSet::new();
            let mut is_dynamic = false;
            collect_ast_precedents(
                &ast,
                wb,
                si,
                coord,
                &mut visiting_names,
                0,
                &mut cells,
                &mut ranges,
                &mut is_dynamic,
            );
            if is_dynamic && !graph.always_recalc.contains(&dep_key) {
                graph.always_recalc.push(dep_key);
            }
            for p in cells {
                let entry = graph.dependents.entry(p).or_default();
                if !entry.contains(&dep_key) {
                    entry.push(dep_key);
                }
            }
            for (rsi, r) in ranges {
                graph.range_dependents.push((rsi, r, dep_key));
            }
        }
    }
    graph
}

/// Clear any previously spilled cells owned by `(si, origin)` so shrinking/re-evaluated dynamic
/// arrays neither leave stale values nor self-collide with `#SPILL!`.
fn clear_owned_spills(wb: &mut Workbook, origins: &[(usize, CellCoord)]) -> Vec<SheetCellKey> {
    let mut cleared_keys = Vec::new();
    for &(si, coord) in origins {
        if let Some(ws) = wb.sheets.get_mut(si)
            && let Some(prev_targets) = ws.spill_owners.remove(&(coord.row, coord.col))
        {
            for (sr, sc) in prev_targets {
                let should_remove = ws
                    .cells
                    .get(sr, sc)
                    .is_some_and(|rec| rec.formula.is_none());
                if should_remove {
                    ws.cells.remove(sr, sc);
                    cleared_keys.push((si, sr, sc));
                }
            }
        }
    }
    cleared_keys
}

/// Write evaluated formula results (including spill-safe dynamic arrays) back into `wb`.
/// Returns `(spilled_keys, array_origins)` where `spilled_keys` are all newly written spill cells.
fn write_formula_results(
    wb: &mut Workbook,
    results: Vec<(usize, CellCoord, FormulaValue)>,
    also_update_cached: bool,
) -> (Vec<SheetCellKey>, HashSet<(usize, u32, u32)>) {
    let mut spilled_keys: Vec<SheetCellKey> = Vec::new();
    let mut array_origins: HashSet<(usize, u32, u32)> = HashSet::new();

    for (si, coord, val) in results {
        let Some(ws) = wb.sheets.get_mut(si) else {
            continue;
        };
        if let FormulaValue::Array(ref rows) = val {
            let is_multi_cell = rows.len() > 1 || rows.first().is_some_and(|r| r.len() > 1);
            let cse_range = ws
                .cells
                .get(coord.row, coord.col)
                .and_then(|rec| rec.formula.as_ref())
                .and_then(|f| match f.kind {
                    FormulaKind::Array { range } => range,
                    _ => None,
                });

            if is_multi_cell {
                array_origins.insert((si, coord.row, coord.col));
                let mut blocked = false;
                'check: for (dr, row) in rows.iter().enumerate() {
                    for dc in 0..row.len() {
                        if dr == 0 && dc == 0 {
                            continue;
                        }
                        let tr = coord.row.checked_add(dr as u32);
                        let tc = coord.col.checked_add(dc as u32);
                        let (Some(tr), Some(tc)) = (tr, tc) else {
                            blocked = true;
                            break 'check;
                        };
                        if tr >= 1_048_576 || tc >= 16_384 {
                            blocked = true;
                            break 'check;
                        }
                        if cse_range.is_some_and(|r| r.contains(CellCoord::new(tr, tc))) {
                            continue;
                        }
                        if ws
                            .cells
                            .get_val_fast(tr, tc)
                            .is_some_and(|c| !c.is_effectively_empty())
                        {
                            blocked = true;
                            break 'check;
                        }
                    }
                }

                if blocked {
                    let err = CellRawValue::Error("#SPILL!".to_string());
                    if let Some(rec) = ws.cells.get_mut(coord.row, coord.col)
                        && let Some(ref mut f) = rec.formula
                    {
                        f.evaluated_value = Some(err.clone());
                        if also_update_cached {
                            f.cached_value = Some(err);
                        }
                    }
                    continue;
                }
            }

            let top_left = rows
                .first()
                .and_then(|r| r.first())
                .map_or(CellRawValue::Empty, FormulaValue::to_cell_raw);
            if let Some(rec) = ws.cells.get_mut(coord.row, coord.col)
                && let Some(ref mut f) = rec.formula
            {
                f.evaluated_value = Some(top_left.clone());
                if also_update_cached {
                    f.cached_value = Some(top_left);
                }
            }

            let mut owned: Vec<(u32, u32)> = Vec::new();
            for (dr, row) in rows.iter().enumerate() {
                for (dc, cell_val) in row.iter().enumerate() {
                    if dr == 0 && dc == 0 {
                        continue;
                    }
                    let tr = coord.row + (dr as u32);
                    let tc = coord.col + (dc as u32);
                    let raw = cell_val.to_cell_raw();
                    ws.cells.insert(
                        tr,
                        tc,
                        CellRecord {
                            style_id: 0,
                            raw_value: raw,
                            formula: None,
                            display_text: String::new(),
                        },
                    );
                    owned.push((tr, tc));
                    spilled_keys.push((si, tr, tc));
                }
            }
            if !owned.is_empty() {
                ws.spill_owners.insert((coord.row, coord.col), owned);
            }
        } else if let Some(rec) = ws.cells.get_mut(coord.row, coord.col)
            && let Some(ref mut f) = rec.formula
        {
            let raw = val.to_cell_raw();
            f.evaluated_value = Some(raw.clone());
            if also_update_cached {
                f.cached_value = Some(raw);
            }
        }
    }

    (spilled_keys, array_origins)
}

/// Incrementally recalculate only the formula cells transitively dependent on `dirty_cells`.
/// Unrelated formulas retain their existing cached/evaluated values untouched.
/// Properly tracks dynamic-array spill ownership and clears stale spilled cells.
/// Returns the number of dependent formula cells recalculated.
pub fn recalculate_dirty(
    wb: &mut Workbook,
    graph: &DependencyGraph,
    dirty_cells: &[SheetCellKey],
) -> usize {
    let affected = graph.affected_cells(dirty_cells);
    if affected.is_empty() {
        return 0;
    }

    let origin_coords: Vec<(usize, CellCoord)> = affected
        .iter()
        .map(|&(si, row, col)| (si, CellCoord::new(row, col)))
        .collect();
    let cleared_spills = clear_owned_spills(wb, &origin_coords);

    // Clear stale evaluated/cached values on affected dependents so EvalContext recomputes them fresh.
    for &(si, row, col) in &affected {
        if let Some(ws) = wb.sheets.get_mut(si)
            && let Some(rec) = ws.cells.get_mut(row, col)
            && let Some(ref mut f) = rec.formula
        {
            f.evaluated_value = None;
            f.cached_value = None;
        }
    }

    let mut results: Vec<(usize, CellCoord, FormulaValue)> = Vec::with_capacity(affected.len());
    {
        let mut ctx = EvalContext::new(wb, false);
        for &(si, row, col) in &affected {
            let coord = CellCoord::new(row, col);
            let val = ctx.eval_cell(si, coord);
            results.push((si, coord, val));
        }
    }

    let (spilled_keys, array_origins) = write_formula_results(wb, results, true);

    // If any dynamic array spilled or cleared spill cells, also refresh formulas depending on those cells.
    let mut extra_affected: Vec<SheetCellKey> = Vec::new();
    if !spilled_keys.is_empty() || !cleared_spills.is_empty() {
        let mut spill_dirty = spilled_keys.clone();
        spill_dirty.extend_from_slice(&cleared_spills);
        for dep in graph.affected_cells(&spill_dirty) {
            if !array_origins.contains(&dep) && !extra_affected.contains(&dep) {
                extra_affected.push(dep);
            }
        }
        if !extra_affected.is_empty() {
            for &(si, row, col) in &extra_affected {
                if let Some(ws) = wb.sheets.get_mut(si)
                    && let Some(rec) = ws.cells.get_mut(row, col)
                    && let Some(ref mut f) = rec.formula
                {
                    f.evaluated_value = None;
                    f.cached_value = None;
                }
            }
            let mut second_results = Vec::with_capacity(extra_affected.len());
            {
                let mut ctx = EvalContext::new(wb, false);
                for &(si, row, col) in &extra_affected {
                    let coord = CellCoord::new(row, col);
                    second_results.push((si, coord, ctx.eval_cell(si, coord)));
                }
            }
            let _ = write_formula_results(wb, second_results, true);
        }
    }

    let date1904 = wb.date1904;
    let num_fmts = wb.styles.num_fmts.clone();
    let cell_xfs = wb.styles.cell_xfs.clone();
    let shared_strings = wb.shared_strings.clone();

    let mut updated_keys: Vec<SheetCellKey> = affected.clone();
    for k in extra_affected {
        if !updated_keys.contains(&k) {
            updated_keys.push(k);
        }
    }
    let updated_count = updated_keys.len();
    for k in spilled_keys {
        if !updated_keys.contains(&k) {
            updated_keys.push(k);
        }
    }

    for (si, row, col) in updated_keys {
        if let Some(ws) = wb.sheets.get_mut(si)
            && let Some(rec) = ws.cells.get_mut(row, col)
        {
            let num_fmt_id = cell_xfs
                .get(rec.style_id as usize)
                .map(|xf| xf.num_fmt_id)
                .unwrap_or(0);
            let eff = rec.effective_value();
            rec.display_text = if matches!(eff, CellRawValue::Empty) {
                String::new()
            } else {
                format_cell_value(eff, num_fmt_id, &num_fmts, &shared_strings, date1904).text
            };
        }
    }
    updated_count
}

/// When `recalc_all == false`, formulas that already have a cached value retain it while
/// formulas with `cached_value == None` are computed (never defaulted to `0.0`).
/// When `recalc_all == true`, all formulas are re-evaluated from scratch.
/// Supports structured table calculated-column autofill, dynamic array spill (`#SPILL!`),
/// and refreshes `CellRecord.display_text` via `numfmt`.
pub fn evaluate_workbook(wb: &mut Workbook, recalc_all: bool) {
    let _ = autofill_table_calculated_columns(wb);
    let mut targets: Vec<(usize, CellCoord)> = Vec::new();
    for (si, ws) in wb.sheets.iter().enumerate() {
        for (coord, rec) in ws.cells.iter() {
            if let Some(ref f) = rec.formula
                && (recalc_all || f.cached_value.is_none())
            {
                targets.push((si, coord));
            }
        }
    }

    // Clear previously owned dynamic-array spills for targets being recomputed so re-evaluation
    // never collides with its own prior spill or leaves stale cells behind when shrinking.
    let _ = clear_owned_spills(wb, &targets);

    let mut results: Vec<(usize, CellCoord, FormulaValue)> = Vec::with_capacity(targets.len());
    if wb.calc_iterate && !targets.is_empty() {
        let max_iters = wb.calc_iterate_count.clamp(1, 1000);
        let delta_tol = if wb.calc_iterate_delta > 0.0 && wb.calc_iterate_delta.is_finite() {
            wb.calc_iterate_delta
        } else {
            0.001
        };
        let mut iter_vals: HashMap<(usize, u32, u32), FormulaValue> =
            HashMap::with_capacity(targets.len());
        // Seed iterative cells from existing cached values (or 0.0 when empty)
        for &(si, coord) in &targets {
            let init = wb
                .sheets
                .get(si)
                .and_then(|ws| ws.cells.get(coord.row, coord.col))
                .and_then(|rec| rec.formula.as_ref())
                .and_then(|f| f.cached_value.as_ref())
                .map(|cv| match cv {
                    CellRawValue::Number(n) => FormulaValue::Number(*n),
                    CellRawValue::Bool(b) => FormulaValue::Bool(*b),
                    CellRawValue::InlineString(s) => FormulaValue::Text(s.clone()),
                    CellRawValue::Error(e) => FormulaValue::Error(e.clone()),
                    _ => FormulaValue::Number(0.0),
                })
                .unwrap_or(FormulaValue::Number(0.0));
            iter_vals.insert((si, coord.row, coord.col), init);
        }

        for _ in 0..max_iters {
            let mut max_delta = 0.0_f64;
            let mut changed_non_num = false;
            for &(si, coord) in &targets {
                let key = (si, coord.row, coord.col);
                let old_val = iter_vals.get(&key).cloned().unwrap_or(FormulaValue::Empty);
                let new_val = {
                    let mut ctx = EvalContext::new(wb, recalc_all);
                    ctx.iter_prev = Some(iter_vals.clone());
                    let expr_str = wb
                        .sheets
                        .get(si)
                        .and_then(|ws| ws.cells.get(coord.row, coord.col))
                        .and_then(|rec| rec.formula.as_ref())
                        .map(|f| f.expr.clone())
                        .unwrap_or_default();
                    ctx.visiting.insert(key);
                    let v = ctx.eval_expr_str(si, coord, &expr_str);
                    ctx.visiting.remove(&key);
                    v
                };
                match (&old_val, &new_val) {
                    (FormulaValue::Number(a), FormulaValue::Number(b)) => {
                        let d = (a - b).abs();
                        if d > max_delta {
                            max_delta = d;
                        }
                    }
                    _ if old_val != new_val => {
                        changed_non_num = true;
                    }
                    _ => {}
                }
                iter_vals.insert(key, new_val);
            }
            if !changed_non_num && max_delta <= delta_tol {
                break;
            }
        }
        for &(si, coord) in &targets {
            let v = iter_vals
                .remove(&(si, coord.row, coord.col))
                .unwrap_or(FormulaValue::Empty);
            results.push((si, coord, v));
        }
    } else {
        let mut ctx = EvalContext::new(wb, recalc_all);
        for (si, coord) in &targets {
            let val = ctx.eval_cell(*si, *coord);
            results.push((*si, *coord, val));
        }
    }

    let (spilled_keys, array_origins) = write_formula_results(wb, results, false);
    let spilled_any = !spilled_keys.is_empty();

    // If any dynamic array spilled new cells, re-evaluate non-array formulas once so
    // formulas referencing spilled ranges (e.g. `=SUM(B1:B5)`) observe the spilled values.
    if spilled_any {
        let mut second_pass: Vec<(usize, CellCoord, FormulaValue)> = Vec::new();
        {
            let mut ctx = EvalContext::new(wb, true);
            for &(si, coord) in &targets {
                if array_origins.contains(&(si, coord.row, coord.col)) {
                    continue;
                }
                let val = ctx.eval_cell(si, coord);
                if wb.calc_iterate && matches!(val, FormulaValue::Error(ref e) if e == "#CYCLE!") {
                    continue;
                }
                second_pass.push((si, coord, val));
            }
        }
        for (si, coord, val) in second_pass {
            if let Some(ws) = wb.sheets.get_mut(si)
                && let Some(rec) = ws.cells.get_mut(coord.row, coord.col)
                && let Some(ref mut f) = rec.formula
            {
                f.evaluated_value = Some(val.to_cell_raw());
            }
        }
    }

    refresh_display_texts(wb);
}

/// Recompute `display_text` for cells in every worksheet using `numfmt`.
/// Allocation-light: borrows style/shared-string tables without cloning and skips
/// non-formula cells that already have formatted display text.
pub fn refresh_display_texts(wb: &mut Workbook) {
    let date1904 = wb.date1904;
    let num_fmts = &wb.styles.num_fmts;
    let cell_xfs = &wb.styles.cell_xfs;
    let shared_strings = &wb.shared_strings;

    for ws in &mut wb.sheets {
        for (_, row_map) in ws.cells.rows_iter_mut() {
            for rec in row_map.values_mut() {
                if rec.formula.is_none() && !rec.display_text.is_empty() {
                    continue;
                }
                let num_fmt_id = cell_xfs
                    .get(rec.style_id as usize)
                    .map(|xf| xf.num_fmt_id)
                    .unwrap_or(0);
                let eff = rec.effective_value();
                if matches!(eff, CellRawValue::Empty) {
                    rec.display_text.clear();
                    continue;
                }
                rec.display_text =
                    format_cell_value(eff, num_fmt_id, num_fmts, shared_strings, date1904).text;
            }
        }
    }
}

/// Re-export helper for external diagnostics (formats column letters).
pub fn column_label(col: u32) -> String {
    col_to_letters(col)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod m3_tests {
    use super::*;
    use crate::model::{FormulaCell, RowMeta, Worksheet};

    fn make_sheet(name: &str, id: u32) -> Worksheet {
        Worksheet {
            name: name.to_string(),
            sheet_id: id,
            ..Worksheet::default()
        }
    }

    fn set_num(ws: &mut Worksheet, r: u32, c: u32, v: f64) {
        ws.cells.insert(
            r,
            c,
            CellRecord {
                style_id: 0,
                raw_value: CellRawValue::Number(v),
                formula: None,
                display_text: String::new(),
            },
        );
    }

    fn set_str(ws: &mut Worksheet, r: u32, c: u32, s: &str) {
        ws.cells.insert(
            r,
            c,
            CellRecord {
                style_id: 0,
                raw_value: CellRawValue::InlineString(s.to_string()),
                formula: None,
                display_text: String::new(),
            },
        );
    }

    fn set_formula(ws: &mut Worksheet, r: u32, c: u32, expr: &str) {
        ws.cells.insert(
            r,
            c,
            CellRecord {
                style_id: 0,
                raw_value: CellRawValue::Empty,
                formula: Some(FormulaCell {
                    expr: expr.to_string(),
                    kind: FormulaKind::Normal,
                    cached_value: None,
                    evaluated_value: None,
                }),
                display_text: String::new(),
            },
        );
    }

    fn approx_eq(val: FormulaValue, expected: f64, tol: f64) {
        match val {
            FormulaValue::Number(n) => {
                assert!(
                    (n - expected).abs() <= tol,
                    "expected {expected} +- {tol}, got {n}"
                );
            }
            other => panic!("expected Number({expected}), got {other:?}"),
        }
    }

    #[test]
    fn test_3d_cross_sheet_ranges_and_structured_table_refs() {
        let mut wb = Workbook::default();
        for (i, name) in ["Sheet1", "Sheet2", "Sheet3", "Q 1", "Q 2"]
            .iter()
            .enumerate()
        {
            let mut ws = make_sheet(name, (i + 1) as u32);
            set_num(&mut ws, 0, 0, ((i + 1) * 10) as f64); // A1: 10, 20, 30, 40, 50
            set_num(&mut ws, 1, 0, ((i + 1) * 100) as f64); // A2: 100, 200, 300, 400, 500
            wb.sheets.push(ws);
        }
        let o = CellCoord::new(5, 5);
        assert_eq!(
            eval_expression(&wb, 0, o, "=SUM(Sheet1:Sheet3!A1)"),
            FormulaValue::Number(60.0)
        );
        assert_eq!(
            eval_expression(&wb, 0, o, "=SUM(Sheet1:Sheet3!A1:A2)"),
            FormulaValue::Number(660.0)
        );
        assert_eq!(
            eval_expression(&wb, 0, o, "=AVERAGE('Q 1:Q 2'!A1)"),
            FormulaValue::Number(45.0)
        );

        // Structured table references
        let ws0 = &mut wb.sheets[0];
        set_str(ws0, 0, 2, "Region");
        set_str(ws0, 0, 3, "Sales");
        set_str(ws0, 1, 2, "East");
        set_num(ws0, 1, 3, 120.0);
        set_str(ws0, 2, 2, "West");
        set_num(ws0, 2, 3, 80.0);
        set_str(ws0, 3, 2, "East");
        set_num(ws0, 3, 3, 200.0);

        assert_eq!(
            eval_expression(&wb, 0, CellCoord::new(1, 4), "=SUM(Orders[Sales])"),
            FormulaValue::Number(400.0)
        );
        assert_eq!(
            eval_expression(
                &wb,
                0,
                CellCoord::new(1, 4),
                "=SUMIF(Orders[Region], \"East\", Orders[Sales])"
            ),
            FormulaValue::Number(320.0)
        );
        assert_eq!(
            eval_expression(&wb, 0, CellCoord::new(2, 4), "=Orders[@Sales]*2"),
            FormulaValue::Number(160.0)
        );
    }

    #[test]
    fn test_dynamic_array_spill_and_spill_error() {
        let mut wb = Workbook::default();
        let mut ws = make_sheet("Spill", 1);
        // A1: =SEQUENCE(3, 2, 10, 5) -> spills into A1:B3
        set_formula(&mut ws, 0, 0, "=SEQUENCE(3, 2, 10, 5)");
        // D1: references spilled cells!
        set_formula(&mut ws, 0, 3, "=SUM(A1:B3)");

        // Blocked spill at A6: =SEQUENCE(3) with blocker at A7
        set_formula(&mut ws, 5, 0, "=SEQUENCE(3)");
        set_str(&mut ws, 6, 0, "BLOCKER");

        // TEXTSPLIT dynamic array spill at E1
        set_formula(&mut ws, 0, 4, "=TEXTSPLIT(\"a,b;c,d\", \",\", \";\")");

        wb.sheets.push(ws);
        evaluate_workbook(&mut wb, true);

        let ws = &wb.sheets[0];
        // Verify A1:B3 values: 10,15 / 20,25 / 30,35
        assert_eq!(
            ws.cells.get(0, 0).unwrap().effective_value(),
            &CellRawValue::Number(10.0)
        );
        assert_eq!(
            ws.cells.get(0, 1).unwrap().effective_value(),
            &CellRawValue::Number(15.0)
        );
        assert_eq!(
            ws.cells.get(2, 1).unwrap().effective_value(),
            &CellRawValue::Number(35.0)
        );
        // D1 summed the spilled range: 10+15+20+25+30+35 = 135
        assert_eq!(
            ws.cells.get(0, 3).unwrap().effective_value(),
            &CellRawValue::Number(135.0)
        );
        // Blocked spill produces #SPILL! at A6 and preserves BLOCKER at A7
        assert_eq!(
            ws.cells.get(5, 0).unwrap().effective_value(),
            &CellRawValue::Error("#SPILL!".to_string())
        );
        assert_eq!(
            ws.cells.get(6, 0).unwrap().effective_value(),
            &CellRawValue::InlineString("BLOCKER".to_string())
        );
        // TEXTSPLIT spilled into E1:F2
        assert_eq!(
            ws.cells.get(1, 5).unwrap().effective_value(),
            &CellRawValue::InlineString("d".to_string())
        );
    }

    #[test]
    fn test_subtotal_hidden_rows_and_aggregate() {
        let mut wb = Workbook::default();
        let mut ws = make_sheet("Sub", 1);
        set_num(&mut ws, 0, 0, 10.0);
        set_num(&mut ws, 1, 0, 20.0); // row 1 hidden!
        set_num(&mut ws, 2, 0, 30.0);
        set_num(&mut ws, 3, 0, 40.0);
        ws.row_meta.insert(
            1,
            RowMeta {
                hidden: true,
                ..RowMeta::default()
            },
        );
        // Nested SUBTOTAL in A5
        set_formula(&mut ws, 4, 0, "=SUBTOTAL(9, A1:A4)");
        // Error cell in B1
        set_formula(&mut ws, 0, 1, "=1/0");
        set_num(&mut ws, 1, 1, 5.0);
        set_num(&mut ws, 2, 1, 15.0);
        wb.sheets.push(ws);

        let o = CellCoord::new(10, 0);
        // SUBTOTAL(9) includes hidden rows: 10+20+30+40 = 100
        assert_eq!(
            eval_expression(&wb, 0, o, "=SUBTOTAL(9, A1:A4)"),
            FormulaValue::Number(100.0)
        );
        // SUBTOTAL(109) skips hidden row 1 (20): 10+30+40 = 80
        assert_eq!(
            eval_expression(&wb, 0, o, "=SUBTOTAL(109, A1:A4)"),
            FormulaValue::Number(80.0)
        );
        // SUBTOTAL(101) average skipping hidden: (10+30+40)/3
        approx_eq(
            eval_expression(&wb, 0, o, "=SUBTOTAL(101, A1:A4)"),
            80.0 / 3.0,
            1e-9,
        );
        // Nested SUBTOTAL in A5 is ignored by outer SUBTOTAL(9, A1:A5) -> still 100
        assert_eq!(
            eval_expression(&wb, 0, o, "=SUBTOTAL(9, A1:A5)"),
            FormulaValue::Number(100.0)
        );
        // AGGREGATE(9, 6, B1:B3): SUM ignoring errors -> 20
        assert_eq!(
            eval_expression(&wb, 0, o, "=AGGREGATE(9, 6, B1:B3)"),
            FormulaValue::Number(20.0)
        );
        // AGGREGATE(9, 7, B1:B3): SUM ignoring hidden rows & errors -> 15
        assert_eq!(
            eval_expression(&wb, 0, o, "=AGGREGATE(9, 7, B1:B3)"),
            FormulaValue::Number(15.0)
        );
        // AGGREGATE(14, 5, A1:A4, 1): LARGE skipping hidden -> 40
        assert_eq!(
            eval_expression(&wb, 0, o, "=AGGREGATE(14, 5, A1:A4, 1)"),
            FormulaValue::Number(40.0)
        );
    }

    #[test]
    fn test_lookup_ref_and_dynamic_array_functions() {
        let mut wb = Workbook::default();
        let mut ws = make_sheet("Ref", 1);
        for r in 0..4u32 {
            set_num(&mut ws, r, 0, ((r + 1) * 10) as f64); // A1:A4 = 10,20,30,40
            set_str(&mut ws, r, 1, &format!("Item{}", r + 1)); // B1:B4 = Item1..Item4
        }
        set_formula(&mut ws, 0, 2, "A1+A2");
        wb.sheets.push(ws);

        let o = CellCoord::new(5, 2);
        let ev = |e: &str| eval_expression(&wb, 0, o, e);

        // OFFSET & INDIRECT
        assert_eq!(
            ev("=SUM(OFFSET(A1, 1, 0, 2, 1))"),
            FormulaValue::Number(50.0)
        );
        assert_eq!(ev("=INDIRECT(\"B3\")"), FormulaValue::Text("Item3".into()));
        assert_eq!(ev("=SUM(INDIRECT(\"A1:A3\"))"), FormulaValue::Number(60.0));
        assert_eq!(ev("=INDIRECT(\"R2C1\", FALSE)"), FormulaValue::Number(20.0));

        // LOOKUP, XMATCH, CHOOSE, ADDRESS, ROWS, COLUMNS, TRANSPOSE, HYPERLINK, FORMULATEXT, AREAS
        assert_eq!(
            ev("=LOOKUP(25, A1:A4, B1:B4)"),
            FormulaValue::Text("Item2".into())
        );
        assert_eq!(
            ev("=_xlfn.XMATCH(\"Item3\", B1:B4)"),
            FormulaValue::Number(3.0)
        );
        assert_eq!(
            ev("=CHOOSE(2, \"Red\", \"Green\", \"Blue\")"),
            FormulaValue::Text("Green".into())
        );
        assert_eq!(
            ev("=ADDRESS(2, 3, 1, TRUE, \"My Sheet\")"),
            FormulaValue::Text("'My Sheet'!$C$2".into())
        );
        assert_eq!(ev("=ROWS(A1:B4)"), FormulaValue::Number(4.0));
        assert_eq!(ev("=COLUMNS(A1:B4)"), FormulaValue::Number(2.0));
        assert_eq!(
            ev("=INDEX(TRANSPOSE(A1:B2), 2, 1)"),
            FormulaValue::Text("Item1".into())
        );
        assert_eq!(
            ev("=HYPERLINK(\"https://example.com\", \"Link\")"),
            FormulaValue::Text("Link".into())
        );
        assert_eq!(ev("=FORMULATEXT(C1)"), FormulaValue::Text("=A1+A2".into()));
        assert_eq!(ev("=AREAS(A1:B4)"), FormulaValue::Number(1.0));

        // VLOOKUP wildcard exact match + _xlfn._xlws. prefix stripping
        assert_eq!(
            ev("=VLOOKUP(\"*3\", B1:B4, 1, FALSE)"),
            FormulaValue::Text("Item3".into())
        );
        assert_eq!(
            ev("=INDEX(_xlfn._xlws.SORTBY(B1:B4, A1:A4, -1), 1, 1)"),
            FormulaValue::Text("Item4".into())
        );

        // LET & SUMPRODUCT with array boolean coercion
        assert_eq!(ev("=LET(x, 5, y, x*3, x+y)"), FormulaValue::Number(20.0));
        assert_eq!(
            ev("=SUMPRODUCT(--(A1:A4>=20), A1:A4)"),
            FormulaValue::Number(90.0)
        );
    }

    #[test]
    fn test_math_trig_statistical_logical_text_date_financial_120_plus() {
        let mut wb = Workbook::default();
        let mut ws = make_sheet("All", 1);
        for (i, &v) in [10.0, 20.0, 20.0, 30.0, 40.0].iter().enumerate() {
            set_num(&mut ws, i as u32, 0, v); // A1:A5
            set_num(&mut ws, i as u32, 1, v * 2.0 + 5.0); // B1:B5 = 25,45,45,65,85
        }
        wb.sheets.push(ws);
        let o = CellCoord::new(10, 0);
        let ev = |e: &str| eval_expression(&wb, 0, o, e);

        // Math & Trig
        assert_eq!(ev("=PRODUCT(2, 3, 4)"), FormulaValue::Number(24.0));
        assert_eq!(ev("=SUMSQ(3, 4)"), FormulaValue::Number(25.0));
        assert_eq!(ev("=SIGN(-9)"), FormulaValue::Number(-1.0));
        assert_eq!(ev("=ROUNDUP(2.561, 2)"), FormulaValue::Number(2.57));
        assert_eq!(ev("=ROUNDDOWN(2.569, 2)"), FormulaValue::Number(2.56));
        assert_eq!(ev("=TRUNC(-3.7)"), FormulaValue::Number(-3.0));
        assert_eq!(ev("=QUOTIENT(7, 2)"), FormulaValue::Number(3.0));
        assert_eq!(ev("=POWER(2, 10)"), FormulaValue::Number(1024.0));
        assert_eq!(ev("=SQRT(81)"), FormulaValue::Number(9.0));
        assert_eq!(ev("=CEILING(2.5, 1)"), FormulaValue::Number(3.0));
        assert_eq!(ev("=CEILING.MATH(-5.5, 2, 1)"), FormulaValue::Number(-6.0));
        assert_eq!(ev("=FLOOR(2.5, 1)"), FormulaValue::Number(2.0));
        assert_eq!(ev("=FLOOR.MATH(-5.5, 2, 1)"), FormulaValue::Number(-4.0));
        assert_eq!(ev("=MROUND(10, 3)"), FormulaValue::Number(9.0));
        assert_eq!(ev("=EVEN(3)"), FormulaValue::Number(4.0));
        assert_eq!(ev("=ODD(2)"), FormulaValue::Number(3.0));
        approx_eq(ev("=SIN(PI()/2)"), 1.0, 1e-12);
        approx_eq(ev("=COS(0)"), 1.0, 1e-12);
        approx_eq(ev("=TAN(PI()/4)"), 1.0, 1e-12);
        approx_eq(ev("=DEGREES(ASIN(1))"), 90.0, 1e-12);
        approx_eq(ev("=DEGREES(ACOS(0))"), 90.0, 1e-12);
        approx_eq(ev("=DEGREES(ATAN(1))"), 45.0, 1e-12);
        approx_eq(ev("=DEGREES(ATAN2(1, 1))"), 45.0, 1e-12);
        approx_eq(ev("=RADIANS(180)"), std::f64::consts::PI, 1e-12);
        approx_eq(ev("=LN(EXP(3))"), 3.0, 1e-12);
        approx_eq(ev("=LOG(8, 2)"), 3.0, 1e-12);
        approx_eq(ev("=LOG10(1000)"), 3.0, 1e-12);
        assert_eq!(ev("=FACT(5)"), FormulaValue::Number(120.0));
        assert_eq!(ev("=COMBIN(5, 2)"), FormulaValue::Number(10.0));
        assert_eq!(ev("=PERMUT(5, 2)"), FormulaValue::Number(20.0));
        assert_eq!(ev("=GCD(24, 36, 60)"), FormulaValue::Number(12.0));
        assert_eq!(ev("=LCM(4, 6, 8)"), FormulaValue::Number(24.0));
        assert!(matches!(ev("=RAND()"), FormulaValue::Number(n) if (0.0..1.0).contains(&n)));
        assert!(
            matches!(ev("=RANDBETWEEN(5, 10)"), FormulaValue::Number(n) if (5.0..=10.0).contains(&n))
        );
        assert_eq!(ev("=ROMAN(2026)"), FormulaValue::Text("MMXXVI".into()));
        assert_eq!(ev("=ARABIC(\"MMXXVI\")"), FormulaValue::Number(2026.0));
        assert_eq!(ev("=BASE(255, 16, 4)"), FormulaValue::Text("00FF".into()));
        assert_eq!(ev("=DECIMAL(\"FF\", 16)"), FormulaValue::Number(255.0));
        // MMULT & MINVERSE: A * A^-1 = I
        approx_eq(
            ev("=INDEX(MMULT({4,7;2,6}, MINVERSE({4,7;2,6})), 1, 1)"),
            1.0,
            1e-10,
        );
        approx_eq(
            ev("=INDEX(MMULT({4,7;2,6}, MINVERSE({4,7;2,6})), 1, 2)"),
            0.0,
            1e-10,
        );

        // Statistical
        assert_eq!(
            ev("=AVERAGEA(10, \"text\", TRUE)"),
            FormulaValue::Number(11.0 / 3.0)
        );
        assert_eq!(
            ev("=AVERAGEIF(A1:A5, \">=20\")"),
            FormulaValue::Number(27.5)
        );
        assert_eq!(
            ev("=AVERAGEIFS(B1:B5, A1:A5, \">=20\")"),
            FormulaValue::Number(60.0)
        );
        assert_eq!(ev("=COUNTBLANK(C1:C3)"), FormulaValue::Number(3.0));
        assert_eq!(ev("=MINA(10, \"text\", TRUE)"), FormulaValue::Number(0.0));
        assert_eq!(ev("=MAXA(-5, \"text\", TRUE)"), FormulaValue::Number(1.0));
        assert_eq!(
            ev("=MINIFS(B1:B5, A1:A5, \">20\")"),
            FormulaValue::Number(65.0)
        );
        assert_eq!(
            ev("=MAXIFS(B1:B5, A1:A5, \"<=20\")"),
            FormulaValue::Number(45.0)
        );
        assert_eq!(ev("=MEDIAN(A1:A5)"), FormulaValue::Number(20.0));
        assert_eq!(ev("=MODE.SNGL(A1:A5)"), FormulaValue::Number(20.0));
        approx_eq(ev("=VAR.P(A1:A5)"), 104.0, 1e-9);
        approx_eq(ev("=VAR.S(A1:A5)"), 130.0, 1e-9);
        approx_eq(ev("=STDEV.P(A1:A5)"), 104.0_f64.sqrt(), 1e-9);
        approx_eq(ev("=STDEV.S(A1:A5)"), 130.0_f64.sqrt(), 1e-9);
        assert_eq!(ev("=RANK(20, A1:A5)"), FormulaValue::Number(3.0));
        assert_eq!(ev("=RANK.EQ(20, A1:A5, 1)"), FormulaValue::Number(2.0));
        assert_eq!(ev("=RANK.AVG(20, A1:A5)"), FormulaValue::Number(3.5));
        assert_eq!(ev("=LARGE(A1:A5, 2)"), FormulaValue::Number(30.0));
        assert_eq!(ev("=SMALL(A1:A5, 2)"), FormulaValue::Number(20.0));
        assert_eq!(
            ev("=PERCENTILE.INC(A1:A5, 0.5)"),
            FormulaValue::Number(20.0)
        );
        assert_eq!(
            ev("=PERCENTILE.EXC({1,2,3,4,5}, 0.5)"),
            FormulaValue::Number(3.0)
        );
        assert_eq!(ev("=QUARTILE.INC(A1:A5, 3)"), FormulaValue::Number(30.0));
        assert_eq!(ev("=PERCENTRANK(A1:A5, 30)"), FormulaValue::Number(0.75));
        approx_eq(ev("=CORREL(A1:A5, B1:B5)"), 1.0, 1e-12);
        approx_eq(ev("=COVARIANCE.P(A1:A5, B1:B5)"), 208.0, 1e-9);
        approx_eq(ev("=COVARIANCE.S(A1:A5, B1:B5)"), 260.0, 1e-9);
        approx_eq(ev("=SLOPE(B1:B5, A1:A5)"), 2.0, 1e-12);
        approx_eq(ev("=INTERCEPT(B1:B5, A1:A5)"), 5.0, 1e-12);
        approx_eq(ev("=FORECAST.LINEAR(50, B1:B5, A1:A5)"), 105.0, 1e-12);
        approx_eq(ev("=AVEDEV(2, 4, 6)"), 4.0 / 3.0, 1e-12);
        approx_eq(ev("=DEVSQ(2, 4, 6)"), 8.0, 1e-12);
        approx_eq(ev("=GEOMEAN(4, 9)"), 6.0, 1e-12);
        approx_eq(ev("=HARMEAN(2, 6)"), 3.0, 1e-12);
        approx_eq(ev("=TRIMMEAN({1,2,3,4,100}, 0.4)"), 3.0, 1e-12);
        approx_eq(ev("=NORM.S.DIST(0, TRUE)"), 0.5, 1e-6);
        approx_eq(ev("=NORM.DIST(1.96, 0, 1, TRUE)"), 0.9750021, 1e-5);

        // Logical & Info
        assert_eq!(
            ev("=SWITCH(2, 1, \"A\", 2, \"B\", \"Other\")"),
            FormulaValue::Text("B".into())
        );
        assert_eq!(ev("=XOR(TRUE, FALSE, FALSE)"), FormulaValue::Bool(true));
        assert_eq!(ev("=XOR(TRUE, TRUE)"), FormulaValue::Bool(false));
        assert_eq!(
            ev("=IFNA(NA(), \"fallback\")"),
            FormulaValue::Text("fallback".into())
        );
        assert_eq!(ev("=ISERR(NA())"), FormulaValue::Bool(false));
        assert_eq!(ev("=ISERR(1/0)"), FormulaValue::Bool(true));
        assert_eq!(ev("=ISNA(NA())"), FormulaValue::Bool(true));
        assert_eq!(ev("=ISLOGICAL(TRUE())"), FormulaValue::Bool(true));
        assert_eq!(ev("=ISNUMBER(42)"), FormulaValue::Bool(true));
        assert_eq!(ev("=ISTEXT(\"hi\")"), FormulaValue::Bool(true));
        assert_eq!(ev("=ISNONTEXT(42)"), FormulaValue::Bool(true));
        assert_eq!(ev("=ISEVEN(4)"), FormulaValue::Bool(true));
        assert_eq!(ev("=ISODD(5)"), FormulaValue::Bool(true));
        assert_eq!(ev("=ERROR.TYPE(1/0)"), FormulaValue::Number(2.0));
        assert_eq!(ev("=TYPE(\"abc\")"), FormulaValue::Number(2.0));
        assert_eq!(ev("=N(TRUE)"), FormulaValue::Number(1.0));
        assert_eq!(ev("=T(123)"), FormulaValue::Text(String::new()));

        // Text
        assert_eq!(
            ev("=TEXTJOIN(\"-\", TRUE, \"A\", \"\", \"B\", \"C\")"),
            FormulaValue::Text("A-B-C".into())
        );
        assert_eq!(ev("=LENB(\"A中\")"), FormulaValue::Number(3.0));
        assert_eq!(
            ev("=PROPER(\"hello world\")"),
            FormulaValue::Text("Hello World".into())
        );
        assert_eq!(
            ev("=SUBSTITUTE(\"a-b-a\", \"a\", \"x\", 2)"),
            FormulaValue::Text("a-b-x".into())
        );
        assert_eq!(
            ev("=REPLACE(\"abcdef\", 2, 3, \"XY\")"),
            FormulaValue::Text("aXYef".into())
        );
        assert_eq!(
            ev("=FIND(\"World\", \"Hello World\")"),
            FormulaValue::Number(7.0)
        );
        assert_eq!(
            ev("=SEARCH(\"w*d\", \"Hello World\")"),
            FormulaValue::Number(7.0)
        );
        assert_eq!(ev("=REPT(\"ab\", 3)"), FormulaValue::Text("ababab".into()));
        assert_eq!(ev("=VALUE(\"$1,234.50\")"), FormulaValue::Number(1234.5));
        assert_eq!(
            ev("=NUMBERVALUE(\"1.234,50\", \",\", \".\")"),
            FormulaValue::Number(1234.5)
        );
        assert_eq!(ev("=EXACT(\"Abc\", \"abc\")"), FormulaValue::Bool(false));
        assert_eq!(ev("=CHAR(65)"), FormulaValue::Text("A".into()));
        assert_eq!(ev("=CODE(\"A\")"), FormulaValue::Number(65.0));
        assert_eq!(ev("=UNICODE(\"中\")"), FormulaValue::Number(0x4E2D as f64));
        assert_eq!(ev("=UNICHAR(20013)"), FormulaValue::Text("中".into()));
        assert_eq!(
            ev("=FIXED(1234.567, 1)"),
            FormulaValue::Text("1,234.6".into())
        );
        assert_eq!(
            ev("=DOLLAR(-1234.5, 2)"),
            FormulaValue::Text("($1,234.50)".into())
        );
        assert_eq!(
            ev("=TEXTBEFORE(\"a-b-c\", \"-\", 2)"),
            FormulaValue::Text("a-b".into())
        );
        assert_eq!(
            ev("=TEXTAFTER(\"a-b-c\", \"-\", -1)"),
            FormulaValue::Text("c".into())
        );
        assert_eq!(
            ev("=DISPIMG(\"ID_12345\", 1)"),
            FormulaValue::Text(String::new())
        );

        // Date / Time
        assert_eq!(ev("=HOUR(TIME(14, 30, 45))"), FormulaValue::Number(14.0));
        assert_eq!(ev("=MINUTE(TIME(14, 30, 45))"), FormulaValue::Number(30.0));
        assert_eq!(ev("=SECOND(TIME(14, 30, 45))"), FormulaValue::Number(45.0));
        assert!(matches!(ev("=TODAY()"), FormulaValue::Number(n) if n > 40_000.0));
        assert!(matches!(ev("=NOW()"), FormulaValue::Number(n) if n > 40_000.0));
        assert_eq!(
            ev("=WEEKDAY(DATE(2026, 3, 15), 1)"),
            FormulaValue::Number(1.0)
        ); // Sunday
        assert_eq!(
            ev("=WEEKDAY(DATE(2026, 3, 15), 2)"),
            FormulaValue::Number(7.0)
        );
        assert_eq!(
            ev("=ISOWEEKNUM(DATE(2026, 1, 1))"),
            FormulaValue::Number(1.0)
        );
        assert_eq!(
            ev("=WEEKNUM(DATE(2026, 1, 8), 1)"),
            FormulaValue::Number(2.0)
        );
        assert_eq!(
            ev("=DATEDIF(DATE(2020, 1, 15), DATE(2026, 3, 20), \"Y\")"),
            FormulaValue::Number(6.0)
        );
        assert_eq!(
            ev("=DATEDIF(DATE(2020, 1, 15), DATE(2026, 3, 20), \"YM\")"),
            FormulaValue::Number(2.0)
        );
        assert_eq!(
            ev("=DATEDIF(DATE(2020, 1, 15), DATE(2026, 3, 20), \"MD\")"),
            FormulaValue::Number(5.0)
        );
        assert_eq!(
            ev("=DAYS(DATE(2026, 3, 20), DATE(2026, 3, 15))"),
            FormulaValue::Number(5.0)
        );
        assert_eq!(
            ev("=DAYS360(DATE(2026, 1, 1), DATE(2026, 7, 1))"),
            FormulaValue::Number(180.0)
        );
        assert_eq!(
            ev("=DAY(EDATE(DATE(2026, 1, 31), 1))"),
            FormulaValue::Number(28.0)
        );
        assert_eq!(
            ev("=DAY(EOMONTH(DATE(2024, 1, 15), 1))"),
            FormulaValue::Number(29.0)
        );
        // WORKDAY: Fri 2026-03-13 + 1 workday -> Mon 2026-03-16
        assert_eq!(
            ev("=DAY(WORKDAY(DATE(2026, 3, 13), 1))"),
            FormulaValue::Number(16.0)
        );
        // NETWORKDAYS: Mon 2026-03-09 .. Fri 2026-03-13 = 5, minus 1 holiday = 4
        assert_eq!(
            ev("=NETWORKDAYS(DATE(2026, 3, 9), DATE(2026, 3, 13), DATE(2026, 3, 11))"),
            FormulaValue::Number(4.0)
        );
        approx_eq(
            ev("=YEARFRAC(DATE(2026, 1, 1), DATE(2026, 7, 1), 0)"),
            0.5,
            1e-9,
        );
        assert_eq!(
            ev("=YEAR(DATEVALUE(\"2026-03-15\"))"),
            FormulaValue::Number(2026.0)
        );
        approx_eq(ev("=TIMEVALUE(\"12:00:00\")"), 0.5, 1e-9);

        // Financial
        approx_eq(ev("=PMT(0.08/12, 10, 10000)"), -1037.032089, 1e-4);
        approx_eq(ev("=FV(0.06/12, 10, -200, -500, 1)"), 2581.403374, 1e-4);
        approx_eq(ev("=PV(0.08/12, 240, 500)"), -59777.14585, 1e-2);
        approx_eq(ev("=NPV(0.1, -10000, 3000, 4200, 6800)"), 1188.443412, 1e-4);
        approx_eq(
            ev("=IRR({-70000, 12000, 15000, 18000, 21000, 26000})"),
            0.086630948,
            1e-5,
        );
        approx_eq(
            ev("=NPER(0.12/12, -100, -1000, 10000, 1)"),
            59.67386567,
            1e-4,
        );
        approx_eq(ev("=RATE(48, -200, 8000)*12"), 0.09241767, 1e-4);
        approx_eq(ev("=IPMT(0.1/12, 1, 36, 8000)"), -66.666667, 1e-4);
        approx_eq(ev("=PPMT(0.1/12, 1, 36, 8000)"), -191.47083, 1e-4);
        assert_eq!(ev("=SLN(30000, 7500, 10)"), FormulaValue::Number(2250.0));
        approx_eq(ev("=DB(1000000, 100000, 6, 1, 7)"), 186083.33, 1e-1);
        approx_eq(ev("=DDB(2400, 300, 10, 1, 2)"), 480.0, 1e-6);
        approx_eq(ev("=EFFECT(0.0525, 4)"), 0.05354267, 1e-6);
        approx_eq(ev("=NOMINAL(0.05354267, 4)"), 0.0525, 1e-5);
    }

    #[test]
    fn test_modern_excel_365_shaping_text_stat_financial() {
        let mut wb = Workbook::default();
        let mut ws = Worksheet {
            name: "Sheet1".to_string(),
            sheet_id: 1,
            ..Worksheet::default()
        };
        // A1:B2 = [[10, 20], [30, 40]]
        let vals = [
            (0, 0, 10.0),
            (0, 1, 20.0),
            (1, 0, 30.0),
            (1, 1, 40.0),
            // A4:B4 = [[50, 60]]
            (3, 0, 50.0),
            (3, 1, 60.0),
            // D2:E3 surrounded by blanks in C1:F4 for TRIMRANGE
            (1, 3, 1.0),
            (1, 4, 2.0),
            (2, 3, 3.0),
            (2, 4, 4.0),
        ];
        for (r, c, v) in vals {
            ws.cells.insert(
                r,
                c,
                CellRecord {
                    style_id: 0,
                    raw_value: CellRawValue::Number(v),
                    formula: None,
                    display_text: crate::numfmt::format_general(v),
                },
            );
        }
        wb.sheets.push(ws);

        let ev = |expr: &str| eval_expression(&wb, 0, CellCoord::new(10, 0), expr);
        let approx_eq = |v: FormulaValue, expected: f64, tol: f64| match v {
            FormulaValue::Number(n) => assert!(
                (n - expected).abs() <= tol,
                "expected {expected} ± {tol}, got {n}"
            ),
            other => panic!("expected Number({expected}), got {other:?}"),
        };

        // VSTACK & HSTACK (including _xlfn. prefix & #N/A padding)
        assert_eq!(
            ev("=_xlfn.VSTACK(A1:B2, A4:B4)"),
            FormulaValue::Array(vec![
                vec![FormulaValue::Number(10.0), FormulaValue::Number(20.0)],
                vec![FormulaValue::Number(30.0), FormulaValue::Number(40.0)],
                vec![FormulaValue::Number(50.0), FormulaValue::Number(60.0)],
            ])
        );
        assert_eq!(
            ev("=HSTACK(A1:B2, A4:A4)"),
            FormulaValue::Array(vec![
                vec![
                    FormulaValue::Number(10.0),
                    FormulaValue::Number(20.0),
                    FormulaValue::Number(50.0)
                ],
                vec![
                    FormulaValue::Number(30.0),
                    FormulaValue::Number(40.0),
                    FormulaValue::Error("#N/A".to_string())
                ],
            ])
        );

        // TOCOL & TOROW (row-major, col-major, ignore blanks)
        assert_eq!(
            ev("=_xlfn.TOCOL(A1:B2)"),
            FormulaValue::Array(vec![
                vec![FormulaValue::Number(10.0)],
                vec![FormulaValue::Number(20.0)],
                vec![FormulaValue::Number(30.0)],
                vec![FormulaValue::Number(40.0)],
            ])
        );
        assert_eq!(
            ev("=TOROW(A1:B2, 0, TRUE)"),
            FormulaValue::Array(vec![vec![
                FormulaValue::Number(10.0),
                FormulaValue::Number(30.0),
                FormulaValue::Number(20.0),
                FormulaValue::Number(40.0),
            ]])
        );
        assert_eq!(
            ev("=TOROW(A1:A4, 1)"),
            FormulaValue::Array(vec![vec![
                FormulaValue::Number(10.0),
                FormulaValue::Number(30.0),
                FormulaValue::Number(50.0),
            ]])
        );

        // TAKE & DROP (positive & negative row/col counts)
        assert_eq!(
            ev("=TAKE(VSTACK(A1:B2, A4:B4), -2, 1)"),
            FormulaValue::Array(vec![
                vec![FormulaValue::Number(30.0)],
                vec![FormulaValue::Number(50.0)],
            ])
        );
        assert_eq!(
            ev("=DROP(VSTACK(A1:B2, A4:B4), 1, -1)"),
            FormulaValue::Array(vec![
                vec![FormulaValue::Number(30.0)],
                vec![FormulaValue::Number(50.0)],
            ])
        );

        // CHOOSEROWS & CHOOSECOLS (positive & negative 1-based indices)
        assert_eq!(
            ev("=CHOOSEROWS(VSTACK(A1:B2, A4:B4), 3, 1)"),
            FormulaValue::Array(vec![
                vec![FormulaValue::Number(50.0), FormulaValue::Number(60.0)],
                vec![FormulaValue::Number(10.0), FormulaValue::Number(20.0)],
            ])
        );
        assert_eq!(
            ev("=CHOOSECOLS(A1:B2, -1, 1)"),
            FormulaValue::Array(vec![
                vec![FormulaValue::Number(20.0), FormulaValue::Number(10.0)],
                vec![FormulaValue::Number(40.0), FormulaValue::Number(30.0)],
            ])
        );

        // WRAPROWS & WRAPCOLS
        assert_eq!(
            ev("=WRAPROWS({1,2,3,4,5}, 2, 0)"),
            FormulaValue::Array(vec![
                vec![FormulaValue::Number(1.0), FormulaValue::Number(2.0)],
                vec![FormulaValue::Number(3.0), FormulaValue::Number(4.0)],
                vec![FormulaValue::Number(5.0), FormulaValue::Number(0.0)],
            ])
        );
        assert_eq!(
            ev("=WRAPCOLS({1,2,3,4,5}, 2, \"-\")"),
            FormulaValue::Array(vec![
                vec![
                    FormulaValue::Number(1.0),
                    FormulaValue::Number(3.0),
                    FormulaValue::Number(5.0)
                ],
                vec![
                    FormulaValue::Number(2.0),
                    FormulaValue::Number(4.0),
                    FormulaValue::Text("-".to_string())
                ],
            ])
        );

        // EXPAND & TRIMRANGE
        assert_eq!(
            ev("=EXPAND(A1:B2, 3, 3, 0)"),
            FormulaValue::Array(vec![
                vec![
                    FormulaValue::Number(10.0),
                    FormulaValue::Number(20.0),
                    FormulaValue::Number(0.0)
                ],
                vec![
                    FormulaValue::Number(30.0),
                    FormulaValue::Number(40.0),
                    FormulaValue::Number(0.0)
                ],
                vec![
                    FormulaValue::Number(0.0),
                    FormulaValue::Number(0.0),
                    FormulaValue::Number(0.0)
                ],
            ])
        );
        assert_eq!(
            ev("=_xlfn.TRIMRANGE(C1:F4)"),
            FormulaValue::Array(vec![
                vec![FormulaValue::Number(1.0), FormulaValue::Number(2.0)],
                vec![FormulaValue::Number(3.0), FormulaValue::Number(4.0)],
            ])
        );

        // FREQUENCY & PERCENTOF
        assert_eq!(
            ev("=FREQUENCY({79,85,78,85,50,81,95,88,97}, {70,79,89})"),
            FormulaValue::Array(vec![
                vec![FormulaValue::Number(1.0)],
                vec![FormulaValue::Number(2.0)],
                vec![FormulaValue::Number(4.0)],
                vec![FormulaValue::Number(2.0)],
            ])
        );
        approx_eq(ev("=_xlfn.PERCENTOF(A1:B1, A1:B2)"), 0.3, 1e-12);

        // VALUETOTEXT & ARRAYTOTEXT
        assert_eq!(
            ev("=VALUETOTEXT(\"Hello\", 0)"),
            FormulaValue::Text("Hello".to_string())
        );
        assert_eq!(
            ev("=VALUETOTEXT(\"Hello\", 1)"),
            FormulaValue::Text("\"Hello\"".to_string())
        );
        assert_eq!(
            ev("=ARRAYTOTEXT(A1:B2, 0)"),
            FormulaValue::Text("10, 20, 30, 40".to_string())
        );
        assert_eq!(
            ev("=ARRAYTOTEXT({1,\"a\";TRUE,4}, 1)"),
            FormulaValue::Text("{1,\"a\";TRUE,4}".to_string())
        );

        // XNPV & XIRR (Microsoft Excel official documentation test case!)
        // Values: -10000, 2750, 4250, 3250, 2750
        // Dates: 2008-01-01, 2008-03-01, 2008-10-30, 2009-02-15, 2009-04-01
        // Expected XNPV(0.09, ...) = 2086.647602..., XIRR(...) = 0.3733625335...
        let xnpv_formula =
            "=XNPV(0.09, {-10000, 2750, 4250, 3250, 2750}, {39448, 39508, 39751, 39859, 39904})";
        approx_eq(ev(xnpv_formula), 2086.647602, 1e-4);
        let xirr_formula =
            "=XIRR({-10000, 2750, 4250, 3250, 2750}, {39448, 39508, 39751, 39859, 39904})";
        approx_eq(ev(xirr_formula), 0.37336253, 1e-5);
    }

    #[test]
    fn test_v060_financial_and_statistical_formulas() {
        let wb = Workbook {
            sheets: vec![Worksheet {
                name: "StatFin".to_string(),
                ..Worksheet::default()
            }],
            ..Workbook::default()
        };
        let ev = |formula: &str| eval_expression(&wb, 0, CellCoord::new(0, 0), formula);
        let approx_eq = |actual: FormulaValue, expected: f64, tol: f64| match actual {
            FormulaValue::Number(v) => assert!(
                (v - expected).abs() <= tol,
                "expected {expected} ± {tol}, got {v}"
            ),
            other => panic!("expected Number({expected}), got {other:?}"),
        };

        // MIRR (Microsoft official docs: -120000, 39000, 30000, 21000, 37000, 46000; 10%, 12% => 0.12609413)
        approx_eq(
            ev("=MIRR({-120000,39000,30000,21000,37000,46000}, 0.10, 0.12)"),
            0.12609413,
            1e-6,
        );
        // SYD, FVSCHEDULE, ISPMT
        approx_eq(ev("=SYD(30000, 7500, 10, 1)"), 4090.909091, 1e-4);
        approx_eq(ev("=FVSCHEDULE(1, {0.09, 0.11, 0.10})"), 1.33089, 1e-5);
        approx_eq(ev("=ISPMT(0.1/12, 1, 36, 8000000)"), -64814.8148, 1e-2);
        // CUMIPMT & CUMPRINC (Microsoft official docs: 9%/12, 30*12, 125000, 13, 24, 0)
        approx_eq(
            ev("=CUMIPMT(0.09/12, 360, 125000, 13, 24, 0)"),
            -11135.2321,
            1e-2,
        );
        approx_eq(
            ev("=CUMPRINC(0.09/12, 360, 125000, 13, 24, 0)"),
            -934.1071,
            1e-2,
        );

        // PEARSON, RSQ, STEYX (Microsoft official docs dataset)
        approx_eq(ev("=PEARSON({9,7,5,3,1}, {10,6,1,5,3})"), 0.6993786, 1e-6);
        approx_eq(
            ev("=RSQ({2,3,9,1,8,7,5}, {6,5,11,7,5,4,4})"),
            0.05795019,
            1e-6,
        );
        approx_eq(
            ev("=STEYX({2,3,9,1,8,7,5}, {6,5,11,7,5,4,4})"),
            3.30571895,
            1e-6,
        );

        // SKEW, SKEW.P, KURT (Microsoft official docs datasets)
        approx_eq(ev("=SKEW(3,4,5,2,3,4,5,6,4,7)"), 0.35954307, 1e-6);
        approx_eq(ev("=SKEW.P(3,4,5,2,3,4,5,6,4,7)"), 0.30319334, 1e-6);
        approx_eq(ev("=KURT(3,4,5,2,3,4,5,6,4,7)"), -0.15179964, 1e-6);

        // FISHER, FISHERINV, STANDARDIZE, NORM.S.INV, NORM.INV, CONFIDENCE.NORM
        approx_eq(ev("=FISHER(0.75)"), 0.97295507, 1e-6);
        approx_eq(ev("=FISHERINV(0.97295507)"), 0.75, 1e-6);
        approx_eq(ev("=STANDARDIZE(42, 40, 1.5)"), 1.33333333, 1e-6);
        approx_eq(ev("=NORM.S.INV(0.975)"), 1.95996398, 1e-6);
        approx_eq(ev("=NORM.INV(0.908789, 40, 1.5)"), 42.0, 1e-3);
        approx_eq(ev("=CONFIDENCE.NORM(0.05, 2.5, 50)"), 0.69295191, 1e-5);
    }

    #[test]
    fn test_dependency_graph_incremental_recalc_and_table_autofill() {
        use crate::model::{CellRange, FormulaCell, Worksheet, WorksheetTable};

        let mut s1 = Worksheet {
            name: "Inputs".to_string(),
            sheet_id: 1,
            ..Worksheet::default()
        };
        // Structured table Sales in A1:C4 (row 0 = header, rows 1..=3 = Qty, Price, Total=[@Qty]*[@Price])
        let mut calc_cols = HashMap::new();
        calc_cols.insert(2, "Sales[@Qty]*Sales[@Price]".to_string());
        s1.tables.push(WorksheetTable {
            name: "Sales".to_string(),
            display_name: "Sales".to_string(),
            range: CellRange {
                start: CellCoord::new(0, 0),
                end: CellCoord::new(3, 2),
            },
            header_row_count: 1,
            totals_row_count: 0,
            columns: vec!["Qty".into(), "Price".into(), "Total".into()],
            calculated_column_formulas: calc_cols,
            style_info: None,
        });
        let put_num = |ws: &mut Worksheet, r: u32, c: u32, v: f64| {
            ws.cells.insert(
                r,
                c,
                CellRecord {
                    style_id: 0,
                    raw_value: CellRawValue::Number(v),
                    formula: None,
                    display_text: format!("{v}"),
                },
            );
        };
        put_num(&mut s1, 1, 0, 2.0);
        put_num(&mut s1, 1, 1, 50.0);
        put_num(&mut s1, 2, 0, 3.0);
        put_num(&mut s1, 2, 1, 40.0);
        put_num(&mut s1, 3, 0, 5.0);
        put_num(&mut s1, 3, 1, 10.0);

        let mut s2 = Worksheet {
            name: "Summary".to_string(),
            sheet_id: 2,
            ..Worksheet::default()
        };
        // Cross-sheet formula referencing Inputs!C2:C4 (table Total column) + unrelated cell B1
        s2.cells.insert(
            0,
            0,
            CellRecord {
                style_id: 0,
                raw_value: CellRawValue::Empty,
                formula: Some(FormulaCell {
                    expr: "SUM(Inputs!C2:C4)".to_string(),
                    kind: FormulaKind::Normal,
                    cached_value: None,
                    evaluated_value: None,
                }),
                display_text: String::new(),
            },
        );
        s2.cells.insert(
            0,
            1,
            CellRecord {
                style_id: 0,
                raw_value: CellRawValue::Empty,
                formula: Some(FormulaCell {
                    expr: "100+23".to_string(),
                    kind: FormulaKind::Normal,
                    cached_value: Some(CellRawValue::Number(999.0)),
                    evaluated_value: Some(CellRawValue::Number(999.0)),
                }),
                display_text: "999".to_string(),
            },
        );

        let mut wb = Workbook {
            sheets: vec![s1, s2],
            ..Workbook::default()
        };

        // 1. Autofill populates all 3 body rows of Total column & evaluate_workbook computes them
        let filled = autofill_table_calculated_columns(&mut wb);
        assert_eq!(filled, 3, "must autofill 3 calculated-column rows");
        evaluate_workbook(&mut wb, false);
        assert_eq!(wb.sheets[0].cells.get(1, 2).unwrap().display_text, "100");
        assert_eq!(wb.sheets[0].cells.get(2, 2).unwrap().display_text, "120");
        assert_eq!(wb.sheets[0].cells.get(3, 2).unwrap().display_text, "50");
        assert_eq!(wb.sheets[1].cells.get(0, 0).unwrap().display_text, "270");

        // 2. Build dependency graph, mutate Inputs!A2 (row 1, col 0) from 2 -> 10, and incrementally recalc
        let graph = build_dependency_graph(&wb);
        wb.sheets[0].cells.get_mut(1, 0).unwrap().raw_value = CellRawValue::Number(10.0);
        let recalced = recalculate_dirty(&mut wb, &graph, &[(0, 1, 0)]);
        assert_eq!(
            recalced, 2,
            "only Inputs!C2 and Summary!A1 should recalculate"
        );
        assert_eq!(wb.sheets[0].cells.get(1, 2).unwrap().display_text, "500");
        assert_eq!(wb.sheets[1].cells.get(0, 0).unwrap().display_text, "670");
        // Unrelated Summary!B1 keeps its cached 999 untouched!
        assert_eq!(wb.sheets[1].cells.get(0, 1).unwrap().display_text, "999");
    }

    #[test]
    fn regression_codex_p0_compact_50k_defined_name_indirect_spill_table_depth_and_bounds() {
        // 1. P0 #3: >50,000 compact cells evaluate accurately (never silently 0)
        let mut ws_big = make_sheet("Big", 1);
        for r in 0..50_005u32 {
            ws_big
                .cells
                .insert_compact(r, 0, 0, CellRawValue::Number(1.0));
        }
        set_formula(&mut ws_big, 0, 1, "=SUM(A1:A50005)");
        let mut wb_big = Workbook {
            sheets: vec![ws_big],
            ..Workbook::default()
        };
        evaluate_workbook(&mut wb_big, true);
        assert_eq!(
            wb_big.sheets[0].cells.get(0, 1).unwrap().effective_value(),
            &CellRawValue::Number(50_005.0)
        );

        // 2. P0 #4: Incremental recalc updates DefinedName & INDIRECT dependents
        let mut ws_inc = make_sheet("Sheet1", 1);
        set_num(&mut ws_inc, 0, 0, 10.0); // A1
        set_formula(&mut ws_inc, 0, 1, "=TaxBase*2"); // B1 via DefinedName
        set_formula(&mut ws_inc, 0, 2, "=INDIRECT(\"A1\")+5"); // C1 via INDIRECT
        let mut wb_inc = Workbook {
            sheets: vec![ws_inc],
            defined_names: vec![crate::model::DefinedName {
                name: "TaxBase".to_string(),
                local_sheet_id: None,
                expr: "Sheet1!$A$1".to_string(),
            }],
            ..Workbook::default()
        };
        evaluate_workbook(&mut wb_inc, true);
        assert_eq!(wb_inc.sheets[0].cells.get(0, 1).unwrap().display_text, "20");
        assert_eq!(wb_inc.sheets[0].cells.get(0, 2).unwrap().display_text, "15");
        let graph = build_dependency_graph(&wb_inc);
        wb_inc.sheets[0].cells.get_mut(0, 0).unwrap().raw_value = CellRawValue::Number(30.0);
        recalculate_dirty(&mut wb_inc, &graph, &[(0, 0, 0)]);
        assert_eq!(wb_inc.sheets[0].cells.get(0, 1).unwrap().display_text, "60");
        assert_eq!(wb_inc.sheets[0].cells.get(0, 2).unwrap().display_text, "35");

        // 3. P0 #5: Dynamic array repeated eval & shrink clears stale spill cells without #SPILL!
        let mut ws_sp = make_sheet("Spill", 1);
        set_num(&mut ws_sp, 0, 0, 3.0); // A1 = count
        set_formula(&mut ws_sp, 0, 1, "=SEQUENCE(A1)"); // B1 spills B1:B3
        set_formula(&mut ws_sp, 0, 2, "=SUM(B1:B5)"); // C1 sums spilled area
        let mut wb_sp = Workbook {
            sheets: vec![ws_sp],
            ..Workbook::default()
        };
        evaluate_workbook(&mut wb_sp, true);
        assert_eq!(wb_sp.sheets[0].cells.get(2, 1).unwrap().display_text, "3");
        assert_eq!(wb_sp.sheets[0].cells.get(0, 2).unwrap().display_text, "6");
        // Re-evaluate twice — must NOT self-collide with #SPILL!
        evaluate_workbook(&mut wb_sp, true);
        assert_eq!(wb_sp.sheets[0].cells.get(0, 1).unwrap().display_text, "1");
        assert_eq!(wb_sp.sheets[0].cells.get(2, 1).unwrap().display_text, "3");
        // Shrink A1 from 3 -> 2 via incremental recalc: B3 must be cleared and C1 must update to 3!
        let sp_graph = build_dependency_graph(&wb_sp);
        wb_sp.sheets[0].cells.get_mut(0, 0).unwrap().raw_value = CellRawValue::Number(2.0);
        recalculate_dirty(&mut wb_sp, &sp_graph, &[(0, 0, 0)]);
        assert_eq!(wb_sp.sheets[0].cells.get(1, 1).unwrap().display_text, "2");
        assert!(
            wb_sp.sheets[0].cells.get(2, 1).is_none(),
            "stale spilled cell B3 must be cleared when array shrinks"
        );
        assert_eq!(wb_sp.sheets[0].cells.get(0, 2).unwrap().display_text, "3");

        // 4. P0 #6: Table calculatedColumnFormula preserves manual override & shifts relative A1 refs
        let mut ws_tbl = make_sheet("Tbl", 1);
        set_str(&mut ws_tbl, 0, 0, "A");
        set_str(&mut ws_tbl, 0, 1, "B");
        set_str(&mut ws_tbl, 0, 2, "Total");
        set_num(&mut ws_tbl, 1, 0, 2.0);
        set_num(&mut ws_tbl, 1, 1, 10.0);
        set_num(&mut ws_tbl, 2, 0, 3.0);
        set_num(&mut ws_tbl, 2, 1, 20.0);
        set_num(&mut ws_tbl, 2, 2, 777.0); // Manual override on row 2 Total!
        set_num(&mut ws_tbl, 3, 0, 4.0);
        set_num(&mut ws_tbl, 3, 1, 30.0);
        let mut calc = HashMap::new();
        calc.insert(2usize, "A2*B2+$A$2".to_string());
        ws_tbl.tables.push(crate::model::WorksheetTable {
            name: "T1".to_string(),
            display_name: "T1".to_string(),
            range: CellRange::new(CellCoord::new(0, 0), CellCoord::new(3, 2)),
            header_row_count: 1,
            totals_row_count: 0,
            columns: vec!["A".to_string(), "B".to_string(), "Total".to_string()],
            calculated_column_formulas: calc,
            style_info: None,
        });
        let mut wb_tbl = Workbook {
            sheets: vec![ws_tbl],
            ..Workbook::default()
        };
        let filled = autofill_table_calculated_columns(&mut wb_tbl);
        assert_eq!(filled, 2, "must skip row 2 manual override");
        evaluate_workbook(&mut wb_tbl, false);
        assert_eq!(wb_tbl.sheets[0].cells.get(1, 2).unwrap().display_text, "22"); // 2*10 + 2
        assert_eq!(
            wb_tbl.sheets[0].cells.get(2, 2).unwrap().display_text,
            "777",
            "manual override must be preserved"
        );
        assert_eq!(
            wb_tbl.sheets[0].cells.get(3, 2).unwrap().display_text,
            "122",
            "relative A1 refs must shift to A4*B4+$A$2 = 4*30 + 2"
        );
        // Structured ref bracket column name like `[@Q1]` must not be shifted
        assert_eq!(shift_formula_refs("T1[@Q1]+A2", 2, 0), "T1[@Q1]+A4");

        // 5. P0 #9 & #10: Deeply nested formula, cyclic defined names & huge range return errors safely
        let mut wb_sec = Workbook {
            sheets: vec![make_sheet("Sec", 1)],
            defined_names: vec![
                crate::model::DefinedName {
                    name: "CycleA".to_string(),
                    local_sheet_id: None,
                    expr: "CycleB+1".to_string(),
                },
                crate::model::DefinedName {
                    name: "CycleB".to_string(),
                    local_sheet_id: None,
                    expr: "CycleA+1".to_string(),
                },
            ],
            ..Workbook::default()
        };
        let deep = format!("={}1{}", "(".repeat(200), ")".repeat(200));
        assert!(matches!(
            eval_expression(&wb_sec, 0, CellCoord::new(0, 0), &deep),
            FormulaValue::Error(_)
        ));
        assert!(matches!(
            eval_expression(&wb_sec, 0, CellCoord::new(0, 0), "=CycleA"),
            FormulaValue::Error(_)
        ));
        assert!(matches!(
            eval_expression(&wb_sec, 0, CellCoord::new(0, 0), "=SUM(A1:XFD1048576)"),
            FormulaValue::Error(_)
        ));
        // Out-of-bounds A1 coordinates rejected cleanly
        assert!(parse_cell_ref("A1048577").is_none());
        assert!(parse_cell_ref("XFE1").is_none());
        // Huge merge cell does not freeze or OOM SheetGridLayout
        wb_sec.sheets[0].merge_cells.push(CellRange::new(
            CellCoord::new(0, 0),
            CellCoord::new(1_048_575, 16_383),
        ));
        let mut fonts = oxpage_font::FontManager::new_empty();
        let _grid = crate::layout::SheetGridLayout::build(
            &wb_sec,
            0,
            &crate::layout::ColumnWidthConfig::default(),
            &mut fonts,
        );
    }
}

//! Data-gated (skips without `SS2_DATA_DIR`): what the reader makes of the level scripts against
//! what was written (roadmap T09-866). Every program is stored twice, as the tree a runtime
//! executes and as the source text the editor showed (`docs/re/wld-macro.md`), so the text says
//! whether [`ss2_sim::wld_macro`] reads the tree right. This test has a small parser of the text
//! of its own, writes both programs in one plain form, a line for each statement, and compares.
//!
//! None of the install's 1053 programs differs. The text has two digits behind the point, so a
//! number is compared that far. When one does differ the test names it; the lines themselves are
//! the game's own content and must stay out of the repository: `SS2_SHOW_SCRIPT_DIFF=<file>`
//! writes them there.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use ss2_meta::Value;
use ss2_sim::wld_macro::*;
use ss2_vfs::{EntryKind, Vfs, VfsPath};

// ---------------------------------------------------------------------------------------------
// The text, taken apart
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Word(String),
    Text(String),
    Int(i64),
    Float(f64),
    Sign(&'static str),
}

const SIGNS: [&str; 20] = [
    "<=", ">=", "==", "!=", "{", "}", "(", ")", ",", ".", ";", "=", "<", ">", "+", "-", "*", "/",
    "?", "!",
];

fn tokens(text: &str) -> Result<Vec<Token>, String> {
    let c: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    'next: while i < c.len() {
        if c[i].is_whitespace() {
            i += 1;
        } else if c[i] == '/' && c.get(i + 1) == Some(&'/') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
        } else if c[i] == '"' {
            let start = i + 1;
            i = start;
            while i < c.len() && c[i] != '"' {
                i += if c[i] == '\\' { 2 } else { 1 };
            }
            out.push(Token::Text(c[start..i.min(c.len())].iter().collect()));
            i += 1;
        } else if c[i].is_ascii_digit() {
            let start = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            let number: String = c[start..i].iter().collect();
            out.push(if number.contains('.') {
                Token::Float(number.parse().map_err(|_| format!("number {number}"))?)
            } else {
                Token::Int(number.parse().map_err(|_| format!("number {number}"))?)
            });
        } else if c[i].is_alphanumeric() || c[i] == '_' {
            let start = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            out.push(Token::Word(c[start..i].iter().collect()));
        } else {
            for sign in SIGNS {
                if sign
                    .chars()
                    .enumerate()
                    .all(|(k, s)| c.get(i + k) == Some(&s))
                {
                    out.push(Token::Sign(sign));
                    i += sign.len();
                    continue 'next;
                }
            }
            return Err(format!("unexpected character {:?}", c[i]));
        }
    }
    Ok(out)
}

/// An expression of the text: which kind it is, is only known once it is read.
#[derive(Clone, Debug)]
enum Expr {
    Bool(BoolExpr),
    Obj(ObjExpr),
    /// `Object.Name` without brackets: an event.
    Member(ObjExpr, String),
}

struct Parser {
    t: Vec<Token>,
    at: usize,
    /// The text ended inside a block.
    ended: bool,
}

type Parsed<T> = Result<T, String>;

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.t.get(self.at)
    }
    fn is_word(&self, ahead: usize, word: &str) -> bool {
        matches!(self.t.get(self.at + ahead), Some(Token::Word(w)) if w.eq_ignore_ascii_case(word))
    }
    fn is_sign(&self, ahead: usize, sign: &str) -> bool {
        matches!(self.t.get(self.at + ahead), Some(Token::Sign(s)) if *s == sign)
    }
    fn word(&mut self, word: &str) -> bool {
        let yes = self.is_word(0, word);
        self.at += usize::from(yes);
        yes
    }
    fn sign(&mut self, sign: &str) -> bool {
        let yes = self.is_sign(0, sign);
        self.at += usize::from(yes);
        yes
    }
    fn wrong<T>(&self, wanted: &str) -> Parsed<T> {
        let from = self.at.saturating_sub(6);
        let to = (self.at + 4).min(self.t.len());
        Err(format!(
            "wanted {wanted} at token {} after {:?}",
            self.at,
            &self.t[from..to]
        ))
    }
    fn need(&mut self, sign: &str) -> Parsed<()> {
        if self.sign(sign) {
            Ok(())
        } else {
            self.wrong(sign)
        }
    }
    fn name(&mut self) -> Parsed<String> {
        match self.peek() {
            Some(Token::Word(w)) => {
                let w = w.clone();
                self.at += 1;
                Ok(w)
            }
            _ => self.wrong("a name"),
        }
    }

    fn program(&mut self) -> Parsed<MacroProgram> {
        let mut functions = Vec::new();
        while self.peek().is_some() {
            if !self.word("Macro") {
                return self.wrong("Macro");
            }
            let name = self.name()?;
            let class = if self.sign("?") {
                String::new()
            } else {
                self.name()?
            };
            let (body, handlers) = self.block()?;
            functions.push(MacroFunction {
                name,
                class,
                body,
                handlers,
            });
        }
        Ok(MacroProgram { functions })
    }

    /// `{ … }`.
    fn plain_block(&mut self) -> Parsed<MacroBlock> {
        self.need("{")?;
        let mut statements = Vec::new();
        while !self.sign("}") {
            // Three programs of the install end without their last bracket: the editor put its
            // placeholder there.
            if self.peek().is_none() && !self.ended {
                self.ended = true;
                statements.push(MacroStatement::Error);
            }
            if self.peek().is_none() {
                break;
            }
            statements.push(self.statement()?);
        }
        Ok(MacroBlock { id: 0, statements })
    }

    /// `{ … }` and the `On (…) do { … }` behind it. An `On` behind a handler's own block is the
    /// next handler of the block around it.
    fn block(&mut self) -> Parsed<(MacroBlock, Vec<MacroHandler>)> {
        let body = self.plain_block()?;
        let mut handlers = Vec::new();
        while self.word("On") {
            let condition = self.condition()?;
            if !self.word("do") {
                return self.wrong("do");
            }
            handlers.push(MacroHandler {
                id: 0,
                condition,
                body: self.plain_block()?,
            });
        }
        Ok((body, handlers))
    }

    /// A block that is not a function's: with handlers of its own it holds one statement, as the
    /// reader gives it.
    fn inner_block(&mut self) -> Parsed<MacroBlock> {
        let (body, handlers) = self.block()?;
        Ok(if handlers.is_empty() {
            body
        } else {
            MacroBlock {
                id: 0,
                statements: vec![MacroStatement::HandledBlock { body, handlers }],
            }
        })
    }

    fn statement(&mut self) -> Parsed<MacroStatement> {
        if self.is_sign(0, "{") {
            let (body, handlers) = self.block()?;
            return Ok(if handlers.is_empty() {
                MacroStatement::Block(body)
            } else {
                MacroStatement::HandledBlock { body, handlers }
            });
        }
        if self.is_sign(1, "=") {
            let var = self.name()?;
            self.at += 1;
            return Ok(MacroStatement::Assign {
                var,
                value: self.value()?,
            });
        }
        let global = self.word("global");
        if self.word("var") {
            let ty = self.name()?;
            return Ok(MacroStatement::VarHint {
                name: self.name()?,
                ty,
                global,
            });
        }
        let word = self.name()?;
        Ok(match word.to_ascii_lowercase().as_str() {
            "action" | "actionasync" => match self.postfix()? {
                Expr::Obj(ObjExpr::Call {
                    object: Some(object),
                    name,
                    args,
                }) => MacroStatement::Action {
                    object: *object,
                    name,
                    args,
                    is_async: word.len() > 6,
                },
                other => return Err(format!("an action is {other:?}")),
            },
            "run" | "runasync" => match self.postfix()? {
                Expr::Member(object, function) => MacroStatement::Run {
                    object,
                    function,
                    is_async: word.len() > 3,
                },
                other => return Err(format!("a run is {other:?}")),
            },
            "wait" => {
                let condition = self.condition()?;
                // One `wait` of the install has a bracket too many.
                self.sign(")");
                MacroStatement::Wait(condition)
            }
            "send" => {
                if !self.word("event") {
                    return self.wrong("event");
                }
                // `Send event` with nothing behind it is the editor's placeholder of a statement
                // that was never finished.
                if !(self.is_sign(1, ".") || self.is_sign(1, "(")) {
                    return Ok(MacroStatement::Error);
                }
                match self.postfix()? {
                    Expr::Member(object, event) => MacroStatement::SendEvent { object, event },
                    other => return Err(format!("a sent event is {other:?}")),
                }
            }
            "if" => {
                let mut clauses = vec![(self.condition()?, self.inner_block()?)];
                let mut otherwise = None;
                while self.word("else") {
                    if self.word("if") {
                        clauses.push((self.condition()?, self.inner_block()?));
                    } else {
                        otherwise = Some(self.inner_block()?);
                    }
                }
                MacroStatement::If { clauses, otherwise }
            }
            "for" => {
                self.need("(")?;
                let init = self.value()?;
                self.need(";")?;
                let condition = self.condition()?;
                self.need(";")?;
                let step = self.value()?;
                self.need(")")?;
                MacroStatement::For {
                    init,
                    condition,
                    step,
                    body: self.inner_block()?,
                }
            }
            "foreach" => {
                let var = self.name()?;
                if !self.word("in") {
                    return self.wrong("in");
                }
                MacroStatement::Foreach {
                    var,
                    collection: self.name()?,
                    body: self.inner_block()?,
                }
            }
            "break" => MacroStatement::Break,
            "exitthread" => MacroStatement::ExitThread,
            "exitallthreads" => MacroStatement::ExitAllThreads,
            "print" => MacroStatement::Print {
                text: String::new(),
                value: Some(self.value()?),
            },
            _ => return self.wrong("a statement"),
        })
    }

    fn condition(&mut self) -> Parsed<BoolExpr> {
        let e = self.or()?;
        self.as_bool(e)
    }

    fn as_bool(&self, e: Expr) -> Parsed<BoolExpr> {
        match e {
            Expr::Bool(b) => Ok(b),
            Expr::Obj(o) => Ok(BoolExpr::Object(o)),
            Expr::Member(..) => self.wrong("a condition"),
        }
    }

    fn value(&mut self) -> Parsed<ObjExpr> {
        let e = self.sum()?;
        self.as_obj(e)
    }

    fn as_obj(&self, e: Expr) -> Parsed<ObjExpr> {
        match e {
            Expr::Obj(o) => Ok(o),
            _ => self.wrong("a value"),
        }
    }

    fn or(&mut self) -> Parsed<Expr> {
        let mut left = self.and()?;
        while self.word("or") {
            let right = self.and()?;
            left = Expr::Bool(BoolExpr::Or(
                Box::new(self.as_bool(left)?),
                Box::new(self.as_bool(right)?),
            ));
        }
        Ok(left)
    }

    fn and(&mut self) -> Parsed<Expr> {
        let mut left = self.not()?;
        while self.word("and") {
            let then = self.word("then");
            let right = self.not()?;
            let (a, b) = (
                Box::new(self.as_bool(left)?),
                Box::new(self.as_bool(right)?),
            );
            left = Expr::Bool(if then {
                BoolExpr::AndThen(a, b)
            } else {
                BoolExpr::And(a, b)
            });
        }
        Ok(left)
    }

    fn not(&mut self) -> Parsed<Expr> {
        if self.word("not") {
            let e = self.not()?;
            return Ok(Expr::Bool(BoolExpr::Not(Box::new(self.as_bool(e)?))));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Parsed<Expr> {
        let left = self.sum()?;
        let op = match self.peek() {
            Some(Token::Sign("==")) => CompareOp::Eq,
            Some(Token::Sign("!=")) => CompareOp::Ne,
            Some(Token::Sign("<")) => CompareOp::Lt,
            Some(Token::Sign("<=")) => CompareOp::Le,
            Some(Token::Sign(">")) => CompareOp::Gt,
            Some(Token::Sign(">=")) => CompareOp::Ge,
            _ => return Ok(left),
        };
        self.at += 1;
        let right = self.sum()?;
        Ok(Expr::Bool(BoolExpr::Compare {
            op,
            left: self.as_obj(left)?,
            right: self.as_obj(right)?,
        }))
    }

    fn sum(&mut self) -> Parsed<Expr> {
        self.arithmetic(&[("+", ArithOp::Add), ("-", ArithOp::Sub)], Self::product)
    }

    fn product(&mut self) -> Parsed<Expr> {
        self.arithmetic(&[("*", ArithOp::Mul), ("/", ArithOp::Div)], Self::unary)
    }

    fn arithmetic(
        &mut self,
        ops: &[(&str, ArithOp)],
        part: fn(&mut Self) -> Parsed<Expr>,
    ) -> Parsed<Expr> {
        let mut left = part(self)?;
        while let Some(&(_, op)) = ops.iter().find(|(s, _)| self.is_sign(0, s)) {
            self.at += 1;
            let right = part(self)?;
            left = Expr::Obj(ObjExpr::Arith {
                op,
                left: Box::new(self.as_obj(left)?),
                right: Box::new(self.as_obj(right)?),
            });
        }
        Ok(left)
    }

    fn unary(&mut self) -> Parsed<Expr> {
        if self.sign("-") {
            let e = self.unary()?;
            return Ok(Expr::Obj(match self.as_obj(e)? {
                ObjExpr::Int(i) => ObjExpr::Int(-i),
                ObjExpr::Float(f) => ObjExpr::Float(-f),
                o => ObjExpr::Neg(Box::new(o)),
            }));
        }
        let e = self.postfix()?;
        if self.word("sec") {
            return Ok(Expr::Bool(BoolExpr::Time(self.as_obj(e)?)));
        }
        if self.word("times") {
            let Expr::Obj(ObjExpr::Int(count)) = e else {
                return self.wrong("a count");
            };
            let inner = self.unary()?;
            return Ok(Expr::Bool(BoolExpr::Counter {
                count,
                inner: Box::new(self.as_bool(inner)?),
            }));
        }
        Ok(e)
    }

    /// Something with any number of `.Name` and `.Name(…)` behind it.
    fn postfix(&mut self) -> Parsed<Expr> {
        let mut e = self.primary()?;
        while self.sign(".") {
            let object = self.as_obj(e)?;
            let name = self.name()?;
            e = if self.is_sign(0, "(") {
                Expr::Obj(ObjExpr::Call {
                    object: Some(Box::new(object)),
                    name,
                    args: self.arguments()?,
                })
            } else {
                Expr::Member(object, name)
            };
        }
        Ok(e)
    }

    fn primary(&mut self) -> Parsed<Expr> {
        if self.sign("(") {
            let e = self.or()?;
            self.need(")")?;
            return Ok(e);
        }
        let token = self.peek().cloned();
        self.at += 1;
        Ok(Expr::Obj(match token {
            Some(Token::Int(i)) => ObjExpr::Int(i),
            Some(Token::Float(f)) => ObjExpr::Float(f),
            Some(Token::Text(t)) => ObjExpr::Str(t),
            Some(Token::Word(w)) => match w.to_ascii_lowercase().as_str() {
                "this" => ObjExpr::This,
                "null" => ObjExpr::Null,
                "true" => return Ok(Expr::Bool(BoolExpr::True)),
                "false" => return Ok(Expr::Bool(BoolExpr::False)),
                "every" => {
                    let inner = self.unary()?;
                    let inner = Box::new(self.as_bool(inner)?);
                    return Ok(Expr::Bool(BoolExpr::Every(inner)));
                }
                "event" => return self.event(),
                _ if self.is_sign(0, "(") => ObjExpr::Call {
                    object: None,
                    name: w,
                    args: self.arguments()?,
                },
                _ if self.is_sign(0, "=") => {
                    self.at += 1;
                    ObjExpr::Assign {
                        var: w,
                        value: Box::new(self.value()?),
                    }
                }
                _ => ObjExpr::Var(w),
            },
            _ => {
                self.at -= 1;
                return self.wrong("an expression");
            }
        }))
    }

    /// Behind `event`.
    fn event(&mut self) -> Parsed<Expr> {
        let kind = if self.word("any") {
            EventKind::Any
        } else if self.word("all") {
            EventKind::All
        } else {
            EventKind::Single
        };
        self.need("(")?;
        let mut events = Vec::new();
        loop {
            match self.postfix()? {
                Expr::Member(object, name) => events.push((object, name)),
                other => return Err(format!("an event is {other:?}")),
            }
            if !self.sign(",") {
                break;
            }
        }
        self.need(")")?;
        Ok(Expr::Bool(BoolExpr::Event { kind, events }))
    }

    fn arguments(&mut self) -> Parsed<Vec<MacroVariant>> {
        self.need("(")?;
        let mut out = Vec::new();
        while !self.sign(")") {
            let minus = self.sign("-");
            let token = self.peek().cloned();
            self.at += 1;
            out.push(match token {
                Some(Token::Int(i)) => MacroVariant::Int(if minus { -i } else { i }),
                Some(Token::Float(f)) => MacroVariant::Float(if minus { -f } else { f }),
                Some(Token::Text(t)) => MacroVariant::Str(t),
                Some(Token::Word(w)) => match w.to_ascii_lowercase().as_str() {
                    "true" => MacroVariant::Bool(true),
                    "false" => MacroVariant::Bool(false),
                    "this" => MacroVariant::This,
                    "null" => MacroVariant::Null,
                    _ => MacroVariant::Var(w),
                },
                _ => {
                    self.at -= 1;
                    return self.wrong("an argument");
                }
            });
            if !self.sign(",") && !self.is_sign(0, ")") {
                return self.wrong(", or )");
            }
        }
        Ok(out)
    }
}

fn written(text: &str) -> Parsed<MacroProgram> {
    Parser {
        t: tokens(text)?,
        at: 0,
        ended: false,
    }
    .program()
}

// ---------------------------------------------------------------------------------------------
// One plain form for both
// ---------------------------------------------------------------------------------------------

/// The text has two digits behind the point.
fn number(f: f64) -> String {
    let s = format!("{f:.2}");
    if s == "-0.00" { "0.00".into() } else { s }
}

fn arguments(args: &[MacroVariant]) -> String {
    let one = |v: &MacroVariant| match v {
        MacroVariant::Float(f) => format!("Float({})", number(*f)),
        other => format!("{other:?}"),
    };
    args.iter().map(one).collect::<Vec<_>>().join(", ")
}

fn obj(e: &ObjExpr) -> String {
    match e {
        ObjExpr::Var(v) => v.clone(),
        ObjExpr::This => "This".into(),
        ObjExpr::Null => "NULL".into(),
        ObjExpr::Call { object, name, args } => {
            let on = object.as_ref().map_or(String::new(), |o| obj(o) + ".");
            format!("{on}{name}({})", arguments(args))
        }
        ObjExpr::Float(f) => number(*f),
        ObjExpr::Int(i) => i.to_string(),
        ObjExpr::Str(s) => format!("{s:?}"),
        ObjExpr::Assign { var, value } => format!("{var}={}", obj(value)),
        ObjExpr::Arith { op, left, right } => format!("[{} {op:?} {}]", obj(left), obj(right)),
        ObjExpr::Neg(x) => match &**x {
            ObjExpr::Int(i) => (-i).to_string(),
            ObjExpr::Float(f) => number(-f),
            other => format!("-{}", obj(other)),
        },
    }
}

fn cond(b: &BoolExpr) -> String {
    match b {
        BoolExpr::Event { kind, events } => {
            let events: Vec<String> = events
                .iter()
                .map(|(o, n)| format!("{}.{n}", obj(o)))
                .collect();
            format!("event {kind:?}({})", events.join(", "))
        }
        BoolExpr::Time(ObjExpr::Int(i)) => format!("{} sec", number(*i as f64)),
        BoolExpr::Time(t) => format!("{} sec", obj(t)),
        BoolExpr::Every(c) => format!("every[{}]", cond(c)),
        BoolExpr::Counter { count, inner } => format!("{count} times[{}]", cond(inner)),
        BoolExpr::True => "True".into(),
        BoolExpr::False => "False".into(),
        BoolExpr::Compare { op, left, right } => format!("{} {op:?} {}", obj(left), obj(right)),
        BoolExpr::Or(a, b) => format!("[{} or {}]", cond(a), cond(b)),
        BoolExpr::And(a, b) => format!("[{} and {}]", cond(a), cond(b)),
        BoolExpr::AndThen(a, b) => format!("[{} and then {}]", cond(a), cond(b)),
        BoolExpr::Not(a) => format!("not[{}]", cond(a)),
        BoolExpr::Object(o) => obj(o),
    }
}

/// A program as lines, one for each statement, indented by how deep it is.
#[derive(Default)]
struct Lines(Vec<String>);

impl Lines {
    fn of(p: &MacroProgram) -> Vec<String> {
        let mut out = Self::default();
        for f in &p.functions {
            out.line(0, format!("Macro {} [{}]", f.name, f.class));
            out.block(1, &f.body);
            out.handlers(0, &f.handlers);
        }
        out.0
    }
    fn line(&mut self, depth: usize, s: String) {
        self.0.push(format!("{}{s}", "  ".repeat(depth)));
    }
    fn block(&mut self, depth: usize, b: &MacroBlock) {
        for s in &b.statements {
            self.statement(depth, s);
        }
    }
    fn handlers(&mut self, depth: usize, handlers: &[MacroHandler]) {
        for h in handlers {
            self.line(depth, format!("On {}", cond(&h.condition)));
            self.block(depth + 1, &h.body);
        }
    }
    fn statement(&mut self, d: usize, s: &MacroStatement) {
        let waits = |is_async: bool| if is_async { "Async" } else { "" };
        match s {
            MacroStatement::Action {
                object,
                name,
                args,
                is_async,
            } => self.line(
                d,
                format!(
                    "Action{} {}.{name}({})",
                    waits(*is_async),
                    obj(object),
                    arguments(args)
                ),
            ),
            MacroStatement::Wait(c) => self.line(d, format!("Wait {}", cond(c))),
            MacroStatement::Assign { var, value } => {
                self.line(d, format!("{var} = {}", obj(value)));
            }
            MacroStatement::SendEvent { object, event } => {
                self.line(d, format!("Send {}.{event}", obj(object)));
            }
            MacroStatement::If { clauses, otherwise } => {
                for (i, (c, b)) in clauses.iter().enumerate() {
                    let word = if i == 0 { "If" } else { "else If" };
                    self.line(d, format!("{word} {}", cond(c)));
                    self.block(d + 1, b);
                }
                if let Some(b) = otherwise {
                    self.line(d, "else".into());
                    self.block(d + 1, b);
                }
            }
            MacroStatement::VarHint { name, ty, global } => {
                let word = if *global { "global var" } else { "var" };
                self.line(d, format!("{word} {ty} {name}"));
            }
            MacroStatement::Run {
                object,
                function,
                is_async,
            } => self.line(
                d,
                format!("Run{} {}.{function}", waits(*is_async), obj(object)),
            ),
            MacroStatement::Foreach {
                var,
                collection,
                body,
            } => {
                self.line(d, format!("foreach {var} in {collection}"));
                self.block(d + 1, body);
            }
            MacroStatement::For {
                init,
                condition,
                step,
                body,
            } => {
                let head = format!("for {}; {}; {}", obj(init), cond(condition), obj(step));
                self.line(d, head);
                self.block(d + 1, body);
            }
            MacroStatement::Break => self.line(d, "Break".into()),
            MacroStatement::Print { text, value } => {
                let value = value.as_ref().map(obj);
                self.line(d, format!("Print {text:?} {value:?}"));
            }
            MacroStatement::ExitThread => self.line(d, "ExitThread".into()),
            MacroStatement::ExitAllThreads => self.line(d, "ExitAllThreads".into()),
            MacroStatement::Block(b) => {
                self.line(d, "{".into());
                self.block(d + 1, b);
                self.line(d, "}".into());
            }
            MacroStatement::Error => self.line(d, "(unfinished)".into()),
            MacroStatement::HandledBlock { body, handlers } => {
                self.line(d, "{".into());
                self.block(d + 1, body);
                self.line(d, "}".into());
                self.handlers(d, handlers);
            }
        }
    }
}

/// The lines only one of the two has: `(what was written, what was read)`, in order.
fn difference(written: &[String], read: &[String]) -> Vec<String> {
    let (n, m) = (written.len(), read.len());
    let mut common = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            common[i][j] = if written[i] == read[j] {
                common[i + 1][j + 1] + 1
            } else {
                common[i + 1][j].max(common[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < n || j < m {
        if i < n && j < m && written[i] == read[j] {
            i += 1;
            j += 1;
        } else if j == m || (i < n && common[i + 1][j] >= common[i][j + 1]) {
            out.push(format!("written: {}", written[i]));
            i += 1;
        } else {
            out.push(format!("read:    {}", read[j]));
            j += 1;
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// The install
// ---------------------------------------------------------------------------------------------

/// Every program of a decoded file by its object id: the text stored with it.
fn sources(decoded: &ss2_meta::Decoded) -> BTreeMap<u32, String> {
    let types = &decoded.types;
    let all = || decoded.objects.iter().chain(&decoded.extra);
    let text = |v: &Value| {
        let held = match v {
            Value::Ref(Some(id)) => all().find(|o| o.id == *id)?.value.as_struct()?,
            other => other.as_struct()?,
        };
        Some(
            types
                .member(held, "CMacroSource", "1")?
                .as_str()?
                .to_string(),
        )
    };
    all()
        .filter(|o| types.type_name(o.type_id) == Some("CMacroProgram"))
        .filter_map(|o| {
            let source = types.member(o.value.as_struct()?, "CMacroProgram", "6")?;
            Some((o.id, text(source)?))
        })
        .collect()
}

fn worlds(vfs: &dyn Vfs, dir: &VfsPath, out: &mut Vec<VfsPath>) {
    let Ok(mut entries) = vfs.list(dir) else {
        return;
    };
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    for e in entries {
        let Ok(path) = dir.join(&e.name) else {
            continue;
        };
        let name = e.name.to_ascii_lowercase();
        match e.kind {
            EntryKind::Dir => worlds(vfs, &path, out),
            EntryKind::File if name.ends_with(".wld") || name.ends_with(".mac") => out.push(path),
            EntryKind::File => {}
        }
    }
}

/// What one program came to: its text read, or why not, and the lines that differ.
struct Verdict {
    program: String,
    /// Lines of the program as the reader has it.
    lines: usize,
    difference: Vec<String>,
}

fn judge(program: String, text: Option<&String>, read: &MacroProgram) -> Verdict {
    let read = Lines::of(read);
    let difference = match text.map(|t| written(t)) {
        None => vec!["no text".to_string()],
        Some(Err(e)) => vec![format!("text not understood: {e}")],
        Some(Ok(w)) => difference(&Lines::of(&w), &read),
    };
    Verdict {
        program,
        lines: read.len(),
        difference,
    }
}

fn file(path: &VfsPath, bytes: &[u8]) -> Vec<Verdict> {
    let Ok(parsed) = ss2_sim::wld_records::ParsedWld::parse(bytes) else {
        return Vec::new();
    };
    let texts = sources(&parsed.decoded);
    let name = |id: u32| format!("{} program {id}", path.as_str());
    if path.as_str().to_ascii_lowercase().ends_with(".mac") {
        let Ok(program) = macro_program_file(bytes) else {
            return Vec::new();
        };
        let text = texts.iter().next();
        return vec![judge(name(0), text.map(|(_, t)| t), &program)];
    }
    macro_world_in(&parsed)
        .programs
        .iter()
        .map(|(id, program)| match program {
            Ok(p) => judge(name(*id), texts.get(id), p),
            Err(e) => Verdict {
                program: name(*id),
                lines: 0,
                difference: vec![e.to_string()],
            },
        })
        .collect()
}

#[test]
fn every_script_is_read_as_it_was_written() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut paths = Vec::new();
    worlds(&vfs, &VfsPath::new("Content").unwrap(), &mut paths);
    assert!(!paths.is_empty(), "the install has worlds");
    let next = AtomicUsize::new(0);
    let found = Mutex::new(BTreeMap::new());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let Some(path) = paths.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if let Ok(bytes) = vfs.read(path) {
                        let verdicts = file(path, &bytes);
                        found.lock().unwrap().insert(path.clone(), verdicts);
                    }
                }
            });
        }
    });
    let found = found.into_inner().unwrap();
    let all: Vec<&Verdict> = found.values().flatten().collect();
    let different: Vec<&&Verdict> = all.iter().filter(|v| !v.difference.is_empty()).collect();
    let mut shown = String::new();
    for v in &different {
        let _ = writeln!(shown, "== {} ({} lines)", v.program, v.lines);
        for d in &v.difference {
            let _ = writeln!(shown, "   {d}");
        }
    }
    eprintln!(
        "T09-866: {} programs, {} statements, {} programs differ from their text",
        all.len(),
        all.iter().map(|v| v.lines).sum::<usize>(),
        different.len()
    );
    if let Ok(out) = std::env::var("SS2_SHOW_SCRIPT_DIFF") {
        std::fs::write(out, &shown).unwrap();
    }
    assert!(!all.is_empty(), "the install has scripts");
    let names: Vec<&str> = different.iter().map(|v| v.program.as_str()).collect();
    assert!(names.is_empty(), "not read as written: {names:#?}");
}

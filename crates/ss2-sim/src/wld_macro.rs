//! The level-script (macro) tree of a `.wld` world or a `.mac` file as a typed syntax tree
//! (roadmap T09-070; specs `docs/re/wld-macro.md`, `docs/re/wld-macro-schema.md`).
//!
//! [`crate::wld_records::world_records`] only turns a reference into a *placed entity*'s id. A
//! macro program is not a placed entity: it is a shared resource (`rf_crsShared`, or the root of an
//! external `.mac` file) whose functions, statements and expressions are objects of their own. This
//! module reads that object graph:
//!
//! * [`macro_world`] reads every `CMacroEntity` of a world (its program reference, the function it
//!   runs and its variable bindings, [`MacroEntityDesc`]) and every embedded program those
//!   entities name, each into a [`MacroProgram`] **or its own error**, so one broken program does
//!   not hide the others (the data-gated count of fully parsed programs depends on that);
//! * [`macro_program_file`] reads a `.mac` file, whose root object is the program.
//!
//! The tree is the executed form (`wld-macro.md` reader invariant 1): the stored source text and
//! its editor markers are not read. Layout-only items (`CMacroFunctionNewLine`,
//! `CMacroFunctionComment`, `CMacroStatementNewLine`, `CMacroStatementComment`) are dropped while
//! reading. An unknown statement, expression or variant class is an error naming the class
//! (invariant 6: the schema's class list is the complete list of the retail data).
//!
//! **Fuzz safety.** Every lookup is checked; recursion is bounded by [`MAX_DEPTH`] and the work per
//! program by [`MAX_NODES`], so a reference cycle or a deep chain in a damaged file is an error,
//! never a stack overflow or a hang.

use std::collections::BTreeMap;

use ss2_meta::{Container, Decoded, Object, Struct, Value};

use crate::wld_records::ParsedWld;

/// Deepest statement/expression nesting read before giving up (each nested block counts about two levels; the retail data stays well under it, checked by the data-gated count).
pub const MAX_DEPTH: usize = 64;
/// Most tree objects read for one program before giving up (the largest retail program has a few
/// thousand; `wld-macro.md` counts 74,603 tree objects over all 1,053 programs).
pub const MAX_NODES: usize = 200_000;

/// Why a macro program (or a world's macro entities) could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MacroReadError(pub String);

impl std::fmt::Display for MacroReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "macro program: {}", self.0)
    }
}

impl std::error::Error for MacroReadError {}

fn bad(what: impl Into<String>) -> MacroReadError {
    MacroReadError(what.into())
}

/// One program: its functions (`CMacroProgram.2`, layout items dropped).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MacroProgram {
    /// The functions, in stored order.
    pub functions: Vec<MacroFunction>,
}

impl MacroProgram {
    /// The function named `name` (the first one, if a program repeats a name).
    #[must_use]
    pub fn function(&self, name: &str) -> Option<&MacroFunction> {
        self.functions.iter().find(|f| f.name == name)
    }
}

/// `CMacroFunction`: a named body block plus the `On` handlers stored on that body.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MacroFunction {
    /// `.2`: the function's name (`Main`, `ChapterControl`, …).
    pub name: String,
    /// `.3`: the entity class the function applies to; empty = any.
    pub class: String,
    /// `.1`: the body.
    pub body: MacroBlock,
    /// `CMacroStatementBlock.2` of the body: the handlers, each run as a new thread whenever its
    /// condition fires (`wld-macro.md`).
    pub handlers: Vec<MacroHandler>,
}

/// `CMacroStatementBlock`: a list of statements.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MacroBlock {
    /// `CMacroCodeSegment.1`, the code segment id (unique inside one program only).
    pub id: i32,
    /// The statements, layout items dropped.
    pub statements: Vec<MacroStatement>,
}

/// `COnHandler`: `On (condition) do { body }`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MacroHandler {
    /// The code segment id.
    pub id: i32,
    /// `.1`.
    pub condition: BoolExpr,
    /// `.2`.
    pub body: MacroBlock,
}

/// One statement of a block (`wld-macro.md`'s statement table).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum MacroStatement {
    /// `Action Obj.Name(args)` / `ActionAsync …` (`CObjectActionStatement`, `…AsyncStatement`).
    Action {
        /// The object the action is called on.
        object: ObjExpr,
        /// The action's name.
        name: String,
        /// The arguments.
        args: Vec<MacroVariant>,
        /// `ActionAsync`: the caller does not wait for a latent action.
        is_async: bool,
    },
    /// `Wait (cond)` / `wait 3 sec`.
    Wait(BoolExpr),
    /// `Name=expr`.
    Assign {
        /// The variable.
        var: String,
        /// The value.
        value: ObjExpr,
    },
    /// `Send event Obj.Name` (`CMacroStatementNotify`).
    SendEvent {
        /// The object the event is on.
        object: ObjExpr,
        /// The event's name.
        event: String,
    },
    /// `If (c) {…} else If (c) {…} else {…}`.
    If {
        /// The `If`/`else If` clauses, in order.
        clauses: Vec<(BoolExpr, MacroBlock)>,
        /// `.4`: the bare `else {…}` block.
        otherwise: Option<MacroBlock>,
    },
    /// `var Type Name` / `global var Type Name`: an editor type hint, no run-time effect.
    VarHint {
        /// The variable.
        name: String,
        /// The type word.
        ty: String,
        /// `global var`.
        global: bool,
    },
    /// `Run Obj.Function` / `RunAsync …`.
    Run {
        /// The object whose program holds the function.
        object: ObjExpr,
        /// The function's name.
        function: String,
        /// `RunAsync`.
        is_async: bool,
    },
    /// `foreach X in Group {…}`.
    Foreach {
        /// The loop variable.
        var: String,
        /// The collection variable.
        collection: String,
        /// The body.
        body: MacroBlock,
    },
    /// `for (init; cond; step) {…}`.
    For {
        /// The initialiser.
        init: ObjExpr,
        /// The condition.
        condition: BoolExpr,
        /// The step.
        step: ObjExpr,
        /// The body.
        body: MacroBlock,
    },
    /// `Break`.
    Break,
    /// `Print`.
    Print {
        /// The text.
        text: String,
        /// The printed value, if any.
        value: Option<ObjExpr>,
    },
    /// `ExitThread`.
    ExitThread,
    /// `ExitAllThreads`.
    ExitAllThreads,
    /// A nested `{ … }` block.
    Block(MacroBlock),
    /// The editor's error placeholder (`CMacroStatementError`, 4 in the retail data): no effect.
    Error,
    /// A nested `{ … } On (condition) do { … }`: a block with handlers of its own, which are heard
    /// only while the thread is inside the block (T09-863; two in the campaign's levels). The block
    /// of an `If`, a loop or a handler that has some holds this one statement.
    HandledBlock {
        /// The block.
        body: MacroBlock,
        /// Its handlers.
        handlers: Vec<MacroHandler>,
    },
}

/// The kind of an event expression (`CEventBoolExpression.4`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EventKind {
    /// `event(A.E)`.
    Single,
    /// `event any(A.E, B.F)`.
    Any,
    /// `event all(A.E, B.F)`.
    All,
}

/// A comparison operator (`CBinaryBoolMacroExpression`'s derived classes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CompareOp {
    /// `==`.
    Eq,
    /// `!=`.
    Ne,
    /// `<`.
    Lt,
    /// `<=`.
    Le,
    /// `>`.
    Gt,
    /// `>=`.
    Ge,
}

/// A boolean expression (a condition).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum BoolExpr {
    /// `event(…)`, `event any(…)`, `event all(…)`: `(object, event name)` pairs.
    Event {
        /// Single, any or all.
        kind: EventKind,
        /// The events.
        events: Vec<(ObjExpr, String)>,
    },
    /// `3 sec` (`CTimeMacroExpression.2`; `.1` is stale memory and ignored, invariant 4).
    Time(ObjExpr),
    /// `every (cond)`.
    Every(Box<BoolExpr>),
    /// `n times (cond)`.
    Counter {
        /// The count.
        count: i64,
        /// The counted condition.
        inner: Box<BoolExpr>,
    },
    /// `True`.
    True,
    /// `False`.
    False,
    /// `a == b` and the other comparisons.
    Compare {
        /// The operator.
        op: CompareOp,
        /// Left side.
        left: ObjExpr,
        /// Right side.
        right: ObjExpr,
    },
    /// `a or b`.
    Or(Box<BoolExpr>, Box<BoolExpr>),
    /// `a and b`.
    And(Box<BoolExpr>, Box<BoolExpr>),
    /// `(a) and then (b)`.
    AndThen(Box<BoolExpr>, Box<BoolExpr>),
    /// `not a`.
    Not(Box<BoolExpr>),
    /// An object expression used as a condition (`CObjectAdapterBoolExpression`).
    Object(ObjExpr),
}

/// An arithmetic operator (`CBinaryObjectExpression`'s derived classes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ArithOp {
    /// `+`.
    Add,
    /// `-`.
    Sub,
    /// `*`.
    Mul,
    /// `/`.
    Div,
}

/// An object (value) expression.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ObjExpr {
    /// A name, resolved through the macro entity's variables.
    Var(String),
    /// `This`: the macro entity running the thread.
    This,
    /// `NULL`.
    Null,
    /// `Obj.Function(args)` (a "call"; `object` is `None` when stored null).
    Call {
        /// The object, if any.
        object: Option<Box<ObjExpr>>,
        /// The function's name.
        name: String,
        /// The arguments.
        args: Vec<MacroVariant>,
    },
    /// A float constant.
    Float(f64),
    /// An integer constant.
    Int(i64),
    /// A string constant.
    Str(String),
    /// `i=expr` (inside `for`).
    Assign {
        /// The variable.
        var: String,
        /// The value.
        value: Box<ObjExpr>,
    },
    /// Arithmetic.
    Arith {
        /// The operator.
        op: ArithOp,
        /// Left side.
        left: Box<ObjExpr>,
        /// Right side.
        right: Box<ObjExpr>,
    },
    /// Unary minus.
    Neg(Box<ObjExpr>),
}

/// An argument of an action or call (`CMacroVariant…`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum MacroVariant {
    /// A string literal.
    Str(String),
    /// A variable name (stored as a string).
    Var(String),
    /// An integer.
    Int(i64),
    /// A float.
    Float(f64),
    /// A boolean.
    Bool(bool),
    /// `This`.
    This,
    /// `NULL`.
    Null,
}

/// What a macro entity's variable is bound to (`CEntityVariable.3`, `wld-macro.md`'s binding
/// rules). Entity references are **object ids of the world** (the same ids
/// [`crate::wld_records::world_records`] gives its records).
#[derive(Clone, Debug, PartialEq)]
pub enum Binding {
    /// `CVariantImpHANDLE`: one entity (`None` = a null handle).
    Entity(Option<u32>),
    /// `CVariantImpMetaHandleArray`: a group (null handles dropped).
    Entities(Vec<u32>),
    /// `CVariantImpResourcePointer`: an external resource's path, when it names a file.
    Resource(Option<String>),
    /// `CVariantImpINDEX`.
    Int(i64),
    /// `CVariantImpFLOAT`.
    Float(f64),
    /// `CVariantImpString`.
    Str(String),
    /// A declared name without a value.
    Void,
}

/// Where a macro entity's program is (`CMacroEntity.3`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProgramRef {
    /// An object of this world (key of [`MacroWorld::programs`]).
    Embedded(u32),
    /// An external `.mac` file (read it with [`macro_program_file`]).
    File(String),
    /// Null or dangling.
    Missing,
}

/// One `CMacroEntity` of a world.
#[derive(Clone, Debug, PartialEq)]
pub struct MacroEntityDesc {
    /// The entity's object id (its record id).
    pub entity: u32,
    /// `.3`.
    pub program: ProgramRef,
    /// `.11`: the function it runs (`Main` in most).
    pub function: String,
    /// `.2`: the variable bindings, in stored order (a void variable keeps its empty name).
    pub variables: Vec<(String, Binding)>,
}

/// Every macro entity of a world and every embedded program they name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MacroWorld {
    /// The macro entities, in the world's entity-list order.
    pub entities: Vec<MacroEntityDesc>,
    /// Each embedded program by object id: the tree, or why it could not be read.
    pub programs: BTreeMap<u32, Result<MacroProgram, MacroReadError>>,
}

struct Graph<'a> {
    container: &'a Container<'a>,
    decoded: &'a Decoded,
    objects: BTreeMap<u32, &'a Object>,
    files: BTreeMap<u32, &'a str>,
}

struct Walk<'g, 'a> {
    g: &'g Graph<'a>,
    nodes: usize,
}

impl<'a> Graph<'a> {
    fn new(container: &'a Container<'a>, decoded: &'a Decoded) -> Self {
        let objects = decoded
            .objects
            .iter()
            .chain(&decoded.extra)
            .map(|o| (o.id, o))
            .collect();
        let files = container
            .external_objects
            .iter()
            .filter_map(|x| {
                let path = container.files.get(x.file_ref as usize)?;
                Some((x.object_id, path.path.as_ref()))
            })
            .collect();
        Self {
            container,
            decoded,
            objects,
            files,
        }
    }

    fn class(&self, type_id: u32) -> &str {
        self.decoded.types.type_name(type_id).unwrap_or("")
    }

    fn member<'v>(&self, s: &'v Struct, owner: &str, name: &str) -> Option<&'v Value> {
        self.decoded.types.member(s, owner, name)
    }

    fn ident(&self, v: Option<&Value>) -> String {
        match v {
            Some(Value::Ident(i)) => self.container.ident(*i).unwrap_or("").to_string(),
            _ => String::new(),
        }
    }

    /// `true` if `s`'s class declares or inherits members of `owner`.
    fn has_owner(&self, s: &Struct, owner: &str) -> bool {
        self.decoded
            .types
            .members(s.type_id)
            .is_some_and(|l| l.iter().any(|m| m.owner_name == owner))
    }

    fn object_struct(&self, id: u32) -> Option<(&'a str, &'a Struct)> {
        let o = self.objects.get(&id)?;
        let s = o.value.as_struct()?;
        Some((self.decoded.types.type_name(o.type_id).unwrap_or(""), s))
    }
}

fn int(v: Option<&Value>) -> i64 {
    v.and_then(Value::as_i64).unwrap_or(0)
}

fn float(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).unwrap_or(0.0)
}

fn text(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or("").to_string()
}

impl<'a> Walk<'_, 'a> {
    /// The object a reference member points at: its class and structure.
    fn deref(
        &mut self,
        v: Option<&Value>,
        what: &str,
        depth: usize,
    ) -> Result<(&'a str, &'a Struct), MacroReadError> {
        if depth > MAX_DEPTH {
            return Err(bad(format!("{what}: nested deeper than {MAX_DEPTH}")));
        }
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(bad(format!("more than {MAX_NODES} tree objects")));
        }
        let id = match v {
            Some(Value::Ref(Some(id))) => *id,
            Some(Value::Ref(None)) => return Err(bad(format!("{what} is null"))),
            _ => return Err(bad(format!("{what} is not a reference"))),
        };
        self.g
            .object_struct(id)
            .ok_or_else(|| bad(format!("{what} -> object {id} is missing")))
    }

    fn code_id(&self, s: &Struct) -> i32 {
        i32::try_from(int(self.g.member(s, "CMacroCodeSegment", "1"))).unwrap_or(-1)
    }

    fn refs(v: Option<&Value>) -> Vec<Value> {
        match v {
            Some(Value::List(items)) => items.clone(),
            _ => Vec::new(),
        }
    }

    fn program(&mut self, s: &Struct) -> Result<MacroProgram, MacroReadError> {
        let mut functions = Vec::new();
        for item in Self::refs(self.g.member(s, "CMacroProgram", "2")) {
            let (class, f) = self.deref(Some(&item), "CMacroProgram.2 item", 0)?;
            match class {
                "CMacroFunction" => functions.push(self.function(f)?),
                "CMacroFunctionNewLine" | "CMacroFunctionComment" => {}
                other => return Err(bad(format!("unknown function class `{other}`"))),
            }
        }
        Ok(MacroProgram { functions })
    }

    fn function(&mut self, f: &Struct) -> Result<MacroFunction, MacroReadError> {
        let name = self.g.ident(self.g.member(f, "CMacroFunction", "2"));
        let class = self.g.ident(self.g.member(f, "CMacroFunction", "3"));
        let (bclass, b) =
            self.deref(self.g.member(f, "CMacroFunction", "1"), "function body", 1)?;
        if bclass != "CMacroStatementBlock" {
            return Err(bad(format!("function body is a `{bclass}`")));
        }
        let body = self.block(b, 1)?;
        let handlers = self.handlers(b, 2)?;
        Ok(MacroFunction {
            name,
            class,
            body,
            handlers,
        })
    }

    /// The handlers stored on block `b`.
    fn handlers(&mut self, b: &Struct, depth: usize) -> Result<Vec<MacroHandler>, MacroReadError> {
        let mut handlers = Vec::new();
        for h in Self::refs(self.g.member(b, "CMacroStatementBlock", "2")) {
            let (hclass, hs) = self.deref(Some(&h), "handler", depth)?;
            if hclass != "COnHandler" {
                return Err(bad(format!("handler is a `{hclass}`")));
            }
            let condition = self.bool_expr(self.g.member(hs, "COnHandler", "1"), depth + 1)?;
            let body = self.block_ref(self.g.member(hs, "COnHandler", "2"), depth + 1)?;
            handlers.push(MacroHandler {
                id: self.code_id(hs),
                condition,
                body,
            });
        }
        Ok(handlers)
    }

    /// The statement a nested block is: a plain one, or one with handlers of its own.
    fn block_statement(
        &mut self,
        s: &Struct,
        depth: usize,
    ) -> Result<MacroStatement, MacroReadError> {
        let body = self.block(s, depth)?;
        let handlers = self.handlers(s, depth + 1)?;
        Ok(if handlers.is_empty() {
            MacroStatement::Block(body)
        } else {
            MacroStatement::HandledBlock { body, handlers }
        })
    }

    fn block_ref(&mut self, v: Option<&Value>, depth: usize) -> Result<MacroBlock, MacroReadError> {
        let (class, s) = self.deref(v, "block", depth)?;
        if class != "CMacroStatementBlock" {
            return Err(bad(format!("expected a block, found `{class}`")));
        }
        Ok(match self.block_statement(s, depth)? {
            MacroStatement::Block(body) => body,
            handled => MacroBlock {
                id: self.code_id(s),
                statements: vec![handled],
            },
        })
    }

    fn block(&mut self, s: &Struct, depth: usize) -> Result<MacroBlock, MacroReadError> {
        let mut statements = Vec::new();
        for item in Self::refs(self.g.member(s, "CMacroStatementBlock", "1")) {
            if let Some(st) = self.statement(Some(&item), depth + 1)? {
                statements.push(st);
            }
        }
        Ok(MacroBlock {
            id: self.code_id(s),
            statements,
        })
    }

    fn statement(
        &mut self,
        v: Option<&Value>,
        depth: usize,
    ) -> Result<Option<MacroStatement>, MacroReadError> {
        let (class, s) = self.deref(v, "statement", depth)?;
        let g = self.g;
        let d = depth + 1;
        Ok(Some(match class {
            "CMacroStatementNewLine" | "CMacroStatementComment" => return Ok(None),
            "CMacroStatementBlock" => self.block_statement(s, depth)?,
            "CObjectActionStatement" | "CObjectActionAsyncStatement" => MacroStatement::Action {
                object: self.obj_expr(g.member(s, "CObjectActionStatement", "1"), d)?,
                name: g.ident(g.member(s, "CObjectActionStatement", "2")),
                args: self.variants(g.member(s, "CObjectActionStatement", "4"), d)?,
                is_async: class == "CObjectActionAsyncStatement",
            },
            "CMacroStatementWait" => {
                MacroStatement::Wait(self.bool_expr(g.member(s, "CMacroStatementWait", "1"), d)?)
            }
            "CVarAssignmentStatement" => MacroStatement::Assign {
                var: g.ident(g.member(s, "CVarAssignmentStatement", "1")),
                value: self.obj_expr(g.member(s, "CVarAssignmentStatement", "2"), d)?,
            },
            "CMacroStatementNotify" => MacroStatement::SendEvent {
                object: self.obj_expr(g.member(s, "CMacroStatementNotify", "1"), d)?,
                event: g.ident(g.member(s, "CMacroStatementNotify", "2")),
            },
            "CMacroStatementIf" => {
                let mut clauses = Vec::new();
                for c in Self::refs(g.member(s, "CMacroStatementIf", "3")) {
                    clauses.push(self.if_clause(Some(&c), d)?);
                }
                let otherwise = match g.member(s, "CMacroStatementIf", "4") {
                    Some(Value::Ref(Some(_))) => {
                        let (cclass, cs) =
                            self.deref(g.member(s, "CMacroStatementIf", "4"), "else", d)?;
                        if cclass != "CMacroStatementIfClause" {
                            return Err(bad(format!("else clause is a `{cclass}`")));
                        }
                        Some(self.block_ref(g.member(cs, "CMacroStatementIfClause", "2"), d)?)
                    }
                    _ => None,
                };
                MacroStatement::If { clauses, otherwise }
            }
            "CVarTypeHintStatement" => MacroStatement::VarHint {
                name: g.ident(g.member(s, "CVarTypeHintStatement", "1")),
                ty: g.ident(g.member(s, "CVarTypeHintStatement", "2")),
                global: int(g.member(s, "CVarTypeHintStatement", "3")) != 0,
            },
            "CMacroStatementRunMacro" | "CMacroStatementRunAsyncMacro" => MacroStatement::Run {
                object: self.obj_expr(g.member(s, "CMacroStatementRunMacro", "2"), d)?,
                function: g.ident(g.member(s, "CMacroStatementRunMacro", "3")),
                is_async: class == "CMacroStatementRunAsyncMacro",
            },
            "CMacroStatementForeach" => MacroStatement::Foreach {
                var: g.ident(g.member(s, "CMacroStatementForeach", "1")),
                collection: g.ident(g.member(s, "CMacroStatementForeach", "2")),
                body: self.block_ref(g.member(s, "CMacroStatementForeach", "3"), d)?,
            },
            "CMacroStatementFor" => MacroStatement::For {
                init: self.obj_expr(g.member(s, "CMacroStatementFor", "1"), d)?,
                condition: self.bool_expr(g.member(s, "CMacroStatementFor", "2"), d)?,
                step: self.obj_expr(g.member(s, "CMacroStatementFor", "3"), d)?,
                body: self.block_ref(g.member(s, "CMacroStatementFor", "4"), d)?,
            },
            "CMacroStatementBreak" => MacroStatement::Break,
            "CMacroStatementPrint" => MacroStatement::Print {
                text: text(g.member(s, "CMacroStatementPrint", "1")),
                value: match g.member(s, "CMacroStatementPrint", "2") {
                    Some(Value::Ref(Some(_))) => {
                        Some(self.obj_expr(g.member(s, "CMacroStatementPrint", "2"), d)?)
                    }
                    _ => None,
                },
            },
            "CMacroStatementExitThread" => MacroStatement::ExitThread,
            "CMacroStatementExitAllThreads" => MacroStatement::ExitAllThreads,
            "CMacroStatementError" => MacroStatement::Error,
            other => return Err(bad(format!("unknown statement class `{other}`"))),
        }))
    }

    fn if_clause(
        &mut self,
        v: Option<&Value>,
        depth: usize,
    ) -> Result<(BoolExpr, MacroBlock), MacroReadError> {
        let (class, s) = self.deref(v, "if clause", depth)?;
        if class != "CMacroStatementIfClause" {
            return Err(bad(format!("if clause is a `{class}`")));
        }
        let cond = self.bool_expr(self.g.member(s, "CMacroStatementIfClause", "1"), depth + 1)?;
        let block = self.block_ref(self.g.member(s, "CMacroStatementIfClause", "2"), depth + 1)?;
        Ok((cond, block))
    }

    fn boxed_bool(
        &mut self,
        s: &Struct,
        owner: &str,
        name: &str,
        depth: usize,
    ) -> Result<Box<BoolExpr>, MacroReadError> {
        Ok(Box::new(
            self.bool_expr(self.g.member(s, owner, name), depth)?,
        ))
    }

    fn bool_expr(&mut self, v: Option<&Value>, depth: usize) -> Result<BoolExpr, MacroReadError> {
        let (class, s) = self.deref(v, "condition", depth)?;
        let g = self.g;
        let d = depth + 1;
        Ok(match class {
            "CEventBoolExpression" => {
                let kind = match int(g.member(s, "CEventBoolExpression", "4")) {
                    0 => EventKind::Single,
                    1 => EventKind::Any,
                    2 => EventKind::All,
                    k => return Err(bad(format!("event expression kind {k}"))),
                };
                let mut events = Vec::new();
                if let Some(Value::List(items)) = g.member(s, "CEventBoolExpression", "5") {
                    for item in items {
                        let e = item
                            .as_struct()
                            .ok_or_else(|| bad("CSingleEvent is not a structure"))?;
                        let object = self.obj_expr(g.member(e, "CSingleEvent", "1"), d)?;
                        events.push((object, g.ident(g.member(e, "CSingleEvent", "2"))));
                    }
                }
                BoolExpr::Event { kind, events }
            }
            "CTimeMacroExpression" => {
                BoolExpr::Time(self.obj_expr(g.member(s, "CTimeMacroExpression", "2"), d)?)
            }
            "CEveryMacroExpression" => {
                BoolExpr::Every(self.boxed_bool(s, "CEveryMacroExpression", "1", d)?)
            }
            "CCounterMacroExpression" => BoolExpr::Counter {
                count: int(g.member(s, "CCounterMacroExpression", "1")),
                inner: self.boxed_bool(s, "CCounterMacroExpression", "2", d)?,
            },
            "CTrueMacroExpression" => BoolExpr::True,
            "CFalseMacroExpression" => BoolExpr::False,
            "COrBoolMacroExpression" => BoolExpr::Or(
                self.boxed_bool(s, class, "1", d)?,
                self.boxed_bool(s, class, "2", d)?,
            ),
            "CAndBoolMacroExpression" => BoolExpr::And(
                self.boxed_bool(s, class, "1", d)?,
                self.boxed_bool(s, class, "2", d)?,
            ),
            "CAndThenBoolMacroExpression" => BoolExpr::AndThen(
                self.boxed_bool(s, class, "1", d)?,
                self.boxed_bool(s, class, "2", d)?,
            ),
            "CNotBoolMacroExpression" => BoolExpr::Not(self.boxed_bool(s, class, "1", d)?),
            "CObjectAdapterBoolExpression" => BoolExpr::Object(
                self.obj_expr(g.member(s, "CObjectAdapterBoolExpression", "1"), d)?,
            ),
            other if g.has_owner(s, "CBinaryBoolMacroExpression") => {
                let op = compare_op(other)
                    .ok_or_else(|| bad(format!("unknown comparison class `{other}`")))?;
                BoolExpr::Compare {
                    op,
                    left: self.obj_expr(g.member(s, "CBinaryBoolMacroExpression", "1"), d)?,
                    right: self.obj_expr(g.member(s, "CBinaryBoolMacroExpression", "2"), d)?,
                }
            }
            other => return Err(bad(format!("unknown condition class `{other}`"))),
        })
    }

    fn boxed_obj(
        &mut self,
        v: Option<&Value>,
        depth: usize,
    ) -> Result<Box<ObjExpr>, MacroReadError> {
        Ok(Box::new(self.obj_expr(v, depth)?))
    }

    fn obj_expr(&mut self, v: Option<&Value>, depth: usize) -> Result<ObjExpr, MacroReadError> {
        let (class, s) = self.deref(v, "object expression", depth)?;
        let g = self.g;
        let d = depth + 1;
        Ok(match class {
            "CVarObjectExpression" => ObjExpr::Var(g.ident(g.member(s, class, "1"))),
            "CThisObjectExpression" => ObjExpr::This,
            "CNullObjectExpression" => ObjExpr::Null,
            "CFunctionObjectExpression" => ObjExpr::Call {
                object: match g.member(s, class, "1") {
                    Some(Value::Ref(Some(_))) => Some(self.boxed_obj(g.member(s, class, "1"), d)?),
                    _ => None,
                },
                name: g.ident(g.member(s, class, "2")),
                args: self.variants(g.member(s, class, "3"), d)?,
            },
            "CFloatConstObjectExpression" => ObjExpr::Float(float(g.member(s, class, "1"))),
            "CIntegerConstObjectExpression" => ObjExpr::Int(int(g.member(s, class, "1"))),
            "CStringConstObjectExpression" => ObjExpr::Str(text(g.member(s, class, "1"))),
            "CAssignmentObjectExpression" => ObjExpr::Assign {
                var: g.ident(g.member(s, class, "1")),
                value: self.boxed_obj(g.member(s, class, "2"), d)?,
            },
            "CNegObjectExpression" => ObjExpr::Neg(self.boxed_obj(g.member(s, class, "1"), d)?),
            other if g.has_owner(s, "CBinaryObjectExpression") => {
                let op = arith_op(other)
                    .ok_or_else(|| bad(format!("unknown arithmetic class `{other}`")))?;
                ObjExpr::Arith {
                    op,
                    left: self.boxed_obj(g.member(s, "CBinaryObjectExpression", "1"), d)?,
                    right: self.boxed_obj(g.member(s, "CBinaryObjectExpression", "2"), d)?,
                }
            }
            other => return Err(bad(format!("unknown object expression class `{other}`"))),
        })
    }

    fn variants(
        &mut self,
        v: Option<&Value>,
        depth: usize,
    ) -> Result<Vec<MacroVariant>, MacroReadError> {
        let mut out = Vec::new();
        for item in Self::refs(v) {
            let (class, s) = self.deref(Some(&item), "argument", depth)?;
            let g = self.g;
            out.push(match class {
                "CMacroVariantString" => MacroVariant::Str(text(g.member(s, class, "1"))),
                "CMacroVariantVar" => MacroVariant::Var(text(g.member(s, class, "1"))),
                "CMacroVariantInteger" => MacroVariant::Int(int(g.member(s, class, "1"))),
                "CMacroVariantFloat" => MacroVariant::Float(float(g.member(s, class, "1"))),
                "CMacroVariantBOOL" => MacroVariant::Bool(int(g.member(s, class, "1")) != 0),
                "CMacroVariantThis" => MacroVariant::This,
                "CMacroVariantNull" => MacroVariant::Null,
                other => return Err(bad(format!("unknown argument class `{other}`"))),
            });
        }
        Ok(out)
    }
}

fn compare_op(class: &str) -> Option<CompareOp> {
    Some(match class {
        "CIsEqualBoolExpression" => CompareOp::Eq,
        "CNotEqualBoolExpression" => CompareOp::Ne,
        "CIsLessThanBoolExpression" => CompareOp::Lt,
        "CIsLessOrEqualThanBoolExpression" => CompareOp::Le,
        "CIsGreaterThanBoolExpression" => CompareOp::Gt,
        "CIsGreaterOrEqualThanBoolExpression" => CompareOp::Ge,
        _ => return None,
    })
}

fn arith_op(class: &str) -> Option<ArithOp> {
    Some(match class {
        "CAddObjectExpression" => ArithOp::Add,
        "CSubstractObjectExpression" | "CSubtractObjectExpression" => ArithOp::Sub,
        "CMultiplyObjectExpression" => ArithOp::Mul,
        "CDivideObjectExpression" => ArithOp::Div,
        _ => return None,
    })
}

impl Graph<'_> {
    fn binding(&self, variant: Option<&Value>) -> Binding {
        let Some(v) = variant.and_then(Value::as_struct) else {
            return Binding::Void;
        };
        let Some((class, imp)) = self
            .member(v, "CVariant", "1")
            .and_then(Value::as_ref_id)
            .and_then(|id| self.object_struct(id))
        else {
            return Binding::Void;
        };
        match class {
            "CVariantImpHANDLE" => {
                Binding::Entity(self.member(imp, class, "1").and_then(Value::as_ref_id))
            }
            "CVariantImpMetaHandleArray" => Binding::Entities(match self.member(imp, class, "1") {
                Some(Value::List(items)) => items.iter().filter_map(Value::as_ref_id).collect(),
                _ => Vec::new(),
            }),
            "CVariantImpResourcePointer" => Binding::Resource(
                self.member(imp, class, "1")
                    .and_then(Value::as_ref_id)
                    .and_then(|id| self.files.get(&id))
                    .map(|p| (*p).to_string()),
            ),
            "CVariantImpINDEX" => Binding::Int(int(self.member(imp, class, "1"))),
            "CVariantImpFLOAT" => Binding::Float(float(self.member(imp, class, "1"))),
            "CVariantImpString" => Binding::Str(text(self.member(imp, class, "1"))),
            _ => Binding::Void,
        }
    }

    fn entity(&self, id: u32, s: &Struct) -> MacroEntityDesc {
        let program = match self
            .member(s, "CMacroEntity", "3")
            .and_then(Value::as_ref_id)
        {
            Some(pid) => match self.files.get(&pid) {
                Some(path) => ProgramRef::File((*path).to_string()),
                None if self.object_struct(pid).is_some() => ProgramRef::Embedded(pid),
                None => ProgramRef::Missing,
            },
            None => ProgramRef::Missing,
        };
        let variables = match self.member(s, "CMacroEntity", "2") {
            Some(Value::List(items)) => items
                .iter()
                .filter_map(Value::as_struct)
                .map(|ev| {
                    (
                        self.ident(self.member(ev, "CEntityVariable", "1")),
                        self.binding(self.member(ev, "CEntityVariable", "3")),
                    )
                })
                .collect(),
            _ => Vec::new(),
        };
        MacroEntityDesc {
            entity: id,
            program,
            function: self.ident(self.member(s, "CMacroEntity", "11")),
            variables,
        }
    }

    fn read_program(&self, s: &Struct) -> Result<MacroProgram, MacroReadError> {
        Walk { g: self, nodes: 0 }.program(s)
    }
}

fn open(bytes: &[u8]) -> Result<(Container<'_>, Decoded), MacroReadError> {
    let container = Container::parse(bytes).map_err(|e| bad(e.to_string()))?;
    let decoded = container.decode_objects().map_err(|e| bad(e.to_string()))?;
    Ok((container, decoded))
}

/// Every `CMacroEntity` of the world in `bytes` and every embedded program they name (module
/// docs). The entities come in the order of the world's entity list (`CWorld.1`) when it has one,
/// otherwise in file order.
///
/// # Errors
/// Only when the file itself cannot be read as a CTSEMETA object graph; a program that does not
/// parse is reported in [`MacroWorld::programs`] instead.
pub fn macro_world(bytes: &[u8]) -> Result<MacroWorld, MacroReadError> {
    let (container, decoded) = open(bytes)?;
    Ok(macro_world_of(&container, &decoded))
}

/// [`macro_world`] of a world already decoded.
#[must_use]
pub fn macro_world_in(parsed: &ParsedWld<'_>) -> MacroWorld {
    macro_world_of(&parsed.container, &parsed.decoded)
}

fn macro_world_of(container: &Container<'_>, decoded: &Decoded) -> MacroWorld {
    let g = Graph::new(container, decoded);
    let order: Vec<u32> = decoded
        .objects
        .iter()
        .find(|o| g.class(o.type_id) == "CWorld")
        .and_then(|o| o.value.as_struct())
        .and_then(|w| match g.member(w, "CWorld", "1") {
            Some(Value::List(items)) => Some(items.iter().filter_map(Value::as_ref_id).collect()),
            _ => None,
        })
        .unwrap_or_else(|| decoded.objects.iter().map(|o| o.id).collect());
    let mut out = MacroWorld::default();
    for id in order {
        let Some((class, s)) = g.object_struct(id) else {
            continue;
        };
        if class != "CMacroEntity" {
            continue;
        }
        let desc = g.entity(id, s);
        if let ProgramRef::Embedded(pid) = desc.program
            && !out.programs.contains_key(&pid)
        {
            let parsed = match g.object_struct(pid) {
                Some(("CMacroProgram", ps)) => g.read_program(ps),
                Some((other, _)) => Err(bad(format!("program object is a `{other}`"))),
                None => Err(bad(format!("program object {pid} is missing"))),
            };
            out.programs.insert(pid, parsed);
        }
        out.entities.push(desc);
    }
    out
}

/// The program of a `.mac` file (its one `CMacroProgram` object).
///
/// # Errors
/// The file is not a CTSEMETA object graph, has no `CMacroProgram`, or the program does not parse.
pub fn macro_program_file(bytes: &[u8]) -> Result<MacroProgram, MacroReadError> {
    let (container, decoded) = open(bytes)?;
    let g = Graph::new(&container, &decoded);
    let root = decoded
        .objects
        .iter()
        .find(|o| g.class(o.type_id) == "CMacroProgram")
        .and_then(|o| o.value.as_struct())
        .ok_or_else(|| bad("the file has no CMacroProgram"))?;
    g.read_program(root)
}

#[cfg(test)]
#[path = "wld_macro_tests.rs"]
mod tests;

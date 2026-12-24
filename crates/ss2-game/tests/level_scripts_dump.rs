//! A reading aid, not a check (data-gated, ignored): write each campaign level's scripts as
//! indented pseudo-code, with the entities their variables are bound to named, to
//! `$SS2_DUMP_OUT/<level>.txt` (the level's records first). `SS2_LEVEL` limits it to the levels
//! whose id contains it. Run it with `--release -- --ignored`; what it writes is the game's own
//! content, so it must stay out of the repository.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use ss2_sim::wld_macro::*;
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;

struct P {
    out: String,
}

fn var(v: &MacroVariant) -> String {
    format!("{v:?}")
}

fn obj(e: &ObjExpr) -> String {
    match e {
        ObjExpr::Var(v) => v.clone(),
        ObjExpr::This => "This".into(),
        ObjExpr::Null => "NULL".into(),
        ObjExpr::Call { object, name, args } => format!(
            "{}{}({})",
            object
                .as_ref()
                .map_or(String::new(), |o| format!("{}.", obj(o))),
            name,
            args.iter().map(var).collect::<Vec<_>>().join(", ")
        ),
        ObjExpr::Float(f) => format!("{f}"),
        ObjExpr::Int(i) => format!("{i}"),
        ObjExpr::Str(s) => format!("{s:?}"),
        ObjExpr::Assign { var, value } => format!("{var}={}", obj(value)),
        ObjExpr::Arith { op, left, right } => format!("({} {op:?} {})", obj(left), obj(right)),
        ObjExpr::Neg(x) => format!("-{}", obj(x)),
    }
}

fn cond(b: &BoolExpr) -> String {
    match b {
        BoolExpr::Event { kind, events } => format!(
            "event {kind:?}({})",
            events
                .iter()
                .map(|(o, n)| format!("{}.{n}", obj(o)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        BoolExpr::Time(t) => format!("{} sec", obj(t)),
        BoolExpr::Every(c) => format!("every ({})", cond(c)),
        BoolExpr::Counter { count, inner } => format!("{count} times ({})", cond(inner)),
        BoolExpr::True => "True".into(),
        BoolExpr::False => "False".into(),
        BoolExpr::Compare { op, left, right } => format!("{} {op:?} {}", obj(left), obj(right)),
        BoolExpr::Or(a, b) => format!("({} or {})", cond(a), cond(b)),
        BoolExpr::And(a, b) => format!("({} and {})", cond(a), cond(b)),
        BoolExpr::AndThen(a, b) => format!("({} and then {})", cond(a), cond(b)),
        BoolExpr::Not(a) => format!("not {}", cond(a)),
        BoolExpr::Object(o) => obj(o),
    }
}

impl P {
    fn block(&mut self, b: &MacroBlock, ind: usize) {
        for s in &b.statements {
            self.stmt(s, ind);
        }
    }
    fn line(&mut self, ind: usize, s: &str) {
        let _ = writeln!(self.out, "{}{s}", "  ".repeat(ind));
    }
    fn stmt(&mut self, s: &MacroStatement, ind: usize) {
        match s {
            MacroStatement::Action {
                object,
                name,
                args,
                is_async,
            } => self.line(
                ind,
                &format!(
                    "{}{}.{}({})",
                    if *is_async { "ASYNC " } else { "" },
                    obj(object),
                    name,
                    args.iter().map(var).collect::<Vec<_>>().join(", ")
                ),
            ),
            MacroStatement::Wait(c) => self.line(ind, &format!("Wait {}", cond(c))),
            MacroStatement::Assign { var, value } => {
                self.line(ind, &format!("{var} = {}", obj(value)))
            }
            MacroStatement::SendEvent { object, event } => {
                self.line(ind, &format!("Send {}.{event}", obj(object)))
            }
            MacroStatement::If { clauses, otherwise } => {
                for (i, (c, b)) in clauses.iter().enumerate() {
                    self.line(
                        ind,
                        &format!("{} ({})", if i == 0 { "If" } else { "else If" }, cond(c)),
                    );
                    self.block(b, ind + 1);
                }
                if let Some(b) = otherwise {
                    self.line(ind, "else");
                    self.block(b, ind + 1);
                }
            }
            MacroStatement::VarHint { .. } => {}
            MacroStatement::Run {
                object,
                function,
                is_async,
            } => self.line(
                ind,
                &format!(
                    "{}Run {}.{function}",
                    if *is_async { "ASYNC " } else { "" },
                    obj(object)
                ),
            ),
            MacroStatement::Foreach {
                var,
                collection,
                body,
            } => {
                self.line(ind, &format!("foreach {var} in {collection}"));
                self.block(body, ind + 1);
            }
            MacroStatement::For {
                init,
                condition,
                step,
                body,
            } => {
                self.line(
                    ind,
                    &format!("for ({}; {}; {})", obj(init), cond(condition), obj(step)),
                );
                self.block(body, ind + 1);
            }
            MacroStatement::Break => self.line(ind, "Break"),
            MacroStatement::Print { text, .. } => self.line(ind, &format!("Print {text:?}")),
            MacroStatement::ExitThread => self.line(ind, "ExitThread"),
            MacroStatement::ExitAllThreads => self.line(ind, "ExitAllThreads"),
            MacroStatement::Block(b) => {
                self.line(ind, "{");
                self.block(b, ind + 1);
                self.line(ind, "}");
            }
            MacroStatement::HandledBlock { body, handlers } => {
                self.line(ind, "{");
                self.block(body, ind + 1);
                self.line(ind, "}");
                for h in handlers {
                    self.line(ind, &format!("On {}", cond(&h.condition)));
                    self.block(&h.body, ind + 1);
                }
            }
            MacroStatement::Error => {}
        }
    }
    fn program(&mut self, p: &MacroProgram) {
        for f in &p.functions {
            self.line(1, &format!("func {} [{}]", f.name, f.class));
            self.block(&f.body, 2);
            for h in &f.handlers {
                self.line(2, &format!("On {}", cond(&h.condition)));
                self.block(&h.body, 3);
            }
        }
    }
}

#[test]
#[ignore = "a reading aid: run with --release -- --ignored"]
fn level_scripts_are_written_as_text() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let only = std::env::var("SS2_LEVEL").unwrap_or_default();
    let Ok(out_dir) = std::env::var("SS2_DUMP_OUT") else {
        eprintln!("SS2_DUMP_OUT names the folder to write to");
        return;
    };
    for level in discover_levels(&vfs)
        .unwrap()
        .into_iter()
        .filter(|l| l.id.contains(&only))
    {
        let bytes = vfs.read(&level.wld).unwrap();
        let records = ss2_sim::wld_records::world_records(&bytes).unwrap();
        let names: BTreeMap<u32, String> = records
            .iter()
            .map(|r| (r.id, format!("{}#{}:{}", r.name, r.id, r.class)))
            .collect();
        let mw = macro_world(&bytes).unwrap();
        let mut p = P { out: String::new() };
        for e in &mw.entities {
            let me = names.get(&e.entity).cloned().unwrap_or_default();
            p.line(
                0,
                &format!(
                    "== macro entity {me} fn {} program {:?}",
                    e.function, e.program
                ),
            );
            for (n, b) in &e.variables {
                let shown = match b {
                    Binding::Entity(Some(i)) => names.get(i).cloned().unwrap_or(format!("#{i}")),
                    Binding::Entities(v) => format!(
                        "[{}]",
                        v.iter()
                            .map(|i| names.get(i).cloned().unwrap_or(format!("#{i}")))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    other => format!("{other:?}"),
                };
                p.line(1, &format!("{n} = {shown}"));
            }
            match &e.program {
                ProgramRef::Embedded(id) => match mw.programs.get(id) {
                    Some(Ok(prog)) => p.program(prog),
                    other => p.line(1, &format!("program: {other:?}")),
                },
                ProgramRef::File(f) => {
                    let path = f.replace('\\', "/");
                    let bytes = ss2_vfs::VfsPath::new(&path)
                        .ok()
                        .and_then(|p| vfs.read(&p).ok());
                    match bytes.and_then(|b| macro_program_file(&b).ok()) {
                        Some(prog) => p.program(&prog),
                        None => p.line(1, &format!("file {f} unreadable")),
                    }
                }
                ProgramRef::Missing => {}
            }
        }
        // Entities with names, for reference.
        let mut o = format!("# records of {}\n", level.id);
        for r in &records {
            let _ = writeln!(o, "{} {} {} parent {:?}", r.id, r.class, r.name, r.parent);
        }
        o.push_str(&p.out);
        std::fs::write(format!("{out_dir}/{}.txt", level.id), o).unwrap();
    }
}

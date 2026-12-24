//! Tests of the macro tree reader on hand-built CTSEMETA files (no game data): the spec's own test
//! vector (`docs/re/wld-macro.md`, `PlatformControl.mac`) laid out as a tiny world, a `.mac`-style
//! file, broken references and a mutation sweep for fuzz safety.

use ss2_testkit::fixtures::ctsemeta::{MetaBuilder, ObjectBytes, TypeBlock};

use super::*;

// Type ids of the fixture.
const INDEX: u32 = 1;
const IDENT: u32 = 2;
const FLOAT: u32 = 3;
const BOOL: u32 = 4;
const CSTRING: u32 = 5;
const ENUM: u32 = 6;
const PTR: u32 = 7;
const DCON: u32 = 8;
const SSAR_STR: u32 = 9;
const CODE: u32 = 10;
const STMT: u32 = 11;
const BLOCK: u32 = 12;
const NEWLINE: u32 = 13;
const WAIT: u32 = 14;
const ACTION: u32 = 15;
const NOTIFY: u32 = 16;
const HANDLER: u32 = 17;
const BOOLX: u32 = 18;
const FALSE: u32 = 19;
const EVERY: u32 = 20;
const EVENT: u32 = 21;
const SINGLE: u32 = 22;
const SSAR_SINGLE: u32 = 23;
const OBJX: u32 = 24;
const VAR: u32 = 25;
const TIME: u32 = 26;
const FCONST: u32 = 27;
const VSTRING: u32 = 28;
const FUNCTION: u32 = 29;
const PROGRAM: u32 = 30;
const MACRO_ENTITY: u32 = 31;
const ENTITY_VAR: u32 = 32;
const VARIANT: u32 = 33;
const IMP_HANDLE: u32 = 34;
const META_HANDLE: u32 = 35;
const SSAR_VARS: u32 = 36;
const WORLD: u32 = 37;
const DETECTOR: u32 = 38;
const THIS: u32 = 39;
const MYSTERY: u32 = 40;

fn class(id: u32, name: &str, parent: Option<u32>, members: &[(&str, u32)]) -> TypeBlock {
    TypeBlock::class(id, name, 2, 5, parent, members)
}

fn types(meta: &mut MetaBuilder) {
    meta.type_block(TypeBlock::primitive(INDEX, "INDEX", 4, 4));
    meta.type_block(TypeBlock::primitive(IDENT, "IDENT", 4, 4));
    meta.type_block(TypeBlock::primitive(FLOAT, "FLOAT", 4, 4));
    meta.type_block(TypeBlock::primitive(BOOL, "BOOL", 4, 4));
    meta.type_block(TypeBlock::short(CSTRING, "CString", 0, 2, INDEX));
    meta.type_block(TypeBlock::enumeration(ENUM, "EEventExpressionType", 4));
    meta.type_block(TypeBlock::pointer(PTR, "CObject*", CODE));
    meta.type_block(TypeBlock::dynamic_container(
        DCON,
        "CDynamicContainer<CObject>",
        CODE,
    ));
    meta.type_block(TypeBlock::short(
        SSAR_STR,
        "CStaticStackArray<CString>",
        0,
        7,
        CSTRING,
    ));
    meta.type_block(class(CODE, "CMacroCodeSegment", None, &[("1", INDEX)]));
    meta.type_block(class(STMT, "CMacroStatement", Some(CODE), &[("2", PTR)]));
    meta.type_block(class(
        BLOCK,
        "CMacroStatementBlock",
        Some(STMT),
        &[("1", DCON), ("2", DCON), ("3", BOOL)],
    ));
    meta.type_block(class(NEWLINE, "CMacroStatementNewLine", Some(STMT), &[]));
    meta.type_block(class(
        WAIT,
        "CMacroStatementWait",
        Some(STMT),
        &[("1", PTR)],
    ));
    meta.type_block(class(
        ACTION,
        "CObjectActionStatement",
        Some(STMT),
        &[("1", PTR), ("2", IDENT), ("3", SSAR_STR), ("4", DCON)],
    ));
    meta.type_block(class(
        NOTIFY,
        "CMacroStatementNotify",
        Some(STMT),
        &[("1", PTR), ("2", IDENT)],
    ));
    meta.type_block(class(
        HANDLER,
        "COnHandler",
        Some(CODE),
        &[("1", PTR), ("2", PTR)],
    ));
    meta.type_block(class(BOOLX, "CBoolMacroExpression", Some(CODE), &[]));
    meta.type_block(class(FALSE, "CFalseMacroExpression", Some(BOOLX), &[]));
    meta.type_block(class(
        EVERY,
        "CEveryMacroExpression",
        Some(BOOLX),
        &[("1", PTR)],
    ));
    meta.type_block(class(
        EVENT,
        "CEventBoolExpression",
        Some(BOOLX),
        &[
            ("1", PTR),
            ("2", IDENT),
            ("3", BOOL),
            ("4", ENUM),
            ("5", SSAR_SINGLE),
        ],
    ));
    meta.type_block(class(
        SINGLE,
        "CSingleEvent",
        None,
        &[("1", PTR), ("2", IDENT)],
    ));
    meta.type_block(TypeBlock::short(
        SSAR_SINGLE,
        "CStaticStackArray<CSingleEvent>",
        0,
        7,
        SINGLE,
    ));
    meta.type_block(class(OBJX, "CObjectExpression", Some(CODE), &[]));
    meta.type_block(class(
        VAR,
        "CVarObjectExpression",
        Some(OBJX),
        &[("1", IDENT)],
    ));
    meta.type_block(class(
        TIME,
        "CTimeMacroExpression",
        Some(BOOLX),
        &[("1", FLOAT), ("2", PTR)],
    ));
    meta.type_block(class(
        FCONST,
        "CFloatConstObjectExpression",
        Some(OBJX),
        &[("1", FLOAT)],
    ));
    meta.type_block(class(
        VSTRING,
        "CMacroVariantString",
        None,
        &[("1", CSTRING)],
    ));
    meta.type_block(class(
        FUNCTION,
        "CMacroFunction",
        None,
        &[("1", PTR), ("2", IDENT), ("3", IDENT)],
    ));
    meta.type_block(class(
        PROGRAM,
        "CMacroProgram",
        None,
        &[("2", DCON), ("4", INDEX)],
    ));
    meta.type_block(class(
        MACRO_ENTITY,
        "CMacroEntity",
        None,
        &[("2", SSAR_VARS), ("3", PTR), ("11", IDENT)],
    ));
    meta.type_block(class(
        ENTITY_VAR,
        "CEntityVariable",
        None,
        &[("1", IDENT), ("3", VARIANT)],
    ));
    meta.type_block(class(VARIANT, "CVariant", None, &[("1", PTR)]));
    meta.type_block(class(
        IMP_HANDLE,
        "CVariantImpHANDLE",
        None,
        &[("1", META_HANDLE)],
    ));
    meta.type_block(class(META_HANDLE, "CMetaHandle", None, &[]));
    meta.type_block(TypeBlock::short(
        SSAR_VARS,
        "CStaticStackArray<CEntityVariable>",
        0,
        7,
        ENTITY_VAR,
    ));
    meta.type_block(class(WORLD, "CWorld", None, &[("1", DCON)]));
    meta.type_block(class(DETECTOR, "CDetectorAreaEntity", None, &[]));
    meta.type_block(class(THIS, "CThisObjectExpression", Some(OBJX), &[]));
    meta.type_block(class(MYSTERY, "CMacroStatementMystery", Some(STMT), &[]));
}

fn code(id: i32) -> ObjectBytes {
    ObjectBytes::new().i32(id)
}

fn stmt(id: i32, parent: Option<u32>) -> ObjectBytes {
    code(id).object_ref(parent)
}

/// The spec's test vector (`wld-macro.md`, `PlatformControl.mac`) as a world: a macro entity
/// binding `PlatformDetector`/`PlatformMover` to two placed entities, running `Main`. `body_extra`
/// adds extra statement object ids to the body (after the vector's own three).
fn platform_world(body_extra: &[u32], extra: impl FnOnce(&mut MetaBuilder)) -> Vec<u8> {
    let mut meta = MetaBuilder::new();
    types(&mut meta);
    let main = meta.identifier("Main");
    let activated = meta.identifier("Activated");
    let play = meta.identifier("PlayAnimWait");
    let recharge = meta.identifier("Recharge");
    let detector = meta.identifier("PlatformDetector");
    let mover = meta.identifier("PlatformMover");

    meta.object(
        100,
        WORLD,
        ObjectBytes::new()
            .dynamic_container(&[200, 201, 202])
            .finish(),
    );
    meta.object(
        200,
        MACRO_ENTITY,
        ObjectBytes::new()
            .array_header(b"SSAR", 2)
            .u32(detector)
            .object_ref(Some(300))
            .u32(mover)
            .object_ref(Some(301))
            .object_ref(Some(400))
            .u32(main)
            .finish(),
    );
    meta.object(201, DETECTOR, Vec::new());
    meta.object(202, DETECTOR, Vec::new());
    meta.object(
        300,
        IMP_HANDLE,
        ObjectBytes::new().object_ref(Some(201)).finish(),
    );
    meta.object(
        301,
        IMP_HANDLE,
        ObjectBytes::new().object_ref(Some(202)).finish(),
    );
    meta.object(
        400,
        PROGRAM,
        ObjectBytes::new()
            .dynamic_container(&[401])
            .i32(76)
            .finish(),
    );
    meta.object(
        401,
        FUNCTION,
        ObjectBytes::new()
            .object_ref(Some(410))
            .u32(main)
            .u32(0)
            .finish(),
    );
    let mut body = vec![411, 412, 414];
    body.extend_from_slice(body_extra);
    meta.object(
        410,
        BLOCK,
        stmt(64, None)
            .dynamic_container(&body)
            .dynamic_container(&[420])
            .u32(1)
            .finish(),
    );
    meta.object(411, NEWLINE, stmt(72, Some(410)).finish());
    meta.object(
        412,
        WAIT,
        stmt(73, Some(410)).object_ref(Some(413)).finish(),
    );
    meta.object(413, FALSE, code(74).finish());
    meta.object(414, NEWLINE, stmt(75, Some(410)).finish());
    meta.object(
        420,
        HANDLER,
        code(65)
            .object_ref(Some(421))
            .object_ref(Some(430))
            .finish(),
    );
    meta.object(421, EVERY, code(66).object_ref(Some(422)).finish());
    meta.object(
        422,
        EVENT,
        code(67)
            .object_ref(None)
            .u32(0)
            .u32(0)
            .u32(0)
            .array_header(b"SSAR", 1)
            .object_ref(Some(423))
            .u32(activated)
            .finish(),
    );
    meta.object(423, VAR, code(-1).u32(detector).finish());
    meta.object(
        430,
        BLOCK,
        stmt(68, None)
            .dynamic_container(&[431, 432, 433])
            .dynamic_container(&[])
            .u32(0)
            .finish(),
    );
    meta.object(
        431,
        ACTION,
        stmt(69, Some(430))
            .object_ref(Some(434))
            .u32(play)
            .array_header(b"SSAR", 0)
            .dynamic_container(&[435])
            .finish(),
    );
    meta.object(434, VAR, code(-1).u32(mover).finish());
    meta.object(435, VSTRING, ObjectBytes::new().cstring("Default").finish());
    meta.object(
        432,
        ACTION,
        stmt(70, Some(430))
            .object_ref(Some(436))
            .u32(recharge)
            .array_header(b"SSAR", 0)
            .dynamic_container(&[])
            .finish(),
    );
    meta.object(436, VAR, code(-1).u32(detector).finish());
    meta.object(433, NEWLINE, stmt(71, Some(430)).finish());
    extra(&mut meta);
    meta.build().expect("the fixture is a valid container")
}

fn expected_program() -> MacroProgram {
    MacroProgram {
        functions: vec![MacroFunction {
            name: "Main".into(),
            class: String::new(),
            body: MacroBlock {
                id: 64,
                statements: vec![MacroStatement::Wait(BoolExpr::False)],
            },
            handlers: vec![MacroHandler {
                id: 65,
                condition: BoolExpr::Every(Box::new(BoolExpr::Event {
                    kind: EventKind::Single,
                    events: vec![(ObjExpr::Var("PlatformDetector".into()), "Activated".into())],
                })),
                body: MacroBlock {
                    id: 68,
                    statements: vec![
                        MacroStatement::Action {
                            object: ObjExpr::Var("PlatformMover".into()),
                            name: "PlayAnimWait".into(),
                            args: vec![MacroVariant::Str("Default".into())],
                            is_async: false,
                        },
                        MacroStatement::Action {
                            object: ObjExpr::Var("PlatformDetector".into()),
                            name: "Recharge".into(),
                            args: vec![],
                            is_async: false,
                        },
                    ],
                },
            }],
        }],
    }
}

#[test]
fn the_spec_test_vector_reads_into_the_expected_tree() {
    let world = macro_world(&platform_world(&[], |_| {})).unwrap();
    assert_eq!(world.entities.len(), 1);
    let e = &world.entities[0];
    assert_eq!(e.entity, 200);
    assert_eq!(e.function, "Main");
    assert_eq!(e.program, ProgramRef::Embedded(400));
    assert_eq!(
        e.variables,
        vec![
            ("PlatformDetector".to_string(), Binding::Entity(Some(201))),
            ("PlatformMover".to_string(), Binding::Entity(Some(202))),
        ]
    );
    assert_eq!(world.programs[&400], Ok(expected_program()));
}

#[test]
fn a_timed_wait_and_a_send_event_read() {
    let bytes = platform_world(&[500, 503], |meta| {
        let finished = meta.identifier("Finished");
        meta.object(
            500,
            WAIT,
            stmt(80, Some(410)).object_ref(Some(501)).finish(),
        );
        meta.object(501, TIME, code(81).f32(3e38).object_ref(Some(502)).finish());
        meta.object(502, FCONST, code(-1).f32(3.0).finish());
        meta.object(
            503,
            NOTIFY,
            stmt(82, Some(410))
                .object_ref(Some(504))
                .u32(finished)
                .finish(),
        );
        meta.object(504, THIS, code(-1).finish());
    });
    let world = macro_world(&bytes).unwrap();
    let program = world.programs[&400].as_ref().unwrap();
    let body = &program.functions[0].body.statements;
    assert_eq!(
        body[1..],
        [
            MacroStatement::Wait(BoolExpr::Time(ObjExpr::Float(3.0))),
            MacroStatement::SendEvent {
                object: ObjExpr::This,
                event: "Finished".into()
            },
        ]
    );
}

/// T09-863: a block inside a function that has handlers of its own keeps them, and so does the
/// block of a handler.
#[test]
fn a_nested_block_keeps_its_own_handlers() {
    let inner = |meta: &mut MetaBuilder, id: u32, own: &[u32]| {
        meta.object(
            id,
            BLOCK,
            stmt(id as i32, Some(410))
                .dynamic_container(&[411])
                .dynamic_container(own)
                .u32(1)
                .finish(),
        );
    };
    let handler = |meta: &mut MetaBuilder, id: u32, body: u32| {
        meta.object(
            id,
            HANDLER,
            code(id as i32)
                .object_ref(Some(413))
                .object_ref(Some(body))
                .finish(),
        );
    };
    let bytes = platform_world(&[500], |meta| {
        inner(meta, 500, &[501]);
        handler(meta, 501, 502);
        inner(meta, 502, &[503]);
        handler(meta, 503, 504);
        inner(meta, 504, &[]);
    });
    let world = macro_world(&bytes).unwrap();
    let program = world.programs[&400].as_ref().unwrap();
    let empty = |id| MacroBlock {
        id,
        statements: vec![],
    };
    let handled = |id, own, body| MacroStatement::HandledBlock {
        body: empty(id),
        handlers: vec![MacroHandler {
            id: own,
            condition: BoolExpr::False,
            body,
        }],
    };
    let of_the_handler = MacroBlock {
        id: 502,
        statements: vec![handled(502, 503, empty(504))],
    };
    assert_eq!(
        program.functions[0].body.statements[1..],
        [handled(500, 501, of_the_handler)]
    );
    assert_eq!(
        program.functions[0].handlers.len(),
        1,
        "the function's own stay its own"
    );
}

#[test]
fn an_unknown_statement_class_fails_that_program_loudly_but_not_the_file() {
    let bytes = platform_world(&[500], |meta| {
        meta.object(500, MYSTERY, stmt(80, Some(410)).finish());
    });
    let world = macro_world(&bytes).unwrap();
    assert_eq!(world.entities.len(), 1, "the entity is still read");
    let err = world.programs[&400].clone().unwrap_err();
    assert!(err.0.contains("CMacroStatementMystery"), "{err}");
}

#[test]
fn a_dangling_or_cyclic_reference_is_an_error_not_a_crash() {
    // Dangling: a statement id that names no object.
    let world = macro_world(&platform_world(&[999], |_| {})).unwrap();
    assert!(world.programs[&400].is_err());
    // Cyclic: a block whose statement list holds the block itself.
    let bytes = platform_world(&[410], |_| {});
    let world = macro_world(&bytes).unwrap();
    let err = world.programs[&400].clone().unwrap_err();
    assert!(
        err.0.contains("deeper") || err.0.contains("tree objects"),
        "{err}"
    );
}

#[test]
fn a_mac_file_reads_its_root_program() {
    // The world fixture also holds exactly one CMacroProgram; a `.mac` file is that alone.
    let program = macro_program_file(&platform_world(&[], |_| {})).unwrap();
    assert_eq!(program, expected_program());
    assert!(macro_program_file(b"not a container").is_err());
}

#[test]
fn mutated_files_never_panic() {
    // A tiny deterministic mutation sweep (fuzz safety without libFuzzer): flip, zero and
    // truncate bytes all over the fixture and read it each time.
    let base = platform_world(&[], |_| {});
    let mut state: u32 = 0x1234_5678;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    for _ in 0..1500 {
        let mut bytes = base.clone();
        for _ in 0..1 + next() % 4 {
            let at = next() as usize % bytes.len();
            bytes[at] = match next() % 3 {
                0 => bytes[at] ^ (1 << (next() % 8)),
                1 => 0,
                _ => 0xFF,
            };
        }
        if next() % 8 == 0 {
            bytes.truncate(next() as usize % bytes.len());
        }
        let _ = macro_world(&bytes);
        let _ = macro_program_file(&bytes);
    }
}

#[test]
fn the_macro_graph_of_a_decoded_world_is_the_one_of_its_bytes() {
    let bytes = platform_world(&[], |_| {});
    let parsed = crate::wld_records::ParsedWld::parse(&bytes).unwrap();
    let world = macro_world_in(&parsed);
    assert!(!world.entities.is_empty() && !world.programs.is_empty());
    assert_eq!(world, macro_world(&bytes).unwrap());
}

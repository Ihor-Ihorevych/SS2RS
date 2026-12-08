use ss2_shaderxlat::{ProgramKind, ShaderLibrary, ShaderLibraryError, ShaderStage};

#[test]
fn indexes_exact_labels_and_families_in_source_order() {
    let library = ShaderLibrary::parse(concat!(
        "Example_PP20_Overlay:\r\n",
        "  CTps.2.0\r\n",
        "  END\r\n",
        "Other_VP_Base:\r\n",
        "Example_VP2_2Layers_Detail: // optional comment\r\n",
        "  CTvs.1.1\r\n",
        "  END\r\n",
        "Example_PP11_Overlay:\r\n",
        "  ps.1.1\r\n",
        "  END\r\n",
        "example_PP20_Overlay:",
    ))
    .unwrap();

    let labels: Vec<_> = library
        .programs()
        .iter()
        .map(|program| program.label)
        .collect();
    assert_eq!(
        labels,
        [
            "Example_PP20_Overlay",
            "Other_VP_Base",
            "Example_VP2_2Layers_Detail",
            "Example_PP11_Overlay",
            "example_PP20_Overlay",
        ]
    );
    let pixels: Vec<_> = library
        .family_programs("Example", ShaderStage::Pixel)
        .map(|program| program.label)
        .collect();
    assert_eq!(pixels, ["Example_PP20_Overlay", "Example_PP11_Overlay"]);
    assert_eq!(
        library
            .family_programs("EXAMPLE", ShaderStage::Pixel)
            .count(),
        0
    );
    assert!(library.get("Example_PP20_overlay").is_none());

    let vertex = library.get("Example_VP2_2Layers_Detail").unwrap();
    assert_eq!(vertex.family, "Example");
    assert_eq!(vertex.stage, ShaderStage::Vertex);
    assert_eq!(vertex.model_suffix, "2");
    assert_eq!(vertex.variant, "2Layers_Detail");
    assert_eq!(vertex.line, 5);
    assert_eq!(vertex.body, "  CTvs.1.1\r\n  END\r\n");
    assert_eq!(
        vertex.kind,
        ProgramKind::Header {
            version: "CTvs.1.1"
        }
    );
    assert_eq!(
        library.get("Example_PP11_Overlay").unwrap().kind,
        ProgramKind::Header { version: "ps.1.1" }
    );
}

#[test]
fn comments_do_not_supply_program_labels_or_version_tags() {
    let library = ShaderLibrary::parse(concat!(
        "// Example_VP_FakeLine:\n",
        "/*\n",
        "Example_VP_FakePreamble:\n",
        "*/\n",
        "Example_VP_Part: /* label comment */\n",
        "  // CTvs.1.1\n",
        "  /* CTvs.1.1\n",
        "Example_VP_FakeBody:\n",
        "  */\n",
        "  opaque instruction\n",
        "  END\n",
        "Example_PP1_Stub:\n",
        "  /* no body */\n",
        "  // END\n",
        "Example_PP14_Header:\n",
        "  /* documentation */ CTps.1.4 // trailing comment\n",
        "  END",
    ))
    .unwrap();

    assert_eq!(library.programs().len(), 3);
    assert_eq!(
        library.get("Example_VP_Part").unwrap().kind,
        ProgramKind::Fragment
    );
    let stub = library.get("Example_PP1_Stub").unwrap();
    assert_eq!(stub.kind, ProgramKind::EmptyStub);
    assert_eq!(stub.model_suffix, "1");
    assert_eq!(
        library.get("Example_PP14_Header").unwrap().kind,
        ProgramKind::Header {
            version: "CTps.1.4"
        }
    );
}

#[test]
fn accepts_every_documented_stage_suffix() {
    for stage in ["VP", "PP"] {
        for suffix in ["", "1", "2", "11", "14", "20"] {
            let label = format!("Example_{stage}{suffix}_Variant");
            let input = format!("{label}:");
            let library = ShaderLibrary::parse(&input).unwrap();
            assert_eq!(library.get(&label).unwrap().model_suffix, suffix);
        }
    }
}

#[test]
fn keeps_instruction_line_prefixes_inside_the_program() {
    let library = ShaderLibrary::parse(concat!(
        "Example_PP2_First:\n",
        "CTps.2.0\n",
        "mark: opaque instruction\n",
        "END\n",
        "Example_PP2_Second:",
    ))
    .unwrap();

    assert_eq!(library.programs().len(), 2);
    assert_eq!(
        library.get("Example_PP2_First").unwrap().body,
        "CTps.2.0\nmark: opaque instruction\nEND\n"
    );
}

#[test]
fn preserves_multiline_comments_at_label_boundaries_in_raw_bodies() {
    let library = ShaderLibrary::parse(concat!(
        "Example_VP_First: /* note\n",
        "finish note */\n",
        "CTvs.1.1\n",
        "END\n",
        "/* separator\n",
        "finish separator */ Example_VP_Second:",
    ))
    .unwrap();

    assert_eq!(
        library.get("Example_VP_First").unwrap().body,
        " /* note\nfinish note */\nCTvs.1.1\nEND\n/* separator\nfinish separator */ "
    );
    assert_eq!(
        library.get("Example_VP_Second").unwrap().kind,
        ProgramKind::EmptyStub
    );
}

#[test]
fn reports_duplicate_labels_with_both_line_numbers() {
    let result = ShaderLibrary::parse("Example_VP_Base:\n\nExample_VP_Base: // duplicate");
    assert_eq!(
        result.unwrap_err(),
        ShaderLibraryError::DuplicateLabel {
            label: "Example_VP_Base".into(),
            first_line: 1,
            line: 3,
        }
    );
}

#[test]
fn reports_malformed_labels_and_unclosed_block_comments() {
    for line in [
        "Example_VP99_Base:",
        "Example_XP_Base:",
        "Example_VP:",
        "Example_VP_:",
        "Example_VP_?:",
        "Example_VP_Base: trailing code",
    ] {
        let input = format!("Example_VP_Header:\n{line}\n");
        assert_eq!(
            ShaderLibrary::parse(&input).unwrap_err(),
            ShaderLibraryError::MalformedLabel { line: 2 }
        );
    }
    assert_eq!(
        ShaderLibrary::parse("// example\n/* unfinished\nExample_VP_Hidden:").unwrap_err(),
        ShaderLibraryError::UnclosedBlockComment { line: 2 }
    );
}

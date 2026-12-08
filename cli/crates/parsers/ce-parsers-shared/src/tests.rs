use super::*;

struct DummyParser;

impl LanguageParser for DummyParser {
    fn name(&self) -> &'static str {
        "dummy"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["dm", "DM2"]
    }

    fn filenames(&self) -> &'static [&'static str] {
        &["Dummyfile"]
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));
        Ok(pf)
    }
}

#[test]
fn deterministic_ids_match_v7_conventions() {
    assert_eq!(ids::workspace_id(), "ws");
    assert_eq!(
        ids::file_id("cli\\src\\Core\\Foo.cs"),
        "ws:f:cli/src/Core/Foo.cs"
    );
    assert_eq!(
        ids::project_id("cli/src/Core/CodeExplorer.Analysis/"),
        "ws:p:cli/src/Core/CodeExplorer.Analysis:"
    );
    assert_eq!(
        ids::package_id("NuGet", "JetBrains.Annotations"),
        "ws:pkg:nuget:jetbrains.annotations"
    );
    assert_eq!(
        ids::type_id("src/lib.rs", "GraphStore"),
        "ws:sym:src/lib.rs:Type:GraphStore"
    );
    assert_eq!(
        ids::function_id("src/lib.rs", "open"),
        "ws:sym:src/lib.rs:Function:open"
    );
    assert_eq!(
        ids::function_id_with_line("src/lib.rs", "open", 42),
        "ws:sym:src/lib.rs:Function:open:42"
    );
    assert_eq!(
        ids::scope_id("src/lib.rs", "catch", 10, 5),
        "ws:scope:src/lib.rs:catch:10:5"
    );
    assert_eq!(ids::table_id("Users"), "ws:tbl:users");
    assert_eq!(
        ids::table_id_with_schema(Some("dbo"), "Users"),
        "ws:db:default:dbo:ds:dbo:tbl:users"
    );
}

#[test]
fn registry_dispatches_by_extension_and_filename() {
    let mut reg = ParserRegistry::new();
    reg.register(DummyParser);

    assert_eq!(reg.len(), 1);
    assert!(reg.get_by_extension("dm").is_some());
    assert!(reg.get_by_extension(".DM").is_some());
    assert!(reg.get_by_extension("dm2").is_some());
    assert!(reg.get_for_path("src/app.dm").is_some());
    assert!(reg.get_for_path("docker/Dummyfile").is_some());
    assert!(reg.get_for_path("docker/dummyfile").is_some());
    assert!(reg.get_for_path("src/unknown.xyz").is_none());

    let ctx = ParseContext::new("src/test.dm", "line1\nline2\n");
    let parsed = reg.parse(&ctx).expect("matched").expect("parsed");
    assert_eq!(parsed.nodes.len(), 1);
    assert_eq!(parsed.nodes[0].id, "ws:f:src/test.dm");
    assert_eq!(parsed.nodes[0].prop("line_count"), Some(&serde_json::json!(2)));
}

#[test]
fn node_properties_serialize_cleanly() {
    let empty = ExtractedNode::new("id1", NodeKind::Type, "Foo");
    assert_eq!(empty.properties_json(), "{}");

    let rich = ExtractedNode::new("id2", NodeKind::Function, "bar")
        .with_line_range(10, 25)
        .with_complexity(4)
        .with_visibility("public");
    let json: serde_json::Value = serde_json::from_str(&rich.properties_json()).unwrap();
    assert_eq!(json["start_line"], 10);
    assert_eq!(json["end_line"], 25);
    assert_eq!(json["line_count"], 16);
    assert_eq!(json["cyclomatic_complexity"], 4);
    assert_eq!(json["visibility"], "public");
}

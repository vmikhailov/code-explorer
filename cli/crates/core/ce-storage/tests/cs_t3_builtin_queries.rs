//! Tier-3 built-in Cypher queries tests ported from `CodeExplorer.Tests/BuiltInQueriesTests.cs`
//! (11 tests executed against seeded `GraphStore`s; full workspace-indexed E2E belongs in M5 `ce-cli`).

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::collections::BTreeMap;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::GraphStore;
use serde_json::Value;

const Q_GET_PROJECT_ENTRY_POINTS: &str = r#"MATCH (ep)-[:DECLARED_IN]->(p:Project)
WHERE (ep:Endpoint OR ep:EntryPoint)
  AND ($projectName IS NULL OR $projectName = '' OR p.name = $projectName)
OPTIONAL MATCH (ep)-[:TRIGGERS|IMPLEMENTED_BY]->(func:Function)
OPTIONAL MATCH (ep)-[:EXPOSED_BY]->(class:Type)
OPTIONAL MATCH (func)-[:DECLARED_IN]->(f:File)
RETURN coalesce(func.name, ep.name) AS entryPoint,
       coalesce(func.symbol, ep.symbol) AS symbol,
       coalesce(class.name, '') AS className,
       coalesce(f.path, func.file_path, ep.file_path, ep.path, '') AS filePath,
       coalesce(func.start_line, ep.start_line, 0) AS startLine,
       coalesce(ep.route, ep.route_template, '') AS route,
       coalesce(ep.http_method, '') AS httpMethod,
       coalesce(ep.protocol, 'REST') AS protocol,
       coalesce(ep.request_type, '') AS requestType,
       coalesce(ep.response_type, '') AS responseType,
       coalesce(ep.operation_type, '') AS operationType,
       coalesce(ep.is_anonymous, false) AS isAnonymous,
       coalesce(ep.required_roles, '') AS requiredRoles"#;

const Q_FIND_REFACTOR_GOD_OBJECTS: &str = r#"MATCH (p:Project)<-[:BELONGS_TO]-(ps:ProjectSyntax)-[:CONTAINS]->(c:Type {kind: 'class'})
WHERE ($projectName IS NULL OR $projectName = '' OR p.name = $projectName)
  AND (c.is_test IS NULL OR c.is_test = false)
OPTIONAL MATCH (c)-[:DECLARED_IN]->(f:File)
WHERE f IS NULL OR coalesce(f.artifact_role, 'source') <> 'vendor'
MATCH (c)-[:HAS_METHOD|HAS_MEMBER]->(member)
WITH c, f, count(member) AS memberCount WHERE memberCount > 15
RETURN c.name AS name, 'Class' AS type, coalesce(f.path, c.file_path, '') AS filePath, 'god_object' AS anomalyType, memberCount AS metricValue, c.symbol AS symbol
ORDER BY memberCount DESC LIMIT 20"#;

const Q_FIND_REFACTOR_DEAD_CODE: &str = r#"MATCH (p:Project)<-[:BELONGS_TO]-(ps:ProjectSyntax)-[:CONTAINS]->(item)
WHERE ($projectName IS NULL OR $projectName = '' OR p.name = $projectName)
  AND (item:Function OR item:Type)
  AND (item.is_test IS NULL OR item.is_test = false)
  AND item.name <> '<module_init>'
  AND NOT item.name STARTS WITH 'Jest:'
OPTIONAL MATCH (item)-[:DECLARED_IN]->(f:File)
OPTIONAL MATCH (caller)-[:CALLS|USES_TYPE|INSTANTIATES|IMPLEMENTS|INHERITS_FROM|EXPOSED_BY|IMPLEMENTED_BY|OF_TYPE]->(item)
WITH f, item, caller
WHERE caller IS NULL
  AND NOT (item:Function AND item.name IN ['main', 'init'] AND coalesce(f.path, '') ENDS WITH '.go')
  AND (f IS NULL OR coalesce(f.artifact_role, 'source') <> 'vendor')
  AND NOT coalesce(f.path, '') CONTAINS '.config.'
  AND NOT coalesce(f.path, '') CONTAINS 'jest.setup'
  AND NOT coalesce(f.path, '') CONTAINS 'jest.env'
  AND NOT coalesce(f.path, '') ENDS WITH '.d.ts'
  AND NOT (
    item.name IN ['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS']
    AND (
      coalesce(f.path, '') ENDS WITH '/route.ts'
      OR coalesce(f.path, '') ENDS WITH '/route.tsx'
      OR coalesce(f.path, '') ENDS WITH '/route.js'
      OR coalesce(f.path, '') ENDS WITH '/route.jsx'
      OR coalesce(f.path, '') IN ['route.ts', 'route.tsx', 'route.js', 'route.jsx']
    )
  )
  AND NOT item.name IN [
    'generateMetadata', 'generateStaticParams', 'generateViewport',
    'generateImageMetadata', 'generateSitemaps',
    'getServerSideProps', 'getStaticProps', 'getStaticPaths',
    'middleware', 'proxy', 'register', 'onRequestError'
  ]
  AND NOT (
    item:Function
    AND item.is_exported = true
    AND (
      coalesce(f.path, '') ENDS WITH '/page.tsx' OR coalesce(f.path, '') ENDS WITH '/page.ts' OR coalesce(f.path, '') ENDS WITH '/page.jsx' OR coalesce(f.path, '') ENDS WITH '/page.js'
      OR coalesce(f.path, '') ENDS WITH '/layout.tsx' OR coalesce(f.path, '') ENDS WITH '/layout.ts' OR coalesce(f.path, '') ENDS WITH '/layout.jsx' OR coalesce(f.path, '') ENDS WITH '/layout.js'
      OR coalesce(f.path, '') ENDS WITH '/template.tsx' OR coalesce(f.path, '') ENDS WITH '/template.ts' OR coalesce(f.path, '') ENDS WITH '/template.jsx' OR coalesce(f.path, '') ENDS WITH '/template.js'
      OR coalesce(f.path, '') ENDS WITH '/loading.tsx' OR coalesce(f.path, '') ENDS WITH '/loading.ts' OR coalesce(f.path, '') ENDS WITH '/loading.jsx' OR coalesce(f.path, '') ENDS WITH '/loading.js'
      OR coalesce(f.path, '') ENDS WITH '/error.tsx' OR coalesce(f.path, '') ENDS WITH '/error.ts' OR coalesce(f.path, '') ENDS WITH '/error.jsx' OR coalesce(f.path, '') ENDS WITH '/error.js'
      OR coalesce(f.path, '') ENDS WITH '/global-error.tsx' OR coalesce(f.path, '') ENDS WITH '/global-error.ts' OR coalesce(f.path, '') ENDS WITH '/global-error.jsx' OR coalesce(f.path, '') ENDS WITH '/global-error.js'
      OR coalesce(f.path, '') ENDS WITH '/not-found.tsx' OR coalesce(f.path, '') ENDS WITH '/not-found.ts' OR coalesce(f.path, '') ENDS WITH '/not-found.jsx' OR coalesce(f.path, '') ENDS WITH '/not-found.js'
      OR coalesce(f.path, '') ENDS WITH '/default.tsx' OR coalesce(f.path, '') ENDS WITH '/default.ts' OR coalesce(f.path, '') ENDS WITH '/default.jsx' OR coalesce(f.path, '') ENDS WITH '/default.js'
      OR coalesce(f.path, '') ENDS WITH '/robots.ts' OR coalesce(f.path, '') ENDS WITH '/robots.js'
      OR coalesce(f.path, '') ENDS WITH '/sitemap.ts' OR coalesce(f.path, '') ENDS WITH '/sitemap.js'
      OR coalesce(f.path, '') ENDS WITH '/manifest.ts' OR coalesce(f.path, '') ENDS WITH '/manifest.js'
    )
  )
RETURN item.name AS name,
       CASE WHEN item:Type THEN (CASE WHEN item.kind = 'class' THEN 'Class' WHEN item.kind = 'interface' THEN 'Interface' ELSE item.kind END) ELSE labels(item)[0] END AS type,
       coalesce(f.path, '') AS filePath,
       'dead_code' AS anomalyType
LIMIT 20"#;

const Q_GET_FILE_OUTLINE: &str = r#"MATCH (f:File) WHERE f.path IS NOT NULL AND (f.path = $filePath OR f.path ENDS WITH ('/' + $filePath))
OPTIONAL MATCH (child)-[:DECLARED_IN]->(f)
WHERE child:Type OR child:Function OR child:Member OR child:Query OR child:CloudResource
WITH child WHERE child IS NOT NULL
RETURN child.name AS name,
       CASE WHEN child:Type THEN (CASE WHEN child.kind = 'class' THEN 'Class' WHEN child.kind = 'interface' THEN 'Interface' ELSE child.kind END) ELSE labels(child)[0] END AS type,
       coalesce(child.start_line, child.line, 0) AS startLine,
       coalesce(child.end_line, child.line_end, 0) AS endLine,
       coalesce(child.symbol, child.name) AS symbol
UNION
MATCH (f:File) WHERE f.path IS NOT NULL AND (f.path = $filePath OR f.path ENDS WITH ('/' + $filePath))
MATCH (owner:Type)-[:DECLARED_IN]->(f)
MATCH (owner)-[:HAS_METHOD|HAS_MEMBER]->(child)
WHERE child:Function OR child:Member
RETURN child.name AS name,
       labels(child)[0] AS type,
       coalesce(child.start_line, child.line, 0) AS startLine,
       coalesce(child.end_line, child.line_end, 0) AS endLine,
       coalesce(child.symbol, child.name) AS symbol"#;

const Q_FIND_SYMBOL_CLASS: &str = r#"MATCH (n:Type {kind: 'class'}) WHERE n.name IS NOT NULL AND n.name CONTAINS $name
OPTIONAL MATCH (n)-[:DECLARED_IN]->(f:File)
RETURN 'Class' AS type, n.name AS name, n.symbol AS fullName,
coalesce(f.path, n.file_path, n.path) AS filePath,
coalesce(n.start_line, 0) AS startLine, coalesce(n.end_line, 0) AS endLine LIMIT 10"#;

const Q_FIND_SYMBOL_INTERFACE: &str = r#"MATCH (n:Type {kind: 'interface'}) WHERE n.name IS NOT NULL AND n.name CONTAINS $name
OPTIONAL MATCH (n)-[:DECLARED_IN]->(f:File)
RETURN 'Interface' AS type, n.name AS name, n.symbol AS fullName,
coalesce(f.path, n.file_path, n.path) AS filePath,
coalesce(n.start_line, 0) AS startLine, coalesce(n.end_line, 0) AS endLine LIMIT 10"#;

const Q_FIND_SYMBOL_FUNCTION: &str = r#"MATCH (n:Function) WHERE n.name IS NOT NULL AND n.name CONTAINS $name
OPTIONAL MATCH (n)-[:DECLARED_IN]->(f:File)
RETURN 'Function' AS type, n.name AS name, n.symbol AS fullName,
coalesce(f.path, n.file_path, n.path) AS filePath,
coalesce(n.start_line, 0) AS startLine, coalesce(n.end_line, 0) AS endLine LIMIT 10"#;

const Q_GET_ARCH_MAP_WS: &str = r#"MATCH (w:Workspace)
MATCH (w)-[:CONTAINS]->(ps:ProjectsStructure)
OPTIONAL MATCH (ps)-[:CONTAINS]->(p:Project)
OPTIONAL MATCH (db:Database) WHERE db.id STARTS WITH p.id
WITH w, p, collect(DISTINCT db.name) AS projectDbs
WITH w,
     collect(DISTINCT {
         name: p.name,
         language: p.project_type,
         dependencies: [(p)-[:DEPENDS_ON]->(dep:Project) | dep.name],
         databases: projectDbs,
         ingress: [(p)-[:CONTAINS]->(ep) WHERE ep:Endpoint OR ep:EntryPoint | ep.name],
         egress: [(p)-[:CONTAINS]->(es:ExternalService) | es.name]
     }) AS projectsRaw
WITH w, [x IN projectsRaw WHERE x.name IS NOT NULL] AS projects
RETURN w.name AS workspace, w.path AS path, projects"#;

const Q_GET_ARCH_OVERVIEW: &str = r#"MATCH (w:Workspace)
OPTIONAL MATCH (w)-[:CONTAINS]->(ps:ProjectsStructure)-[:CONTAINS]->(p:Project)
OPTIONAL MATCH (db:Database)
OPTIONAL MATCH (es:ExternalService)
WITH w,
     collect(DISTINCT {
         name: p.name,
         language: p.project_type,
         path: p.path
     }) AS rawProjects,
     collect(DISTINCT db.name) AS databases,
     collect(DISTINCT es.name) AS externalServices
WITH w, [x IN rawProjects WHERE x.name IS NOT NULL] AS projects, databases, externalServices
RETURN w.name AS workspace, w.path AS path,
       size(projects) AS totalProjects,
       projects,
       databases,
       externalServices"#;

const Q_INSPECT_DATA_LINEAGE: &str = r#"MATCH (t:Table)
WHERE $tableName IS NULL OR $tableName = '' OR $tableName = '*' OR t.name = $tableName OR toLower(t.name) CONTAINS toLower($tableName)
OPTIONAL MATCH (q:Query)-[:READS_FROM|WRITES_TO|DEPENDS_ON]->(t)
OPTIONAL MATCH (q)-[:ACCESSED_BY]->(qFunc:Function)
OPTIONAL MATCH (rwFunc:Function)-[:READS_FROM|WRITES_TO]->(t)
OPTIONAL MATCH (t)-[:ACCESSED_BY|QUERIED_BY]->(legacyFunc:Function)
OPTIONAL MATCH (t)-[:IMPLEMENTED_BY]->(entity:Type)
RETURN t.name AS tableName,
       coalesce(q.name, '') AS queryName,
       coalesce(q.query_text, '') AS queryText,
       coalesce(q.file_path, q.path, '') AS filePath,
       collect(DISTINCT coalesce(entity.name, rwFunc.name, qFunc.name, legacyFunc.name, q.name)) AS parentName,
       CASE WHEN entity IS NOT NULL THEN 'Entity' ELSE 'Function' END AS parentType
LIMIT 50"#;

const Q_FIND_REFACTOR_GOD_FUNCTIONS: &str = r#"MATCH (p:Project)<-[:BELONGS_TO]-(ps:ProjectSyntax)-[:CONTAINS]->(fn:Function)
WHERE ($projectName IS NULL OR $projectName = '' OR p.name = $projectName)
  AND (fn.is_test IS NULL OR fn.is_test = false)
  AND fn.name <> '<module_init>'
  AND NOT fn.name STARTS WITH 'Jest:'
  AND fn.start_line IS NOT NULL
  AND fn.end_line IS NOT NULL
OPTIONAL MATCH (fn)-[:DECLARED_IN]->(f:File)
WITH fn, f, (fn.end_line - fn.start_line + 1) AS lineCount
WHERE lineCount > 150
  AND (f IS NULL OR coalesce(f.artifact_role, 'source') <> 'vendor')
RETURN fn.name AS name,
       'Function' AS type,
       coalesce(f.path, fn.file_path, '') AS filePath,
       'god_function' AS anomalyType,
       lineCount AS metricValue,
       fn.symbol AS symbol
ORDER BY lineCount DESC
LIMIT 20"#;

const Q_FIND_REFACTOR_EMPTY_CATCHES: &str = r#"MATCH (cc:Scope)
WHERE ($projectName IS NULL OR $projectName = '' OR cc.project_name = $projectName)
  AND cc.kind = 'catch'
  AND cc.is_empty = true
  AND (cc.is_test IS NULL OR cc.is_test = false)
OPTIONAL MATCH (f:File) WHERE f.path = cc.file_path
WITH cc, f
WHERE f IS NULL OR coalesce(f.artifact_role, 'source') <> 'vendor'
RETURN cc.name AS name,
       'Scope' AS type,
       coalesce(cc.file_path, '') AS filePath,
       'empty_catch' AS anomalyType,
       coalesce(cc.line, 0) AS metricValue
ORDER BY filePath, metricValue
LIMIT 25"#;

fn str_val(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn seed_builtin_workspace() -> GraphStore {
    let store = GraphStore::open_in_memory().expect("open_in_memory");

    let ws_k = NodeKind::Workspace.id();
    let ps_struct_k = NodeKind::ProjectsStructure.id();
    let proj_k = NodeKind::Project.id();
    let ps_syn_k = NodeKind::ProjectSyntax.id();
    let file_k = NodeKind::File.id();
    let type_k = NodeKind::Type.id();
    let fn_k = NodeKind::Function.id();
    let mem_k = NodeKind::Member.id();
    let ep_k = NodeKind::Endpoint.id();
    let tbl_k = NodeKind::Table.id();

    let contains = RelationshipKind::Contains.id();
    let belongs_to = RelationshipKind::BelongsTo.id();
    let declared_in = RelationshipKind::DeclaredIn.id();
    let has_method = RelationshipKind::HasMethod.id();
    let has_member = RelationshipKind::HasMember.id();
    let implements = RelationshipKind::Implements.id();
    let triggers = RelationshipKind::Triggers.id();
    let exposed_by = RelationshipKind::ExposedBy.id();

    let mut stmts = Vec::new();
    stmts.push(format!(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
          (1, 'ws:root', {ws_k}, 'BuiltInWorkspace', '/tmp/ws', NULL, jsonb('{{}}')),
          (2, 'ws:ps_struct', {ps_struct_k}, 'Projects', NULL, NULL, jsonb('{{}}')),
          (3, 'ws:p:ProjectA:', {proj_k}, 'ProjectA', 'ProjectA', NULL, jsonb('{{\"project_type\":\"csharp\"}}')),
          (4, 'ws:p:ProjectB:', {proj_k}, 'ProjectB', 'ProjectB', NULL, jsonb('{{\"project_type\":\"typescript\"}}')),
          (5, 'ws:ps:ProjectA', {ps_syn_k}, 'ProjectA', NULL, NULL, jsonb('{{}}')),
          (6, 'ws:ps:ProjectB', {ps_syn_k}, 'ProjectB', NULL, NULL, jsonb('{{}}')),
          (7, 'ws:f:ProjectA/OrderGodObject.cs', {file_k}, 'OrderGodObject.cs', 'ProjectA/OrderGodObject.cs', 'ProjectA/OrderGodObject.cs', jsonb('{{\"artifact_role\":\"source\"}}')),
          (8, 'ws:f:ProjectB/OrdersController.ts', {file_k}, 'OrdersController.ts', 'ProjectB/OrdersController.ts', 'ProjectB/OrdersController.ts', jsonb('{{\"artifact_role\":\"source\"}}')),
          (9, 'ws:sym:ProjectA/OrderGodObject.cs:Type:IOrderService', {type_k}, 'IOrderService', 'ProjectA/OrderGodObject.cs', 'ProjectA/OrderGodObject.cs', jsonb('{{\"kind\":\"interface\",\"start_line\":4,\"end_line\":7,\"symbol\":\"ws:sym:ProjectA/OrderGodObject.cs:Type:IOrderService\"}}')),
          (10, 'ws:sym:ProjectA/OrderGodObject.cs:Type:OrderGodObject', {type_k}, 'OrderGodObject', 'ProjectA/OrderGodObject.cs', 'ProjectA/OrderGodObject.cs', jsonb('{{\"kind\":\"class\",\"start_line\":9,\"end_line\":35,\"symbol\":\"ws:sym:ProjectA/OrderGodObject.cs:Type:OrderGodObject\"}}')),
          (11, 'ws:sym:ProjectA/OrderGodObject.cs:Member:DefaultRegion', {mem_k}, 'DefaultRegion', 'ws:sym:ProjectA/OrderGodObject.cs:Member:DefaultRegion', 'ProjectA/OrderGodObject.cs', jsonb('{{\"start_line\":11}}')),
          (12, 'ws:sym:ProjectA/OrderGodObject.cs:Type:DeadClass', {type_k}, 'DeadClass', 'ProjectA/OrderGodObject.cs', 'ProjectA/OrderGodObject.cs', jsonb('{{\"kind\":\"class\",\"start_line\":37,\"end_line\":40,\"is_test\":false}}')),
          (13, 'ws:sym:ProjectA/OrderGodObject.cs:Function:UnusedMethod', {fn_k}, 'UnusedMethod', 'ProjectA/OrderGodObject.cs', 'ProjectA/OrderGodObject.cs', jsonb('{{\"start_line\":39,\"end_line\":39,\"is_test\":false}}')),
          (14, 'ws:sym:ProjectB/OrdersController.ts:Type:OrdersController', {type_k}, 'OrdersController', 'ProjectB/OrdersController.ts', 'ProjectB/OrdersController.ts', jsonb('{{\"kind\":\"class\",\"start_line\":4,\"end_line\":12,\"symbol\":\"ws:sym:ProjectB/OrdersController.ts:Type:OrdersController\"}}')),
          (15, 'ws:sym:ProjectB/OrdersController.ts:Function:chargeOrder', {fn_k}, 'chargeOrder', 'ProjectB/OrdersController.ts', 'ProjectB/OrdersController.ts', jsonb('{{\"start_line\":6,\"end_line\":6,\"symbol\":\"ws:sym:ProjectB/OrdersController.ts:Function:chargeOrder\"}}')),
          (16, 'ws:sym:ProjectB/OrdersController.ts:Function:getOrderStatus', {fn_k}, 'getOrderStatus', 'ProjectB/OrdersController.ts', 'ProjectB/OrdersController.ts', jsonb('{{\"start_line\":9,\"end_line\":9,\"symbol\":\"ws:sym:ProjectB/OrdersController.ts:Function:getOrderStatus\"}}')),
          (17, 'ws:ep:ProjectB:POST:/orders/charge', {ep_k}, 'POST /orders/charge', '/orders/charge', 'ProjectB/OrdersController.ts', jsonb('{{\"route\":\"/orders/charge\",\"http_method\":\"POST\",\"protocol\":\"REST\",\"start_line\":6}}')),
          (18, 'ws:ep:ProjectB:GET:/orders/status', {ep_k}, 'GET /orders/status', '/orders/status', 'ProjectB/OrdersController.ts', jsonb('{{\"route\":\"/orders/status\",\"http_method\":\"GET\",\"protocol\":\"REST\",\"start_line\":9}}')),
          (19, 'ws:tbl:orders', {tbl_k}, 'orders', 'orders', NULL, jsonb('{{}}'));"
    ));

    stmts.push(format!(
        "INSERT INTO edges (from_id, to_id, kind, properties) VALUES
          (1, 2, {contains}, jsonb('{{}}')),
          (2, 3, {contains}, jsonb('{{}}')),
          (2, 4, {contains}, jsonb('{{}}')),
          (5, 3, {belongs_to}, jsonb('{{}}')),
          (6, 4, {belongs_to}, jsonb('{{}}')),
          (3, 7, {contains}, jsonb('{{}}')),
          (4, 8, {contains}, jsonb('{{}}')),
          (5, 9, {contains}, jsonb('{{}}')),
          (5, 10, {contains}, jsonb('{{}}')),
          (5, 12, {contains}, jsonb('{{}}')),
          (5, 13, {contains}, jsonb('{{}}')),
          (6, 14, {contains}, jsonb('{{}}')),
          (6, 15, {contains}, jsonb('{{}}')),
          (6, 16, {contains}, jsonb('{{}}')),
          (9, 7, {declared_in}, jsonb('{{}}')),
          (10, 7, {declared_in}, jsonb('{{}}')),
          (11, 7, {declared_in}, jsonb('{{}}')),
          (12, 7, {declared_in}, jsonb('{{}}')),
          (13, 7, {declared_in}, jsonb('{{}}')),
          (14, 8, {declared_in}, jsonb('{{}}')),
          (15, 8, {declared_in}, jsonb('{{}}')),
          (16, 8, {declared_in}, jsonb('{{}}')),
          (10, 9, {implements}, jsonb('{{}}')),
          (10, 11, {has_member}, jsonb('{{}}')),
          (12, 13, {has_method}, jsonb('{{}}')),
          (14, 15, {has_method}, jsonb('{{}}')),
          (14, 16, {has_method}, jsonb('{{}}')),
          (17, 4, {declared_in}, jsonb('{{}}')),
          (18, 4, {declared_in}, jsonb('{{}}')),
          (4, 17, {contains}, jsonb('{{}}')),
          (4, 18, {contains}, jsonb('{{}}')),
          (17, 15, {triggers}, jsonb('{{}}')),
          (18, 16, {triggers}, jsonb('{{}}')),
          (17, 14, {exposed_by}, jsonb('{{}}')),
          (18, 14, {exposed_by}, jsonb('{{}}'));"
    ));

    // Add 20 methods to OrderGodObject (>15 members threshold for find_refactor_god_objects).
    for i in 1..=20 {
        let nid = 100 + i;
        stmts.push(format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              ({nid}, 'ws:sym:ProjectA/OrderGodObject.cs:Function:Method{i}', {fn_k}, 'Method{i}', 'ProjectA/OrderGodObject.cs', 'ProjectA/OrderGodObject.cs', jsonb('{{\"start_line\":{line}}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
              (10, {nid}, {has_method}, jsonb('{{}}')),
              ({nid}, 7, {declared_in}, jsonb('{{}}'));",
            line = 12 + i
        ));
    }

    store
        .seed_test_sql(&stmts.join("\n"))
        .expect("seed builtin workspace");
    store
}

#[test]
fn test_get_project_entry_points_returns_rows() {
    let store = seed_builtin_workspace();
    let mut params = BTreeMap::new();
    params.insert("projectName".to_owned(), Value::String("ProjectB".to_owned()));

    let res = store
        .execute_cypher(Q_GET_PROJECT_ENTRY_POINTS, &params)
        .expect("execute get_project_entry_points");
    assert!(!res.is_empty(), "get_project_entry_points returned 0 rows");
    let col = res.column_index("entryPoint").expect("entryPoint column");
    let names: Vec<String> = res.rows.iter().map(|r| str_val(&r[col])).collect();
    assert!(
        names.iter().any(|n| n == "chargeOrder" || n == "getOrderStatus"),
        "expected chargeOrder or getOrderStatus, got {names:?}"
    );
}

#[test]
fn test_find_refactor_god_objects_returns_rows() {
    let store = seed_builtin_workspace();
    let mut params = BTreeMap::new();
    params.insert("projectName".to_owned(), Value::String("ProjectA".to_owned()));

    let res = store
        .execute_cypher(Q_FIND_REFACTOR_GOD_OBJECTS, &params)
        .expect("execute find_refactor_god_objects");
    assert!(!res.is_empty(), "find_refactor_god_objects returned 0 rows");
    let col = res.column_index("name").expect("name column");
    assert_eq!(str_val(&res.rows[0][col]), "OrderGodObject");
}

#[test]
fn test_find_refactor_dead_code_returns_rows() {
    let store = seed_builtin_workspace();
    let mut params = BTreeMap::new();
    params.insert("projectName".to_owned(), Value::String("ProjectA".to_owned()));

    let res = store
        .execute_cypher(Q_FIND_REFACTOR_DEAD_CODE, &params)
        .expect("execute find_refactor_dead_code");
    assert!(!res.is_empty(), "find_refactor_dead_code returned 0 rows");
    let col = res.column_index("name").expect("name column");
    let names: Vec<String> = res.rows.iter().map(|r| str_val(&r[col])).collect();
    assert!(
        names.iter().any(|n| n == "DeadClass" || n == "UnusedMethod"),
        "expected DeadClass or UnusedMethod, got {names:?}"
    );
}

#[test]
fn test_get_file_outline_returns_rows() {
    let store = seed_builtin_workspace();
    let mut params = BTreeMap::new();
    params.insert(
        "filePath".to_owned(),
        Value::String("OrdersController.ts".to_owned()),
    );

    let res = store
        .execute_cypher(Q_GET_FILE_OUTLINE, &params)
        .expect("execute get_file_outline");
    assert!(!res.is_empty(), "get_file_outline returned 0 rows");
    let col = res.column_index("name").expect("name column");
    let names: Vec<String> = res.rows.iter().map(|r| str_val(&r[col])).collect();
    assert!(
        names.iter().any(|n| n == "OrdersController"),
        "expected OrdersController in outline, got {names:?}"
    );
}

#[test]
fn test_find_symbol_queries_return_matches() {
    let store = seed_builtin_workspace();

    let mut p_class = BTreeMap::new();
    p_class.insert("name".to_owned(), Value::String("OrdersController".to_owned()));
    let res_class = store
        .execute_cypher(Q_FIND_SYMBOL_CLASS, &p_class)
        .expect("execute find_symbol_class");
    assert!(!res_class.is_empty(), "find_symbol_class returned 0 rows");

    let mut p_iface = BTreeMap::new();
    p_iface.insert("name".to_owned(), Value::String("IOrderService".to_owned()));
    let res_iface = store
        .execute_cypher(Q_FIND_SYMBOL_INTERFACE, &p_iface)
        .expect("execute find_symbol_interface");
    assert!(!res_iface.is_empty(), "find_symbol_interface returned 0 rows");

    let mut p_fn = BTreeMap::new();
    p_fn.insert("name".to_owned(), Value::String("chargeOrder".to_owned()));
    let res_fn = store
        .execute_cypher(Q_FIND_SYMBOL_FUNCTION, &p_fn)
        .expect("execute find_symbol_function");
    assert!(!res_fn.is_empty(), "find_symbol_function returned 0 rows");
}

#[test]
fn test_get_architecture_map_workspace_returns_projects() {
    let store = seed_builtin_workspace();
    let res = store
        .execute_cypher(Q_GET_ARCH_MAP_WS, &BTreeMap::new())
        .expect("execute get_architecture_map_workspace");
    assert!(!res.is_empty(), "get_architecture_map_workspace returned 0 rows");
    let col = res.column_index("projects").expect("projects column");
    let projects = res.rows[0][col]
        .as_array()
        .expect("projects should be JSON array");
    assert!(projects.len() >= 2, "got projects: {projects:?}");
    let names: Vec<&str> = projects
        .iter()
        .filter_map(|p| p.get("name").and_then(Value::as_str))
        .collect();
    assert!(names.contains(&"ProjectA"), "got {names:?}");
    assert!(names.contains(&"ProjectB"), "got {names:?}");
}

#[test]
fn test_get_architecture_overview_returns_projects() {
    let store = seed_builtin_workspace();
    let res = store
        .execute_cypher(Q_GET_ARCH_OVERVIEW, &BTreeMap::new())
        .expect("execute get_architecture_overview");
    assert!(!res.is_empty(), "get_architecture_overview returned 0 rows");
    let col = res
        .column_index("totalProjects")
        .expect("totalProjects column");
    let total = res.rows[0][col].as_i64().unwrap_or(0);
    assert!(total >= 2, "expected >= 2 totalProjects, got {total}");
}

#[test]
fn test_inspect_data_lineage_empty_or_null_table_name_returns_without_error() {
    let store = seed_builtin_workspace();

    let mut p_empty = BTreeMap::new();
    p_empty.insert("tableName".to_owned(), Value::String(String::new()));
    let res_empty = store
        .execute_cypher(Q_INSPECT_DATA_LINEAGE, &p_empty)
        .expect("inspect_data_lineage empty tableName");
    assert!(!res_empty.is_empty());

    let mut p_null = BTreeMap::new();
    p_null.insert("tableName".to_owned(), Value::Null);
    let res_null = store
        .execute_cypher(Q_INSPECT_DATA_LINEAGE, &p_null)
        .expect("inspect_data_lineage null tableName");
    assert!(!res_null.is_empty());
}

#[test]
fn test_graph_store_symbol_search_matches_seeded_symbols() {
    let store = seed_builtin_workspace();

    let class_hits = store
        .find_symbols("OrdersController", None, None, 10)
        .expect("find_symbols OrdersController");
    assert!(
        class_hits
            .iter()
            .any(|h| h.file_path.as_deref() == Some("ProjectB/OrdersController.ts")),
        "got: {class_hits:?}"
    );

    let member_hits = store
        .find_symbols("DefaultRegion", Some("Member"), None, 10)
        .expect("find_symbols DefaultRegion");
    assert!(!member_hits.is_empty(), "expected DefaultRegion Member hit");
    assert_eq!(
        member_hits[0].file_path.as_deref(),
        Some("ProjectA/OrderGodObject.cs")
    );
    assert!(
        !member_hits[0]
            .file_path
            .as_deref()
            .unwrap_or("")
            .contains(":sym:")
    );

    let missing_hits = store
        .find_symbols("TerraformNonExistentProvisioner", None, None, 10)
        .expect("find_symbols missing");
    assert!(missing_hits.is_empty());
}

#[test]
fn test_find_refactor_god_functions_empty_catches_and_noise_filtering() {
    let store = seed_builtin_workspace();
    let file_k = NodeKind::File.id();
    let fn_k = NodeKind::Function.id();
    let scope_k = NodeKind::Scope.id();
    let contains = RelationshipKind::Contains.id();
    let declared_in = RelationshipKind::DeclaredIn.id();

    let sql = format!(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
          (200, 'ws:file:ProjectA:BigComponent.tsx', {file_k}, 'BigComponent.tsx', 'ProjectA/BigComponent.tsx', 'ProjectA/BigComponent.tsx', jsonb('{{}}')),
          (201, 'ws:file:ProjectA:app.config.ts', {file_k}, 'app.config.ts', 'ProjectA/app.config.ts', 'ProjectA/app.config.ts', jsonb('{{}}')),
          (202, 'ws:fn:ProjectA:BigComponent', {fn_k}, 'BigComponent', 'ProjectA/BigComponent.tsx', 'ProjectA/BigComponent.tsx', jsonb('{{\"start_line\":1,\"end_line\":240,\"is_test\":false,\"symbol\":\"ws:sym:ProjectA/BigComponent.tsx:Function:BigComponent\"}}')),
          (203, 'ws:fn:ProjectA:module_init', {fn_k}, '<module_init>', 'ProjectA/app.config.ts', 'ProjectA/app.config.ts', jsonb('{{\"start_line\":1,\"end_line\":300,\"is_test\":false}}')),
          (204, 'ws:fn:ProjectA:JestSuite', {fn_k}, 'Jest:Suite:BigComponent', 'ProjectA/BigComponent.test.tsx', 'ProjectA/BigComponent.test.tsx', jsonb('{{\"start_line\":1,\"end_line\":280,\"is_test\":true}}')),
          (205, 'ws:cc:ProjectA:BigComponent:42', {scope_k}, 'catch', NULL, 'ProjectA/BigComponent.tsx', jsonb('{{\"kind\":\"catch\",\"line\":42,\"is_empty\":true,\"is_test\":false,\"project_name\":\"ProjectA\"}}')),
          (206, 'ws:cc:ProjectA:TestCatch:12', {scope_k}, 'catch', NULL, 'ProjectA/BigComponent.test.tsx', jsonb('{{\"kind\":\"catch\",\"line\":12,\"is_empty\":true,\"is_test\":true,\"project_name\":\"ProjectA\"}}'));
         INSERT INTO edges (from_id, to_id, kind, properties) VALUES
          (5, 202, {contains}, jsonb('{{}}')),
          (5, 203, {contains}, jsonb('{{}}')),
          (5, 204, {contains}, jsonb('{{}}')),
          (202, 200, {declared_in}, jsonb('{{}}')),
          (203, 201, {declared_in}, jsonb('{{}}'));"
    );
    store.seed_test_sql(&sql).expect("seed god functions");

    let mut params = BTreeMap::new();
    params.insert("projectName".to_owned(), Value::String("ProjectA".to_owned()));

    let god_res = store
        .execute_cypher(Q_FIND_REFACTOR_GOD_FUNCTIONS, &params)
        .expect("find_refactor_god_functions");
    let name_col = god_res.column_index("name").expect("name column");
    let god_names: Vec<String> = god_res.rows.iter().map(|r| str_val(&r[name_col])).collect();
    assert!(god_names.contains(&"BigComponent".to_owned()), "got {god_names:?}");
    assert!(!god_names.contains(&"<module_init>".to_owned()));
    assert!(!god_names.contains(&"Jest:Suite:BigComponent".to_owned()));

    let catch_res = store
        .execute_cypher(Q_FIND_REFACTOR_EMPTY_CATCHES, &params)
        .expect("find_refactor_empty_catches");
    let fp_col = catch_res.column_index("filePath").expect("filePath column");
    assert_eq!(catch_res.rows.len(), 1, "got {:?}", catch_res.rows);
    assert_eq!(
        str_val(&catch_res.rows[0][fp_col]),
        "ProjectA/BigComponent.tsx"
    );

    let dead_res = store
        .execute_cypher(Q_FIND_REFACTOR_DEAD_CODE, &params)
        .expect("find_refactor_dead_code");
    let d_col = dead_res.column_index("name").expect("name column");
    let dead_names: Vec<String> = dead_res.rows.iter().map(|r| str_val(&r[d_col])).collect();
    assert!(!dead_names.contains(&"<module_init>".to_owned()));
    assert!(!dead_names.contains(&"Jest:Suite:BigComponent".to_owned()));
}

#[test]
fn test_find_refactor_dead_code_excludes_nextjs_app_router_conventions() {
    let store = GraphStore::open_in_memory().expect("open_in_memory");
    let proj_k = NodeKind::Project.id();
    let ps_syn_k = NodeKind::ProjectSyntax.id();
    let file_k = NodeKind::File.id();
    let fn_k = NodeKind::Function.id();
    let belongs_to = RelationshipKind::BelongsTo.id();
    let contains = RelationshipKind::Contains.id();
    let declared_in = RelationshipKind::DeclaredIn.id();

    let sql = format!(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
          (1, 'ws:proj:NextApp', {proj_k}, 'NextApp', 'apps/web', NULL, jsonb('{{}}')),
          (2, 'ws:ps:NextApp', {ps_syn_k}, 'NextApp', NULL, NULL, jsonb('{{}}')),
          (3, 'ws:file:NextApp:route.ts', {file_k}, 'route.ts', 'apps/web/src/app/api/health/route.ts', 'apps/web/src/app/api/health/route.ts', jsonb('{{\"artifact_role\":\"source\"}}')),
          (4, 'ws:file:NextApp:page.tsx', {file_k}, 'page.tsx', 'apps/web/src/app/[lang]/page.tsx', 'apps/web/src/app/[lang]/page.tsx', jsonb('{{\"artifact_role\":\"source\"}}')),
          (5, 'ws:file:NextApp:not-found.tsx', {file_k}, 'not-found.tsx', 'apps/web/src/app/not-found.tsx', 'apps/web/src/app/not-found.tsx', jsonb('{{\"artifact_role\":\"source\"}}')),
          (6, 'ws:file:NextApp:robots.ts', {file_k}, 'robots.ts', 'apps/web/src/app/robots.ts', 'apps/web/src/app/robots.ts', jsonb('{{\"artifact_role\":\"source\"}}')),
          (7, 'ws:file:NextApp:dead.ts', {file_k}, 'dead.ts', 'apps/web/src/lib/dead.ts', 'apps/web/src/lib/dead.ts', jsonb('{{\"artifact_role\":\"source\"}}')),
          (8, 'ws:fn:NextApp:GET', {fn_k}, 'GET', NULL, NULL, jsonb('{{\"is_exported\":true,\"is_test\":false}}')),
          (9, 'ws:fn:NextApp:POST', {fn_k}, 'POST', NULL, NULL, jsonb('{{\"is_exported\":true,\"is_test\":false}}')),
          (10, 'ws:fn:NextApp:HomePage', {fn_k}, 'HomePage', NULL, NULL, jsonb('{{\"is_exported\":true,\"is_test\":false}}')),
          (11, 'ws:fn:NextApp:generateMetadata', {fn_k}, 'generateMetadata', NULL, NULL, jsonb('{{\"is_exported\":true,\"is_test\":false}}')),
          (12, 'ws:fn:NextApp:NotFound', {fn_k}, 'NotFound', NULL, NULL, jsonb('{{\"is_exported\":true,\"is_test\":false}}')),
          (13, 'ws:fn:NextApp:unusedPageHelper', {fn_k}, 'unusedPageHelper', NULL, NULL, jsonb('{{\"is_exported\":false,\"is_test\":false}}')),
          (14, 'ws:fn:NextApp:robots', {fn_k}, 'robots', NULL, NULL, jsonb('{{\"is_exported\":true,\"is_test\":false}}')),
          (15, 'ws:fn:NextApp:trulyDeadFn', {fn_k}, 'trulyDeadFn', NULL, NULL, jsonb('{{\"is_exported\":true,\"is_test\":false}}'));
         INSERT INTO edges (from_id, to_id, kind, properties) VALUES
          (2, 1, {belongs_to}, jsonb('{{}}')),
          (2, 8, {contains}, jsonb('{{}}')),
          (2, 9, {contains}, jsonb('{{}}')),
          (2, 10, {contains}, jsonb('{{}}')),
          (2, 11, {contains}, jsonb('{{}}')),
          (2, 12, {contains}, jsonb('{{}}')),
          (2, 13, {contains}, jsonb('{{}}')),
          (2, 14, {contains}, jsonb('{{}}')),
          (2, 15, {contains}, jsonb('{{}}')),
          (8, 3, {declared_in}, jsonb('{{}}')),
          (9, 3, {declared_in}, jsonb('{{}}')),
          (10, 4, {declared_in}, jsonb('{{}}')),
          (11, 4, {declared_in}, jsonb('{{}}')),
          (12, 5, {declared_in}, jsonb('{{}}')),
          (13, 5, {declared_in}, jsonb('{{}}')),
          (14, 6, {declared_in}, jsonb('{{}}')),
          (15, 7, {declared_in}, jsonb('{{}}'));"
    );
    store.seed_test_sql(&sql).expect("seed NextApp");

    let mut params = BTreeMap::new();
    params.insert("projectName".to_owned(), Value::String("NextApp".to_owned()));
    let res = store
        .execute_cypher(Q_FIND_REFACTOR_DEAD_CODE, &params)
        .expect("execute find_refactor_dead_code");
    let col = res.column_index("name").expect("name column");
    let dead_names: Vec<String> = res.rows.iter().map(|r| str_val(&r[col])).collect();

    assert!(!dead_names.contains(&"GET".to_owned()), "got {dead_names:?}");
    assert!(!dead_names.contains(&"POST".to_owned()), "got {dead_names:?}");
    assert!(!dead_names.contains(&"HomePage".to_owned()), "got {dead_names:?}");
    assert!(!dead_names.contains(&"generateMetadata".to_owned()), "got {dead_names:?}");
    assert!(!dead_names.contains(&"NotFound".to_owned()), "got {dead_names:?}");
    assert!(!dead_names.contains(&"robots".to_owned()), "got {dead_names:?}");
    assert!(dead_names.contains(&"unusedPageHelper".to_owned()), "got {dead_names:?}");
    assert!(dead_names.contains(&"trulyDeadFn".to_owned()), "got {dead_names:?}");
}

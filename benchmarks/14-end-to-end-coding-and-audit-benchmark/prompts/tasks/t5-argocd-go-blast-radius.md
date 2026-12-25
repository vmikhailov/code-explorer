# Task 5 (argo-cd): Go Interface & Cross-Package Call-Graph Blast-Radius Audit

Perform a read-only refactoring blast-radius audit on the `argoproj/argo-cd` Go repository located at `<REPO_DIR>`. Do not edit any files.

We are planning breaking signature changes to three core internal Go methods:
1. `(*SettingsManager).GetSettings()` (defined in `util/settings`)
2. `ArgoDB.GetRepository(...)` (defined in `util/db`)
3. `ArgoDB.ListRepositories(...)` (defined in `util/db`)

Identify every **non-test production** Go caller (`file` and enclosing `function` name, repository-relative POSIX paths, excluding `*_test.go`, `test/`, `mocks/`, and `vendor/`). Pay strict attention to **receiver types** so you do NOT mix in unrelated external SDK clients or generated gRPC stubs that happen to share the same method name:

1. **`get_settings_callers`:** Every non-test production Go function/method calling `GetSettings()` on `SettingsManager`.
2. **`get_repository_callers`:** Every non-test production Go function/method calling `GetRepository(...)` on `ArgoDB` or a narrowed interface backed by `ArgoDB` (such as `RepoGetter`). Exclude external AWS CodeCommit SDK calls and internal `util/db` backend delegation (`repoWriteBackend` / `secretsBackend`).
3. **`list_repositories_callers`:** Every non-test production Go function/method calling `ListRepositories(...)` on `ArgoDB`. Exclude external AWS CodeCommit SDK calls, generated gRPC protobuf/gateway stubs (`*.pb.go`, `*.pb.gw.go`), CLI gRPC client calls, server wrapper self-delegation, and internal `util/db` backend delegation.
4. **`argodb_implementations`:** Every non-test production Go struct (`file`, `type`) implementing the `util/db.ArgoDB` interface.

## Required Output Format
Return ONLY a single valid JSON object matching this exact schema (no prose outside the JSON block):

```json
{
  "get_settings_callers": [
    { "file": "path/to/file.go", "function": "FuncName" }
  ],
  "get_repository_callers": [
    { "file": "path/to/file.go", "function": "FuncName" }
  ],
  "list_repositories_callers": [
    { "file": "path/to/file.go", "function": "FuncName" }
  ],
  "argodb_implementations": [
    { "file": "path/to/file.go", "type": "TypeName" }
  ]
}
```

import pathlib
import re
import subprocess
import json

CE_BIN = r"c:\Work\CodeExplorer\Benchmark\tools\ce-2.5.10\ce.exe"
TWENTY = pathlib.Path(r"c:\Work\CodeExplorer\Benchmark\Repos\twenty")
IMMICH = pathlib.Path(r"c:\Work\CodeExplorer\Benchmark\Repos\immich")


def scan_files(root: pathlib.Path, pattern: str, subdirs: list[str], exclude_re: str) -> list[str]:
    rx = re.compile(pattern)
    ex = re.compile(exclude_re)
    hits = []
    for sd in subdirs:
        base = root / sd
        for p in base.rglob("*.ts"):
            rel = p.relative_to(root).as_posix()
            if ex.search(rel):
                continue
            txt = p.read_text(encoding="utf-8", errors="ignore")
            if rx.search(txt):
                hits.append(rel)
    return sorted(set(hits))


def ce_query(repo: pathlib.Path, cypher: str) -> str:
    r = subprocess.run(
        [CE_BIN, "query", cypher],
        cwd=str(repo),
        capture_output=True,
        text=True,
    )
    return r.stdout.strip()


if __name__ == "__main__":
    print("=== C2-T1: twenty workspace writers (CE) ===")
    print(ce_query(
        TWENTY,
        "MATCH (f:Function)-[:WRITES_TO]->(t:Table {name:'workspace'}) "
        "WHERE NOT f.file_path CONTAINS 'migration' AND NOT f.file_path CONTAINS 'upgrade-version-command' AND NOT f.file_path CONTAINS '.spec.' "
        "RETURN DISTINCT f.file_path AS file ORDER BY file"
    ))
    print("=== C2-T1: twenty workspace writers (RAW SCAN) ===")
    c2_t1_raw = scan_files(
        TWENTY,
        r"(workspaceRepository\.(save|insert|update|delete|upsert|softDelete|remove|restore|createQueryBuilder)|getRepository\(WorkspaceEntity\)|\.(save|insert|update|delete|upsert)\(\s*WorkspaceEntity|INTO\s+\"?core\"?\.\"?workspace\"?|UPDATE\s+\"?core\"?\.\"?workspace\"?|DELETE\s+FROM\s+\"?core\"?\.\"?workspace\"?)",
        ["packages/twenty-server/src"],
        r"migration|upgrade-version-command|\.spec\.|\.test\.|__tests__|__mocks__",
    )
    for f in c2_t1_raw:
        print(" ", f)

    print("\n=== C2-T2: twenty webhook-queue (CE) ===")
    print(ce_query(
        TWENTY,
        "MATCH (f:Function)-[r:PUBLISHES_TO|SUBSCRIBES_TO]->(t:Topic {name:'webhook-queue'}) "
        "WHERE NOT f.file_path CONTAINS '.spec.' "
        "RETURN DISTINCT type(r) AS op, f.file_path AS file ORDER BY op, file"
    ))
    print("=== C2-T2: twenty webhook-queue (RAW SCAN) ===")
    c2_t2_raw = scan_files(
        TWENTY,
        r"MessageQueue\.webhookQueue|webhook-queue",
        ["packages/twenty-server/src"],
        r"\.spec\.|\.test\.|__tests__|__mocks__",
    )
    for f in c2_t2_raw:
        print(" ", f)

    print("\n=== C2-T3: immich assets writers (CE) ===")
    print(ce_query(
        IMMICH,
        "MATCH (f:Function)-[:WRITES_TO]->(t:Table {name:'assets'}) "
        "WHERE NOT f.file_path CONTAINS 'migration' AND NOT f.file_path CONTAINS '.spec.' "
        "RETURN DISTINCT f.file_path AS file ORDER BY file"
    ))
    print("=== C2-T3: immich assets writers (RAW SCAN) ===")
    c2_t3_raw = scan_files(
        IMMICH,
        r"(insertInto|updateTable|deleteFrom)\(['\"]assets['\"]\)|INTO\s+\"?assets\"?\b|UPDATE\s+\"?assets\"?\b|DELETE\s+FROM\s+\"?assets\"?\b",
        ["server/src"],
        r"migration|\.spec\.|\.test\.|__tests__|__mocks__",
    )
    for f in c2_t3_raw:
        print(" ", f)

    print("\n=== C2-T4: immich FileDelete job (CE) ===")
    print(ce_query(
        IMMICH,
        "MATCH (f:Function)-[r:PUBLISHES_TO|SUBSCRIBES_TO]->(t:Topic {name:'FileDelete'}) "
        "WHERE NOT f.file_path CONTAINS '.spec.' "
        "RETURN DISTINCT type(r) AS op, f.file_path AS file ORDER BY op, file"
    ))
    print("=== C2-T4: immich FileDelete job (RAW SCAN) ===")
    c2_t4_raw = scan_files(
        IMMICH,
        r"JobName\.FileDelete",
        ["server/src"],
        r"\.spec\.|\.test\.|__tests__|__mocks__",
    )
    for f in c2_t4_raw:
        print(" ", f)

    print("\n=== C2-T1 EXTRA LINE CHECK ===")
    extras = [
        "packages/twenty-server/src/database/commands/workspace-export/workspace-export.service.ts",
        "packages/twenty-server/src/engine/core-modules/application/application.service.ts",
        "packages/twenty-server/src/engine/core-modules/file/file-core-picture/services/file-core-picture.service.ts",
        "packages/twenty-server/src/engine/workspace-manager/dev-seeder/core/services/dev-seeder-permissions.service.ts",
        "packages/twenty-server/src/engine/workspace-manager/workspace-version/services/workspace-version.service.ts",
    ]
    for f in extras:
        lines = (TWENTY / f).read_text(encoding="utf-8", errors="ignore").splitlines()
        for i, line in enumerate(lines, 1):
            if re.search(r"workspaceRepository|WorkspaceEntity", line):
                print(f"{f}:{i}: {line.strip()[:120]}")

    print("\n=== C2-T3 IMMICH KYSELY asset/assets WRITES ===")
    rx = re.compile(r"(insertInto|updateTable|deleteFrom)\(['\"](asset|assets)['\"]\)")
    for p in sorted((IMMICH / "server/src").rglob("*.ts")):
        rel = p.relative_to(IMMICH).as_posix()
        if ".spec." in rel or "migration" in rel:
            continue
        txt = p.read_text(encoding="utf-8", errors="ignore")
        m = rx.findall(txt)
        if m:
            print(f"{rel}: {sorted(set(m))}")


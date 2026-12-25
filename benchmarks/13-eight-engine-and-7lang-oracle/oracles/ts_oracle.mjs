import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';

function loadTypeScript(repoDir) {
  for (const base of [
    path.join(repoDir, 'package.json'),
    path.join(process.cwd(), 'package.json'),
    import.meta.url,
  ]) {
    try {
      return createRequire(base)('typescript');
    } catch {}
  }
  console.error('Could not resolve `typescript`. Run `npm install typescript` in the target repo or working directory.');
  process.exit(1);
}

const [repoDirArg, tsconfigName, outJsonPath] = process.argv.slice(2);
if (!repoDirArg || !outJsonPath) {
  console.error('usage: node ts_oracle.mjs <repo_dir> <tsconfig_rel> <out_json>');
  process.exit(2);
}
const repoDir = path.resolve(repoDirArg);
const ts = loadTypeScript(repoDir);
const configPath = path.join(repoDir, tsconfigName || 'tsconfig.json');

const configFile = ts.readConfigFile(configPath, ts.sys.readFile);
if (configFile.error) {
  console.error(ts.formatDiagnostic(configFile.error, {
    getCanonicalFileName: (f) => f,
    getCurrentDirectory: () => repoDir,
    getNewLine: () => '\n',
  }));
  process.exit(1);
}
const parsed = ts.parseJsonConfigFileContent(configFile.config, ts.sys, repoDir);
const normRel = (absPath) => {
  const rel = path.relative(repoDir, path.resolve(absPath)).replace(/\\/g, '/');
  if (rel.startsWith('..') || !rel.endsWith('.ts') && !rel.endsWith('.tsx')) return null;
  if (rel.endsWith('.d.ts') || /\.(test|spec)\.tsx?$/.test(rel)) return null;
  return rel;
};

const rootNames = parsed.fileNames.filter((f) => normRel(f) !== null);
const program = ts.createProgram({
  rootNames,
  options: { ...parsed.options, noEmit: true, skipLibCheck: true },
});
const checker = program.getTypeChecker();

const prodFilesSet = new Set();
const prodFuncs = [];
const prodFuncSet = new Set();
const directCalls = new Map();
const ifaceDecls = new Map();
const ifaceImpls = new Map();
const funcValueRefs = new Map();

function addEdge(map, e) {
  const k = `${e.caller_file}|${e.caller_name}|${e.callee_file}|${e.callee_name}`;
  if (!map.has(k)) map.set(k, e);
}

function getFuncNameAndFile(decl) {
  if (!decl) return null;
  const sf = decl.getSourceFile();
  if (!sf) return null;
  const rel = normRel(sf.fileName);
  if (!rel) return null;

  if (ts.isFunctionDeclaration(decl) || ts.isMethodDeclaration(decl) || ts.isMethodSignature(decl) || ts.isGetAccessorDeclaration(decl) || ts.isSetAccessorDeclaration(decl)) {
    const name = decl.name ? decl.name.getText(sf).replace(/^["'`]|["'`]$/g, '') : '';
    if (!name) return null;
    const isIface = ts.isMethodSignature(decl) || (decl.parent && ts.isInterfaceDeclaration(decl.parent));
    return { file: rel, name, isIface, line: sf.getLineAndCharacterOfPosition(decl.getStart(sf)).line + 1 };
  }
  if (ts.isConstructorDeclaration(decl)) {
    const cls = decl.parent;
    const cname = cls && cls.name ? cls.name.getText(sf) : 'constructor';
    return { file: rel, name: 'constructor', className: cname, isIface: false, line: sf.getLineAndCharacterOfPosition(decl.getStart(sf)).line + 1 };
  }
  if ((ts.isArrowFunction(decl) || ts.isFunctionExpression(decl))) {
    if (decl.name) {
      return { file: rel, name: decl.name.getText(sf), isIface: false, line: sf.getLineAndCharacterOfPosition(decl.getStart(sf)).line + 1 };
    }
    const p = decl.parent;
    if (p && ts.isVariableDeclaration(p) && ts.isIdentifier(p.name)) {
      return { file: rel, name: p.name.text, isIface: false, line: sf.getLineAndCharacterOfPosition(p.getStart(sf)).line + 1 };
    }
    if (p && (ts.isPropertyDeclaration(p) || ts.isPropertyAssignment(p)) && p.name) {
      const name = p.name.getText(sf).replace(/^["'`]|["'`]$/g, '');
      if (name) return { file: rel, name, isIface: false, line: sf.getLineAndCharacterOfPosition(p.getStart(sf)).line + 1 };
    }
  }
  if (ts.isVariableDeclaration(decl) && ts.isIdentifier(decl.name) && decl.initializer) {
    if (ts.isArrowFunction(decl.initializer) || ts.isFunctionExpression(decl.initializer)) {
      return { file: rel, name: decl.name.text, isIface: false, line: sf.getLineAndCharacterOfPosition(decl.getStart(sf)).line + 1 };
    }
  }
  if (ts.isPropertyDeclaration(decl) && decl.name && decl.initializer && (ts.isArrowFunction(decl.initializer) || ts.isFunctionExpression(decl.initializer))) {
    const name = decl.name.getText(sf).replace(/^["'`]|["'`]$/g, '');
    if (name) return { file: rel, name, isIface: false, line: sf.getLineAndCharacterOfPosition(decl.getStart(sf)).line + 1 };
  }
  if (ts.isPropertySignature(decl) && decl.name) {
    const name = decl.name.getText(sf).replace(/^["'`]|["'`]$/g, '');
    if (name) return { file: rel, name, isIface: true, line: sf.getLineAndCharacterOfPosition(decl.getStart(sf)).line + 1 };
  }
  return null;
}

function resolveCalleeInfos(callExpr) {
  const infos = [];
  const seen = new Set();
  const pushInfo = (info) => {
    if (!info) return;
    const k = `${info.file}|${info.name}|${info.isIface}`;
    if (!seen.has(k)) {
      seen.add(k);
      infos.push(info);
    }
  };
  const sig = checker.getResolvedSignature(callExpr);
  if (sig && sig.declaration) {
    pushInfo(getFuncNameAndFile(sig.declaration));
  }
  let sym = checker.getSymbolAtLocation(callExpr.expression);
  if (sym) {
    if (sym.flags & ts.SymbolFlags.Alias) {
      try { sym = checker.getAliasedSymbol(sym); } catch {}
    }
    for (const d of sym.getDeclarations() || []) {
      pushInfo(getFuncNameAndFile(d));
    }
  }
  return infos;
}

for (const sf of program.getSourceFiles()) {
  const rel = normRel(sf.fileName);
  if (!rel) continue;
  prodFilesSet.add(rel);

  function visit(node, enclosingFn) {
    let nextEnclosing = enclosingFn;
    const selfInfo = getFuncNameAndFile(node);
    if (selfInfo && !selfInfo.isIface && node.kind !== ts.SyntaxKind.VariableDeclaration && node.kind !== ts.SyntaxKind.PropertyDeclaration) {
      const fk = `${selfInfo.file}|${selfInfo.name}`;
      if (!prodFuncSet.has(fk)) {
        prodFuncSet.add(fk);
        prodFuncs.push({ file: selfInfo.file, name: selfInfo.name, line: selfInfo.line });
      }
      nextEnclosing = selfInfo;
    }

    if (nextEnclosing && ts.isCallExpression(node)) {
      const infos = resolveCalleeInfos(node);
      const line = sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1;
      for (const ci of infos) {
        if (ci.name === 'constructor') continue;
        const edge = {
          caller_file: nextEnclosing.file,
          caller_name: nextEnclosing.name,
          callee_file: ci.file,
          callee_name: ci.name,
          line,
          kind: ci.isIface ? 'interface_decl' : 'direct',
        };
        if (ci.isIface) {
          addEdge(ifaceDecls, edge);
        } else {
          addEdge(directCalls, edge);
        }
      }
    } else if (nextEnclosing && ts.isIdentifier(node)) {
      // Check function-value references passed as callbacks (e.g. map(fn))
      const p = node.parent;
      const isCallCallee = p && ts.isCallExpression(p) && p.expression === node;
      const isDeclName = p && (ts.isFunctionDeclaration(p) || ts.isVariableDeclaration(p) || ts.isParameter(p) || ts.isMethodDeclaration(p) || ts.isImportSpecifier(p) || ts.isExportSpecifier(p)) && p.name === node;
      if (!isCallCallee && !isDeclName) {
        let sym = checker.getSymbolAtLocation(node);
        if (sym) {
          if (sym.flags & ts.SymbolFlags.Alias) {
            try { sym = checker.getAliasedSymbol(sym); } catch {}
          }
          for (const d of sym.getDeclarations() || []) {
            const ci = getFuncNameAndFile(d);
            if (ci && !ci.isIface && ci.name !== 'constructor' && !(ci.file === nextEnclosing.file && ci.name === nextEnclosing.name)) {
              addEdge(funcValueRefs, {
                caller_file: nextEnclosing.file,
                caller_name: nextEnclosing.name,
                callee_file: ci.file,
                callee_name: ci.name,
                line: sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1,
                kind: 'func_ref',
              });
            }
          }
        }
      }
    }

    ts.forEachChild(node, (child) => visit(child, nextEnclosing));
  }

  visit(sf, null);
}

const out = {
  repo: path.basename(repoDir),
  language: 'typescript',
  oracle_kind: 'tsc',
  prod_files: [...prodFilesSet].sort(),
  prod_funcs: prodFuncs.sort((a, b) => a.file.localeCompare(b.file) || a.line - b.line),
  direct_calls: [...directCalls.values()],
  interface_decls: [...ifaceDecls.values()],
  interface_impls: [...ifaceImpls.values()],
  func_value_refs: [...funcValueRefs.values()],
};

fs.mkdirSync(path.dirname(path.resolve(outJsonPath)), { recursive: true });
fs.writeFileSync(outJsonPath, JSON.stringify(out, null, 2), 'utf8');
console.log(`TS Oracle (${out.repo}): ${out.prod_files.length} prod files | ${out.prod_funcs.length} funcs | ${out.direct_calls.length} direct calls | ${out.interface_decls.length} iface decls | ${out.func_value_refs.length} func refs`);
